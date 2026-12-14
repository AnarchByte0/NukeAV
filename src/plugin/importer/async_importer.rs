use std::collections::HashMap;
use std::ffi::c_void;
use std::os::raw::c_int;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use crate::*;
use crate::importer::types::{get_instance, ImporterShared, WorkerCommand};

/// Convert a Premiere PrTime tick value to a frame number.
///
/// Done in i128: `frame_time * fps_num` exceeds i64::MAX for clips longer than
/// roughly 20 minutes at 29.97 fps (TICKS_PER_SEC = 254_016_000_000).
fn pr_time_to_frame(frame_time: i64, fps_num: i64, fps_den: i64) -> i32 {
    const TICKS_PER_SEC: i128 = 254_016_000_000;
    if fps_num <= 0 || fps_den <= 0 {
        return 0;
    }
    let n = frame_time as i128 * fps_num as i128;
    let d = fps_den as i128 * TICKS_PER_SEC;
    let frame = if n >= 0 { (n + d / 2) / d } else { 0 };
    frame.clamp(0, i32::MAX as i128) as i32
}

// -----------------------------------------------------------------------------
// Public structures
// -----------------------------------------------------------------------------

pub struct AsyncImporterData {
    /// Shared importer state. Owning an Arc keeps decoding alive even after
    /// the host closes the synchronous file instance (the SDK requires async
    /// private data not to link to the standard importer).
    pub shared: Arc<ImporterShared>,
    /// piSuites pointer (stored as usize so we can send across threads if needed).
    pub pi_suites: usize,
    /// Video width, height, fps captured at open time.
    pub vid_width: i32,
    pub vid_height: i32,
    /// FPS as rational (numerator, denominator) for precise integer arithmetic
    pub fps_num: i64,
    pub fps_den: i64,
    /// Number of async calls currently executing.
    in_flight: AtomicUsize,
    wait_lock: Mutex<()>,
    wait_cv: Condvar,
    /// Set by aiClose; new calls are rejected once it is set.
    closing: AtomicBool,
}

/// Maps the opaque pointer handed to the host to the live async importer.
/// The registry owns the base `Arc`, so calls never reconstruct an `Arc` from
/// a host record pointer and `aiClose` cannot free data a call is about to
/// clone: a late call simply finds no entry.
static ASYNC_INSTANCES: OnceLock<Mutex<HashMap<usize, Arc<AsyncImporterData>>>> = OnceLock::new();

fn async_instances() -> &'static Mutex<HashMap<usize, Arc<AsyncImporterData>>> {
    ASYNC_INSTANCES.get_or_init(|| Mutex::new(HashMap::new()))
}

// -----------------------------------------------------------------------------
// imCreateAsyncImporter
// -----------------------------------------------------------------------------

pub unsafe fn handle_create_async_importer(
    std_parms: *mut crate::imStdParms,
    param1: *mut c_void,
    _param2: *mut c_void,
) -> prMALError {
    let creation_rec = param1 as *mut imAsyncImporterCreationRec;
    if creation_rec.is_null() {
        crate::log_debug!("handle_create_async_importer failed: creation_rec is null");
        return malUnknownError as prMALError;
    }

    let file_ref = (*creation_rec).inPrivateData;
    let Some(shared) = get_instance(file_ref) else {
        crate::log_debug!("handle_create_async_importer failed: unknown file ref {:?}", file_ref);
        return malUnknownError as prMALError;
    };
    if shared.video_stream_idx < 0 {
        crate::log_debug!("handle_create_async_importer: audio-only file has no video stream");
        return malUnknownError as prMALError;
    }

    crate::log_debug!("handle_create_async_importer called, file_ref: {:?}", file_ref);

    let (vid_width, vid_height, fps_num, fps_den) = {
        let ffmpeg = shared.ffmpeg.lock().unwrap_or_else(|e| e.into_inner());
        let codec_ctx = ffmpeg.codec_ctx;
        let stream = *(*ffmpeg.format_ctx)
            .streams
            .add(shared.video_stream_idx as usize);
        let w = if !codec_ctx.is_null() { (*codec_ctx).width  } else { 1920 };
        let h = if !codec_ctx.is_null() { (*codec_ctx).height } else { 1080 };
        let mut rate = (*stream).avg_frame_rate;
        if rate.num <= 0 || rate.den <= 0 {
            rate = (*stream).r_frame_rate;
        }
        if rate.den > 0 && rate.num > 0 {
            (w, h, rate.num as i64, rate.den as i64)
        } else {
            (w, h, 24000, 1000) // 24 fps default
        }
    };

    let pi_suites: usize = if !std_parms.is_null() {
        (*std_parms).piSuites as usize
    } else {
        0
    };

    let async_data = Arc::new(AsyncImporterData {
        shared,
        pi_suites,
        vid_width,
        vid_height,
        fps_num,
        fps_den,
        in_flight: AtomicUsize::new(0),
        wait_lock: Mutex::new(()),
        wait_cv: Condvar::new(),
        closing: AtomicBool::new(false),
    });
    // The registry owns the base reference. The host only gets an opaque key.
    let key = Arc::as_ptr(&async_data) as usize;
    async_instances()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, async_data);

    (*creation_rec).outAsyncEntry = Some(async_importer_entry);
    (*creation_rec).outAsyncPrivateData = key as *mut c_void;

    crate::log_debug!("handle_create_async_importer succeeded, async key: {:x}", key);

    malNoError as prMALError
}

// -----------------------------------------------------------------------------
// Async importer entry point (called by Premiere Pro)
// -----------------------------------------------------------------------------

pub unsafe extern "C" fn async_importer_entry(selector: c_int, param: *mut c_void) -> prMALError {
    // Never let a Rust panic unwind across the FFI boundary into Premiere.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        async_importer_entry_impl(selector, param)
    }));
    match result {
        Ok(res) => res,
        Err(_) => {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::log_debug!("async_importer_entry PANICKED for selector = {}", selector);
            }));
            aiUnknownError as prMALError
        }
    }
}

/// The entry point receives `inPrivateData` directly for aiFlush/aiClose, but
/// a record for the other selectors (see PrSDKAsyncImporter.h):
/// aiInitiateAsyncRead/aiCancelAsyncRead -> aiAsyncRequest*, aiGetFrame ->
/// imGetSourceVideoRec*.
unsafe fn private_data_from_param(selector: c_int, param: *mut c_void) -> *mut c_void {
    if selector == aiInitiateAsyncRead as c_int || selector == aiCancelAsyncRead as c_int {
        let request = param as *mut aiAsyncRequest;
        if request.is_null() {
            ptr::null_mut()
        } else {
            (*request).inPrivateData
        }
    } else if selector == aiGetFrame as c_int {
        let src_video = param as *mut imSourceVideoRec;
        if src_video.is_null() {
            ptr::null_mut()
        } else {
            (*src_video).inPrivateData
        }
    } else {
        param
    }
}

fn wait_for_in_flight(data: &AsyncImporterData) {
    let mut lock = data.wait_lock.lock().unwrap_or_else(|e| e.into_inner());
    while data.in_flight.load(Ordering::Acquire) > 0 {
        lock = data.wait_cv.wait(lock).unwrap_or_else(|e| e.into_inner());
    }
}

/// Keeps AsyncImporterData alive and counted for the duration of one call.
struct AsyncCallGuard(Arc<AsyncImporterData>);

impl AsyncCallGuard {
    fn begin(data: &Arc<AsyncImporterData>) -> Option<Self> {
        let lock = data.wait_lock.lock().unwrap_or_else(|e| e.into_inner());
        if data.closing.load(Ordering::Acquire) {
            return None;
        }
        data.in_flight.fetch_add(1, Ordering::AcqRel);
        drop(lock);
        Some(Self(Arc::clone(data)))
    }
}

impl Drop for AsyncCallGuard {
    fn drop(&mut self) {
        let data = &*self.0;
        let _lock = data.wait_lock.lock().unwrap_or_else(|e| e.into_inner());
        if data.in_flight.fetch_sub(1, Ordering::AcqRel) == 1 {
            data.wait_cv.notify_all();
        }
    }
}

unsafe fn async_importer_entry_impl(selector: c_int, param: *mut c_void) -> prMALError {
    // Only these selectors carry data we understand. Anything else must not
    // touch param: several unsupported selectors also pass records, not
    // inPrivateData (see PrSDKAsyncImporter.h).
    if ![
        aiInitiateAsyncRead as c_int,
        aiCancelAsyncRead as c_int,
        aiFlush as c_int,
        aiGetFrame as c_int,
        aiClose as c_int,
    ]
    .contains(&selector)
    {
        return aiUnsupported as prMALError;
    }

    if param.is_null() {
        return aiUnknownError as prMALError;
    }
    let private_data = private_data_from_param(selector, param);
    if private_data.is_null() {
        return aiUnknownError as prMALError;
    }
    let key = private_data as usize;

    let data = async_instances()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .cloned();
    let Some(data) = data else {
        // Already closed (or never registered): do not touch the pointer.
        return aiUnknownError as prMALError;
    };

    if selector == aiClose as c_int {
        {
            let _lock = data.wait_lock.lock().unwrap_or_else(|e| e.into_inner());
            data.closing.store(true, Ordering::Release);
        }
        wait_for_in_flight(&data);
        // In-flight calls hold their own Arc clones; removing the registry
        // entry only drops the base reference.
        async_instances()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&key);
        return aiNoError as prMALError;
    }

    if selector == aiFlush as c_int {
        // The SDK requires aiFlush to block until executing requests finish.
        wait_for_in_flight(&data);
        return aiNoError as prMALError;
    }

    let _guard = match AsyncCallGuard::begin(&data) {
        Some(guard) => guard,
        None => {
            // The importer is closing. Do not claim success for a request we
            // did not perform (the host would use an unwritten outFrame).
            return if selector == aiGetFrame as c_int {
                aiFrameNotFound as prMALError
            } else {
                aiUnknownError as prMALError
            };
        }
    };

    async_importer_entry_inner(selector, param, &data)
}

unsafe fn async_importer_entry_inner(
    selector: c_int,
    param: *mut c_void,
    async_data: &AsyncImporterData,
) -> prMALError {
    crate::log_verbose!("async_importer_entry called: selector = {}", selector);

    // aiInitiateAsyncRead — queue the request and return immediately.
    if selector == aiInitiateAsyncRead as c_int {
        let request = param as *mut aiAsyncRequest;
        if !request.is_null() {
            let frame_time = (*request).inSourceRec.inFrameTime;
            let frame_number = pr_time_to_frame(frame_time, async_data.fps_num, async_data.fps_den);

            let (lock, _cvar) = &*async_data.shared.cache;
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            if !state.frame_cache.iter().any(|f| f.frame_number == frame_number)
                && !state.decoding_in_progress.contains(&frame_number)
            {
                state.decoding_in_progress.insert(frame_number);
                let _ = async_data
                    .shared
                    .worker_tx
                    .send(WorkerCommand::DecodeVideoFrame(frame_number));
            }
        }
        return aiNoError as prMALError;
    }

    // aiCancelAsyncRead — hint only, nothing to do.
    if selector == aiCancelAsyncRead as c_int {
        return aiNoError as prMALError;
    }

    // aiGetFrame — actually decode and deliver the frame.
    if selector == aiGetFrame as c_int {
        let res = handle_ai_get_frame(param, async_data);
        crate::log_verbose!("async_importer_entry: aiGetFrame returned {}", res);
        return res;
    }

    aiUnsupported as prMALError
}

// -----------------------------------------------------------------------------
// Core frame delivery
// -----------------------------------------------------------------------------

unsafe fn handle_ai_get_frame(param: *mut c_void, async_data: &AsyncImporterData) -> prMALError {
    let src_video = param as *mut imSourceVideoRec;
    if src_video.is_null() {
        crate::log_debug!("handle_ai_get_frame: src_video is null");
        return aiUnknownError as prMALError;
    }

    crate::log_verbose!(
        "handle_ai_get_frame: shared={:p}, fps={}/{}",
        Arc::as_ptr(&async_data.shared),
        async_data.fps_num,
        async_data.fps_den
    );

    // -- Determine what Premiere wants ----------------------------------------

    let frame_time    = (*src_video).inFrameTime;
    let num_formats   = (*src_video).inNumFrameFormats;
    let formats_ptr   = (*src_video).inFrameFormats;

    // Convert PrTime to a frame number (PrTime ticks = 254016000000 per second).
    // Use i128 arithmetic to avoid overflow on long clips.
    let frame_number = pr_time_to_frame(frame_time, async_data.fps_num, async_data.fps_den);

    crate::log_verbose!(
        "handle_ai_get_frame: frame_time={}, frame_number={}, fps={}/{}",
        frame_time,
        frame_number,
        async_data.fps_num,
        async_data.fps_den
    );

    // Choose pixel format & size — prefer BGRA_4444_32f (HDR float) only for
    // >8-bit sources; 8-bit SDR stays on the fast 8u path.
    let prefer_hdr = async_data.shared.bit_depth > 8;
    let mut chosen_fmt = PrPixelFormat_PrPixelFormat_BGRA_4444_8u;
    let mut chosen_width = async_data.vid_width;
    let mut chosen_height = async_data.vid_height;
    if num_formats > 0 && !formats_ptr.is_null() {
        let mut found_index = 0;
        for i in 0..(num_formats as usize) {
            let fmt = (*formats_ptr.add(i)).inPixelFormat;
            if fmt == PrPixelFormat_PrPixelFormat_BGRA_4444_32f && prefer_hdr {
                chosen_fmt = fmt;
                found_index = i;
                break;
            }
            if fmt == PrPixelFormat_PrPixelFormat_BGRA_4444_8u {
                chosen_fmt = fmt;
                found_index = i;
            }
        }
        let req_w = (*formats_ptr.add(found_index)).inFrameWidth;
        let req_h = (*formats_ptr.add(found_index)).inFrameHeight;
        if req_w > 0 && req_h > 0 {
            chosen_width = req_w;
            chosen_height = req_h;
        }
    }

    let width  = chosen_width;
    let height = chosen_height;

    // -- Acquire SPBasicSuite -------------------------------------------------

    let pi_suites = async_data.pi_suites as *mut piSuites;
    if pi_suites.is_null() {
        crate::log_debug!("handle_ai_get_frame: pi_suites is null");
        return aiFrameNotFound as prMALError;
    }

    let util_funcs = (*pi_suites).utilFuncs;
    if util_funcs.is_null() { return aiFrameNotFound as prMALError; }

    let get_sp_fn = match (*util_funcs).getSPBasicSuite {
        Some(f) => f,
        None    => return aiFrameNotFound as prMALError,
    };
    let sp_basic: *mut SPBasicSuite = get_sp_fn();
    if sp_basic.is_null() { return aiFrameNotFound as prMALError; }

    // -- Acquire PPixCreator Suite (version 1 — simplest, always present) -----

    let suite_name_cstr = b"Premiere PPix Creator Suite\0";
    let mut creator_ptr: *const c_void = ptr::null();
    let acquire_fn = match (*sp_basic).AcquireSuite {
        Some(f) => f,
        None    => return aiFrameNotFound as prMALError,
    };

    let err = acquire_fn(
        suite_name_cstr.as_ptr() as *const i8,
        1, // kPrSDKPPixCreatorSuiteVersion = 1
        &mut creator_ptr as *mut *const c_void,
    );
    if err != 0 || creator_ptr.is_null() {
        return aiFrameNotFound as prMALError;
    }
    let ppix_creator = &*(creator_ptr as *const PrSDKPPixCreatorSuite);

    // Helper closure to release the suite before returning.
    let release_suite = || {
        if let Some(release) = (*sp_basic).ReleaseSuite {
            release(suite_name_cstr.as_ptr() as *const i8, 1);
        }
    };

    // -- Create a new PPix with the correct format and size -------------------

    // Windows Adobe SDK uses i32 for bottom/right, non-Windows (macOS/Linux) uses i16
    #[cfg(target_os = "windows")]
    let bounds = prRect {
        top:    0,
        left:   0,
        bottom: height,
        right:  width,
    };
    #[cfg(not(target_os = "windows"))]
    let bounds = prRect {
        top:    0,
        left:   0,
        bottom: height.clamp(0, i16::MAX as i32) as i16,
        right:  width.clamp(0, i16::MAX as i32) as i16,
    };

    let create_ppix_fn = match ppix_creator.CreatePPix {
        Some(f) => f,
        None    => { release_suite(); return aiFrameNotFound as prMALError; }
    };

    let mut ppix_hand: PPixHand = ptr::null_mut();
    let suite_err = create_ppix_fn(
        &mut ppix_hand,
        PrPPixBufferAccess_PrPPixBufferAccess_ReadWrite,
        chosen_fmt,
        &bounds as *const prRect,
    );
    if suite_err != 0 || ppix_hand.is_null() {
        release_suite();
        return aiFrameNotFound as prMALError;
    }

    // -- Get pixel buffer pointer and row-bytes from the new PPix -------------
    // We use the modern PrSDKPPixSuite for this.

    let ppix_suite_name = b"Premiere PPix Suite\0";
    let mut ppix_suite_ptr: *const c_void = ptr::null();
    let err2 = acquire_fn(
        ppix_suite_name.as_ptr() as *const i8,
        1, // kPrSDKPPixSuiteVersion = 1
        &mut ppix_suite_ptr as *mut *const c_void,
    );

    if err2 != 0 || ppix_suite_ptr.is_null() {
        // Fall back to legacy ppixFuncs.
        let ppix_funcs = (*pi_suites).ppixFuncs;
        if ppix_funcs.is_null() {
            release_suite();
            return aiFrameNotFound as prMALError;
        }
        let get_pixels = match (*ppix_funcs).ppixGetPixels {
            Some(f) => f,
            None    => {
                if let Some(dispose) = (*ppix_funcs).ppixDispose { dispose(ppix_hand); }
                release_suite();
                return aiFrameNotFound as prMALError;
            }
        };
        let get_rb = match (*ppix_funcs).ppixGetRowbytes {
            Some(f) => f,
            None    => {
                if let Some(dispose) = (*ppix_funcs).ppixDispose { dispose(ppix_hand); }
                release_suite();
                return aiFrameNotFound as prMALError;
            }
        };
        let dst = get_pixels(ppix_hand);
        let rowbytes = get_rb(ppix_hand);

        let result = do_decode(&async_data.shared, frame_number, width, height, rowbytes, chosen_fmt, dst);
        if result != malNoError as prMALError {
            if let Some(dispose) = (*ppix_funcs).ppixDispose {
                dispose(ppix_hand);
            }
            release_suite();
            return aiFrameNotFound as prMALError;
        }
        if (*src_video).outFrame.is_null() {
            if let Some(dispose) = (*ppix_funcs).ppixDispose {
                dispose(ppix_hand);
            }
            release_suite();
            return aiUnknownError as prMALError;
        }
        release_suite();
        *(*src_video).outFrame = ppix_hand;
        return aiNoError as prMALError;
    }

    // Modern path via PrSDKPPixSuite.
    let ppix_suite = &*(ppix_suite_ptr as *const PrSDKPPixSuite);
    // The suite must stay acquired until every call through `ppix_suite`
    // (including Dispose) is done.
    let release_ppix_suite = || {
        if let Some(rel) = (*sp_basic).ReleaseSuite {
            rel(ppix_suite_name.as_ptr() as *const i8, 1);
        }
    };

    let mut dst_ptr: *mut i8 = ptr::null_mut();
    let get_px_err = match ppix_suite.GetPixels {
        Some(f) => f(ppix_hand, PrPPixBufferAccess_PrPPixBufferAccess_ReadWrite, &mut dst_ptr),
        None    => {
            if let Some(dispose) = ppix_suite.Dispose { dispose(ppix_hand); }
            release_ppix_suite();
            release_suite();
            return aiFrameNotFound as prMALError;
        }
    };

    let mut rowbytes: i32 = 0;
    let _rb_err = match ppix_suite.GetRowBytes {
        Some(f) => f(ppix_hand, &mut rowbytes),
        None    => 0,
    };

    if get_px_err != 0 || dst_ptr.is_null() || rowbytes <= 0 {
        if let Some(dispose) = ppix_suite.Dispose {
            dispose(ppix_hand);
        }
        release_ppix_suite();
        release_suite();
        return aiFrameNotFound as prMALError;
    }

    // -- Decode directly into the PPix pixel buffer ---------------------------
    let decode_result = do_decode(&async_data.shared, frame_number, width, height, rowbytes, chosen_fmt, dst_ptr);

    if decode_result != malNoError as prMALError {
        if let Some(dispose) = ppix_suite.Dispose {
            dispose(ppix_hand);
        }
        release_ppix_suite();
        release_suite();
        return aiFrameNotFound as prMALError;
    }

    // -- Hand PPix to Premiere -------------------------------------------------
    if (*src_video).outFrame.is_null() {
        if let Some(dispose) = ppix_suite.Dispose {
            dispose(ppix_hand);
        }
        release_ppix_suite();
        release_suite();
        return aiUnknownError as prMALError;
    }
    *(*src_video).outFrame = ppix_hand;

    release_ppix_suite();
    release_suite();
    aiNoError as prMALError
}

// -----------------------------------------------------------------------------
// Reuse existing synchronous decode path from image.rs
// -----------------------------------------------------------------------------

unsafe fn do_decode(
    shared: &ImporterShared,
    frame_number: i32,
    width: i32,
    height: i32,
    rowbytes: i32,
    pix_fmt: PrPixelFormat,
    dst: *mut i8,
) -> prMALError {
    let mut fake_rec: imImportImageRec = std::mem::zeroed();
    fake_rec.pos        = frame_number;
    fake_rec.dstWidth   = width;
    fake_rec.dstHeight  = height;
    fake_rec.rowbytes   = rowbytes;
    fake_rec.pixformat  = pix_fmt;
    fake_rec.pix        = dst;
    fake_rec.privatedata = shared as *const ImporterShared as *mut c_void;

    crate::importer::image::import_image_shared(
        shared,
        &mut fake_rec as *mut _ as *mut c_void,
    )
}

pub unsafe fn handle_get_source_video(std_parms: *mut crate::imStdParms, param1: *mut c_void, param2: *mut c_void) -> prMALError {
    let src_video = param2 as *mut imSourceVideoRec;
    if src_video.is_null() || std_parms.is_null() {
        return malUnknownError as prMALError;
    }
    let Some(shared) = get_instance((*src_video).inPrivateData).or_else(|| get_instance(param1)) else {
        return malUnknownError as prMALError;
    };
    if shared.video_stream_idx < 0 {
        return malUnknownError as prMALError;
    }

    let frame_time = (*src_video).inFrameTime;
    let num_formats = (*src_video).inNumFrameFormats;
    let formats_ptr = (*src_video).inFrameFormats;
    
    // FPS as rational to avoid float precision issues
    let (fps_num, fps_den) = {
        let ffmpeg = shared.ffmpeg.lock().unwrap_or_else(|e| e.into_inner());
        let stream = *(*ffmpeg.format_ctx).streams.add(shared.video_stream_idx as usize);
        let mut rate = (*stream).avg_frame_rate;
        if rate.num <= 0 || rate.den <= 0 {
            rate = (*stream).r_frame_rate;
        }
        if rate.den > 0 && rate.num > 0 {
            (rate.num as i64, rate.den as i64)
        } else {
            (24000, 1000) // 24 fps default
        }
    };
    
    // i128 arithmetic for PrTime to frame conversion (avoids overflow on long clips)
    let frame_number = pr_time_to_frame(frame_time, fps_num, fps_den);
    
    let prefer_hdr = shared.bit_depth > 8;
    let mut chosen_fmt = PrPixelFormat_PrPixelFormat_BGRA_4444_8u;
    let mut chosen_width = 1920;
    let mut chosen_height = 1080;
    {
        let ffmpeg = shared.ffmpeg.lock().unwrap_or_else(|e| e.into_inner());
        if !ffmpeg.codec_ctx.is_null() {
            chosen_width = (*ffmpeg.codec_ctx).width;
            chosen_height = (*ffmpeg.codec_ctx).height;
        }
    }
    
    if num_formats > 0 && !formats_ptr.is_null() {
        let mut found_index = 0;
        for i in 0..(num_formats as usize) {
            let fmt = (*formats_ptr.add(i)).inPixelFormat;
            if fmt == PrPixelFormat_PrPixelFormat_BGRA_4444_32f && prefer_hdr {
                chosen_fmt = fmt;
                found_index = i;
                break;
            }
            if fmt == PrPixelFormat_PrPixelFormat_BGRA_4444_8u {
                chosen_fmt = fmt;
                found_index = i;
            }
        }
        let req_w = (*formats_ptr.add(found_index)).inFrameWidth;
        let req_h = (*formats_ptr.add(found_index)).inFrameHeight;
        if req_w > 0 && req_h > 0 {
            chosen_width = req_w;
            chosen_height = req_h;
        }
    }

    let width = chosen_width;
    let height = chosen_height;
    
    let sp_basic = (*std_parms).piSuites;
    if sp_basic.is_null() { return malUnknownError as prMALError; }
    
    let util_funcs = (*sp_basic).utilFuncs;
    if util_funcs.is_null() { return malUnknownError as prMALError; }
    
    let get_sp_fn = match (*util_funcs).getSPBasicSuite {
        Some(f) => f,
        None    => return malUnknownError as prMALError,
    };
    let sp_basic_suite: *mut SPBasicSuite = get_sp_fn();
    if sp_basic_suite.is_null() { return malUnknownError as prMALError; }
    
    let suite_name_cstr = b"Premiere PPix Creator Suite\0";
    let mut creator_ptr: *const c_void = ptr::null();
    let acquire_fn = match (*sp_basic_suite).AcquireSuite {
        Some(f) => f,
        None    => return malUnknownError as prMALError,
    };
    
    let err = acquire_fn(
        suite_name_cstr.as_ptr() as *const i8,
        1,
        &mut creator_ptr as *mut *const c_void,
    );
    if err != 0 || creator_ptr.is_null() {
        return malUnknownError as prMALError;
    }
    let ppix_creator = &*(creator_ptr as *const PrSDKPPixCreatorSuite);
    
    let release_suite = || {
        if let Some(release) = (*sp_basic_suite).ReleaseSuite {
            release(suite_name_cstr.as_ptr() as *const i8, 1);
        }
    };
    
    // Windows Adobe SDK uses i32 for bottom/right, non-Windows (macOS/Linux) uses i16
    #[cfg(target_os = "windows")]
    let bounds = prRect {
        top: 0,
        left: 0,
        bottom: height,
        right: width,
    };
    #[cfg(not(target_os = "windows"))]
    let bounds = prRect {
        top: 0,
        left: 0,
        bottom: height.clamp(0, i16::MAX as i32) as i16,
        right: width.clamp(0, i16::MAX as i32) as i16,
    };
    
    let create_ppix_fn = match ppix_creator.CreatePPix {
        Some(f) => f,
        None    => { release_suite(); return malUnknownError as prMALError; }
    };
    
    let mut ppix_hand: PPixHand = ptr::null_mut();
    let suite_err = create_ppix_fn(
        &mut ppix_hand,
        PrPPixBufferAccess_PrPPixBufferAccess_ReadWrite,
        chosen_fmt,
        &bounds as *const prRect,
    );
    if suite_err != 0 || ppix_hand.is_null() {
        release_suite();
        return malUnknownError as prMALError;
    }
    
    let ppix_suite_name = b"Premiere PPix Suite\0";
    let mut ppix_suite_ptr: *const c_void = ptr::null();
    let err2 = acquire_fn(
        ppix_suite_name.as_ptr() as *const i8,
        1,
        &mut ppix_suite_ptr as *mut *const c_void,
    );
    
    if err2 != 0 || ppix_suite_ptr.is_null() {
        let ppix_funcs = (*sp_basic).ppixFuncs;
        if ppix_funcs.is_null() {
            release_suite();
            return malUnknownError as prMALError;
        }
        let get_pixels = match (*ppix_funcs).ppixGetPixels {
            Some(f) => f,
            None    => {
                if let Some(dispose) = (*ppix_funcs).ppixDispose { dispose(ppix_hand); }
                release_suite();
                return malUnknownError as prMALError;
            }
        };
        let get_rb = match (*ppix_funcs).ppixGetRowbytes {
            Some(f) => f,
            None    => {
                if let Some(dispose) = (*ppix_funcs).ppixDispose { dispose(ppix_hand); }
                release_suite();
                return malUnknownError as prMALError;
            }
        };
        let dst = get_pixels(ppix_hand);
        let rowbytes = get_rb(ppix_hand);
        
        let result = do_decode(&shared, frame_number, width, height, rowbytes, chosen_fmt, dst);
        if result != malNoError as prMALError {
            if let Some(dispose) = (*ppix_funcs).ppixDispose {
                dispose(ppix_hand);
            }
            release_suite();
            return malUnknownError as prMALError;
        }
        if (*src_video).outFrame.is_null() {
            if let Some(dispose) = (*ppix_funcs).ppixDispose {
                dispose(ppix_hand);
            }
            release_suite();
            return malUnknownError as prMALError;
        }
        release_suite();
        *(*src_video).outFrame = ppix_hand;
        return malNoError as prMALError;
    }
    
    let ppix_suite = &*(ppix_suite_ptr as *const PrSDKPPixSuite);
    // Keep the suite acquired until all calls through `ppix_suite` are done.
    let release_ppix_suite = || {
        if let Some(rel) = (*sp_basic_suite).ReleaseSuite {
            rel(ppix_suite_name.as_ptr() as *const i8, 1);
        }
    };

    let mut dst_ptr: *mut i8 = ptr::null_mut();
    let get_px_err = match ppix_suite.GetPixels {
        Some(f) => f(ppix_hand, PrPPixBufferAccess_PrPPixBufferAccess_ReadWrite, &mut dst_ptr),
        None    => {
            if let Some(dispose) = ppix_suite.Dispose { dispose(ppix_hand); }
            release_ppix_suite();
            release_suite();
            return malUnknownError as prMALError;
        }
    };
    
    let mut rowbytes: i32 = 0;
    let _rb_err = match ppix_suite.GetRowBytes {
        Some(f) => f(ppix_hand, &mut rowbytes),
        None    => 0,
    };
    
    if get_px_err != 0 || dst_ptr.is_null() || rowbytes <= 0 {
        if let Some(dispose) = ppix_suite.Dispose {
            dispose(ppix_hand);
        }
        release_ppix_suite();
        release_suite();
        return malUnknownError as prMALError;
    }
    
    let decode_result = do_decode(&shared, frame_number, width, height, rowbytes, chosen_fmt, dst_ptr);
    
    if decode_result != malNoError as prMALError {
        if let Some(dispose) = ppix_suite.Dispose {
            dispose(ppix_hand);
        }
        release_ppix_suite();
        release_suite();
        return malUnknownError as prMALError;
    }
    
    if (*src_video).outFrame.is_null() {
        if let Some(dispose) = ppix_suite.Dispose {
            dispose(ppix_hand);
        }
        release_ppix_suite();
        release_suite();
        return malUnknownError as prMALError;
    }
    *(*src_video).outFrame = ppix_hand;
    
    release_ppix_suite();
    release_suite();
    malNoError as prMALError
}
