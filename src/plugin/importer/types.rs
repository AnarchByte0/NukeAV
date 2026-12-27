use crate::ffmpeg_ffi::*;
use std::ffi::c_void;
use std::sync::{Arc, Mutex, Condvar, OnceLock};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::collections::{HashMap, HashSet, VecDeque};
use std::thread::JoinHandle;

#[derive(Clone)]
pub struct CachedFrame {
    pub frame_number: i32,
    pub frame: *mut AVFrame,
}
unsafe impl Send for CachedFrame {}
unsafe impl Sync for CachedFrame {}

pub struct FFmpegContext {
    pub format_ctx: *mut AVFormatContext,
    pub codec_ctx: *mut AVCodecContext,
    pub frame: *mut AVFrame,
    pub packet: *mut AVPacket,
    // Separate demuxer context + packet for audio: sharing one AVFormatContext
    // between the video worker and the audio path made av_read_frame interleave
    // and silently discard video packets (missing frames), and audio seeks
    // dragged the shared demuxer away mid-decode.
    pub audio_format_ctx: *mut AVFormatContext,
    pub audio_packet: *mut AVPacket,
    pub audio_codec_ctx: *mut AVCodecContext,
    pub audio_frame: *mut AVFrame,
    pub swr_ctx: *mut SwrContext,
}
unsafe impl Send for FFmpegContext {}
unsafe impl Sync for FFmpegContext {}

pub struct CacheState {
    pub frame_cache: VecDeque<CachedFrame>,
    pub decoding_in_progress: HashSet<i32>,
}

/// Still-image codecs a cover-art track is commonly stored as. Matched by
/// codec *name*: numeric AVCodecID values are renumbered between FFmpeg
/// major versions. Every codec here already fails the AV1/VP8/VP9 importer
/// gate, so reclassifying one as cover art can only turn a would-be
/// rejection into an audio-only import — never hide an importable video.
fn is_still_image_codec_name(name: &str) -> bool {
    matches!(
        name,
        "mjpeg"
            | "mjpegb"
            | "png"
            | "bmp"
            | "gif"
            | "tiff"
            | "webp"
            | "jpeg2000"
            | "ljpeg"
            | "jpegls"
            | "qoi"
            | "jpegxl"
            | "pcx"
            | "ppm"
            | "pgm"
            | "pbm"
            | "pam"
    )
}

/// Pure attached-picture predicate over plain stream facts (unit-testable
/// without a demuxer).
///
/// Tier 1 is the demuxer's own `AV_DISPOSITION_ATTACHED_PIC` flag. Some
/// containers (Matroska, for a cover copied out of an Ogg/Opus file) do not
/// set it: the picture then arrives as a still-image codec track with a
/// "Cover" comment, a single known frame, or zero duration at an absurd
/// frame rate (e.g. 30000 fps for one image). Tier 2+3 require a still-image
/// codec *and* one of those signals, so real VP8/VP9/AV1 streams — and even
/// moving MJPEG/GIF video — are never reclassified.
fn attached_picture_like(
    disposition_attached_pic: bool,
    codec_name: Option<&str>,
    comment_has_cover: bool,
    duration: i64,
    nb_frames: i64,
    fps_is_absurd: bool,
) -> bool {
    if disposition_attached_pic {
        return true;
    }
    match codec_name {
        Some(name) if is_still_image_codec_name(name) => {}
        _ => return false,
    }
    comment_has_cover || nb_frames == 1 || (duration <= 0 && fps_is_absurd)
}

/// Effective frame rate is absurd when it exceeds 1000 fps — the signature
/// of a single still image stored in a Matroska track clocked at 1/30000.
fn frame_rate_is_absurd(stream: &AVStream) -> bool {
    let rate = if stream.avg_frame_rate.num > 0 && stream.avg_frame_rate.den > 0 {
        stream.avg_frame_rate
    } else {
        stream.r_frame_rate
    };
    rate.den > 0 && rate.num as i64 > 1000 * rate.den as i64
}

pub unsafe fn stream_is_attached_picture(stream: *mut AVStream) -> bool {
    let codecpar = (*stream).codecpar;
    let codec_name = {
        let name_ptr = avcodec_get_name((*codecpar).codec_id);
        if name_ptr.is_null() {
            None
        } else {
            std::ffi::CStr::from_ptr(name_ptr).to_str().ok()
        }
    };
    let comment_has_cover = if (*stream).metadata.is_null() {
        false
    } else {
        // Default dictionary matching is case-insensitive.
        let key = std::ffi::CString::new("comment").unwrap();
        let entry = av_dict_get((*stream).metadata, key.as_ptr(), std::ptr::null(), 0);
        !entry.is_null()
            && !(*entry).value.is_null()
            && std::ffi::CStr::from_ptr((*entry).value)
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("cover")
    };
    attached_picture_like(
        ((*stream).disposition as u32 & AV_DISPOSITION_ATTACHED_PIC) != 0,
        codec_name,
        comment_has_cover,
        (*stream).duration,
        (*stream).nb_frames,
        frame_rate_is_absurd(&*stream),
    )
}

/// Select the video/audio stream for the host's `streamIdx`.
///
/// `streamIdx` is an index within each media type; attached pictures (cover
/// art) are never exposed as video streams. A missing video terminates
/// Premiere's stream enumeration. An unpaired video uses the first audio track.
pub unsafe fn select_streams(fmt_ctx: *mut AVFormatContext, stream_idx: i32) -> (i32, i32) {
    let mut videos = Vec::new();
    let mut audios = Vec::new();
    for i in 0..(*fmt_ctx).nb_streams {
        let stream = *(*fmt_ctx).streams.add(i as usize);
        let codecpar = (*stream).codecpar;
        match (*codecpar).codec_type {
            AVMEDIA_TYPE_VIDEO if !stream_is_attached_picture(stream) => {
                videos.push(i as i32)
            }
            AVMEDIA_TYPE_AUDIO => audios.push(i as i32),
            _ => {}
        }
    }

    let idx = stream_idx.max(0) as usize;
    let video = videos.get(idx).copied().unwrap_or(-1);
    // Pair an unpaired video stream with the first audio track, but never
    // invent an audio stream for indices past the end: the host enumerates
    // streams until both are -1 (multi-track MKV/TS files must terminate,
    // and audio-only files must not loop back to track 0).
    let audio = audios
        .get(idx)
        .copied()
        .or_else(|| if video != -1 { audios.first().copied() } else { None })
        .unwrap_or(-1);
    (video, audio)
}

pub enum WorkerCommand {
    DecodeVideoFrame(i32),
    Terminate,
}

#[derive(PartialEq, Eq, Clone, Copy)]
pub struct SwsParams {
    pub src_w: i32,
    pub src_h: i32,
    pub src_fmt: i32,
    pub dst_w: i32,
    pub dst_h: i32,
    pub dst_fmt: i32,
    /// AVCOL_SPC_* matrix of the source frame (0 unless known).
    pub colorspace: i32,
    /// AVCOL_RANGE_* of the source frame (0 unless known).
    pub color_range: i32,
}

pub struct CachedSws {
    pub ctx: *mut SwsContext,
    pub params: SwsParams,
}
unsafe impl Send for CachedSws {}
unsafe impl Sync for CachedSws {}

/// Per-clip importer prefs (serialized into the host's opaque prefs buffer
/// via imGetPrefs8/imGetInstancePrefs, parsed back on later calls).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImporterPrefs {
    pub force_software: bool,
    /// 0 = limited (MPEG), 1 = full (JPEG), 2 = auto (from stream tags).
    pub color_range_override: i32,
    pub audio_passthrough: bool,
}

impl Default for ImporterPrefs {
    fn default() -> Self {
        Self {
            force_software: false,
            color_range_override: 2,
            audio_passthrough: false,
        }
    }
}

const IMPORTER_PREFS_MAGIC: u32 = 0x4E4B_5031; // "NKP1"
pub const IMPORTER_PREFS_LEN: usize = 20;

/// Serialize prefs to the opaque host buffer format (little-endian u32s:
/// magic, then force_software, color_range_override, audio_passthrough as 0/1).
pub fn serialize_importer_prefs(prefs: &ImporterPrefs) -> [u8; IMPORTER_PREFS_LEN] {
    let mut buf = [0u8; IMPORTER_PREFS_LEN];
    let write_u32 = |buf: &mut [u8], off: usize, v: u32| {
        buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
    };
    write_u32(&mut buf, 0, IMPORTER_PREFS_MAGIC);
    write_u32(&mut buf, 4, prefs.force_software as u32);
    write_u32(&mut buf, 8, prefs.color_range_override as u32);
    write_u32(&mut buf, 12, prefs.audio_passthrough as u32);
    buf
}

/// Parse a prefs buffer previously produced by `serialize_importer_prefs`.
/// Returns None for foreign/short buffers.
pub fn parse_importer_prefs(bytes: &[u8]) -> Option<ImporterPrefs> {
    if bytes.len() < IMPORTER_PREFS_LEN {
        return None;
    }
    let read_u32 = |off: usize| -> Option<u32> {
        Some(u32::from_le_bytes(bytes[off..off + 4].try_into().ok()?))
    };
    if read_u32(0)? != IMPORTER_PREFS_MAGIC {
        return None;
    }
    Some(ImporterPrefs {
        force_software: read_u32(4)? != 0,
        color_range_override: read_u32(8)? as i32,
        audio_passthrough: read_u32(12)? != 0,
    })
}

/// Parse prefs from a host-provided opaque pointer (may be null or foreign).
pub unsafe fn parse_importer_prefs_ptr(ptr: *mut c_void) -> Option<ImporterPrefs> {
    if ptr.is_null() {
        return None;
    }
    let bytes = std::slice::from_raw_parts(ptr as *const u8, IMPORTER_PREFS_LEN);
    parse_importer_prefs(bytes)
}

/// Mutable audio decode state, owned behind a Mutex so importer callbacks
/// only ever hold a shared reference to ImporterShared.
pub struct AudioBufferState {
    pub buffer: Vec<Vec<f32>>,
    pub start_sample: i64,
    pub needs_first_pts: bool,
    /// Cursor into `buffer[ch]` to avoid O(n) `Vec::drain` shifts on every read.
    pub read_offset: usize,
    /// Reusable scratch buffers for `swr_convert`.
    pub resample_scratch: Vec<Vec<f32>>,
}

impl AudioBufferState {
    pub fn available_len(&self, num_channels: usize) -> usize {
        let ch_count = num_channels.min(self.buffer.len());
        self.buffer[..ch_count]
            .iter()
            .map(|c| c.len().saturating_sub(self.read_offset))
            .min()
            .unwrap_or(0)
    }

    pub fn advance(&mut self, count: usize, num_channels: usize) {
        let ch_count = num_channels.min(self.buffer.len());
        self.read_offset = self.read_offset.saturating_add(count);
        let min_rem = self.available_len(ch_count);
        if min_rem == 0 {
            for ch in 0..ch_count {
                self.buffer[ch].clear();
            }
            self.read_offset = 0;
            return;
        }
        let max_len = self.buffer[..ch_count]
            .iter()
            .map(|c| c.len())
            .max()
            .unwrap_or(0);
        if self.read_offset >= 4096 && self.read_offset.saturating_mul(2) >= max_len {
            let offset = self.read_offset;
            for ch in 0..ch_count {
                let drain_end = offset.min(self.buffer[ch].len());
                self.buffer[ch].drain(0..drain_end);
            }
            self.read_offset = 0;
        }
    }

    pub fn clear_buffers(&mut self, num_channels: usize) {
        let ch_count = num_channels.min(self.buffer.len());
        for ch in 0..ch_count {
            self.buffer[ch].clear();
        }
        self.read_offset = 0;
    }

    pub fn prepend_zeros(&mut self, gap: usize, num_channels: usize) {
        if gap == 0 {
            return;
        }
        let ch_count = num_channels.min(self.buffer.len());
        if self.read_offset >= gap {
            let new_offset = self.read_offset - gap;
            for ch in 0..ch_count {
                self.buffer[ch][new_offset..self.read_offset].fill(0.0);
            }
            self.read_offset = new_offset;
        } else {
            let old_offset = self.read_offset;
            for ch in 0..ch_count {
                let rem = &self.buffer[ch][old_offset.min(self.buffer[ch].len())..];
                let mut zeros = Vec::with_capacity(gap + rem.len());
                zeros.resize(gap, 0.0f32);
                zeros.extend_from_slice(rem);
                self.buffer[ch] = zeros;
            }
            self.read_offset = 0;
        }
    }
}

/// State shared between the synchronous importer instance and any async
/// importer created from it. The async importer owns an `Arc` clone, so it
/// stays valid after the host closes the synchronous file instance (the SDK
/// explicitly requires async private data not to link to the standard
/// importer).
pub struct ImporterShared {
    pub ffmpeg: Arc<Mutex<FFmpegContext>>,
    pub video_stream_idx: i32,
    pub audio_stream_idx: i32,
    /// Channel count reported to the host in imGetInfo8.
    pub audio_channels: i32,

    // Threading and Cache
    pub cache: Arc<(Mutex<CacheState>, Condvar)>,
    pub worker_tx: Sender<WorkerCommand>,
    pub worker_thread: Mutex<Option<JoinHandle<()>>>,

    pub audio: Mutex<AudioBufferState>,
    /// Source video bit depth (8 for SDR). Gates 32f/16u pixel-format
    /// preference in the async importer (SDR stays on the 8u fast path).
    pub bit_depth: u8,
    /// Per-clip prefs from imGetPrefs8/config (applied at open time).
    pub prefs: ImporterPrefs,
    pub hw_device_ctx: *mut AVBufferRef,
    pub last_decoded_frame: Mutex<i32>,
    pub temp_bgra64_buffer: Mutex<Vec<u16>>,
    pub sws_cache: Mutex<Vec<CachedSws>>,
}
unsafe impl Send for ImporterShared {}
unsafe impl Sync for ImporterShared {}

// Premiere can supply an invalid file handle or call back after close.
// Resolve opaque instance IDs before accessing the importer state.
static INSTANCES: OnceLock<Mutex<HashMap<usize, Arc<ImporterShared>>>> = OnceLock::new();
static NEXT_INSTANCE: AtomicUsize = AtomicUsize::new(1);

fn instances() -> &'static Mutex<HashMap<usize, Arc<ImporterShared>>> {
    INSTANCES.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn register_instance(shared: Arc<ImporterShared>) -> *mut c_void {
    let id = NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed);
    instances().lock().unwrap_or_else(|err| err.into_inner()).insert(id, shared);
    std::ptr::without_provenance_mut(id)
}

pub fn get_instance(handle: *mut c_void) -> Option<Arc<ImporterShared>> {
    instances().lock().unwrap_or_else(|err| err.into_inner()).get(&handle.addr()).cloned()
}

pub fn remove_instance(handle: *mut c_void) -> Option<Arc<ImporterShared>> {
    instances().lock().unwrap_or_else(|err| err.into_inner()).remove(&handle.addr())
}

impl Drop for ImporterShared {
    fn drop(&mut self) {
        // Stop background thread
        let _ = self.worker_tx.send(WorkerCommand::Terminate);
        // Extract the handle first so join() never runs while holding the
        // worker_thread mutex.
        let handle = self
            .worker_thread
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }

        unsafe {
            // Free the cache frames (guard dropped at block end, before
            // taking sws_cache/ffmpeg locks below).
            {
                let cache_guard = self.cache.0.lock().unwrap_or_else(|e| e.into_inner());
                for f in &cache_guard.frame_cache {
                    let mut frame_ptr = f.frame;
                    if !frame_ptr.is_null() {
                        av_frame_free(&mut frame_ptr);
                    }
                }
            }

            if !self.hw_device_ctx.is_null() {
                av_buffer_unref(&mut self.hw_device_ctx);
            }

            let mut sws_guard = self.sws_cache.lock().unwrap_or_else(|e| e.into_inner());
            for cached in sws_guard.drain(..) {
                if !cached.ctx.is_null() {
                    sws_freeContext(cached.ctx);
                }
            }

            // Free context struct itself
            let mut ffmpeg = self.ffmpeg.lock().unwrap_or_else(|e| e.into_inner());
            if !ffmpeg.packet.is_null() {
                av_packet_free(&mut ffmpeg.packet);
            }
            if !ffmpeg.audio_packet.is_null() {
                av_packet_free(&mut ffmpeg.audio_packet);
            }
            if !ffmpeg.frame.is_null() {
                av_frame_free(&mut ffmpeg.frame);
            }
            if !ffmpeg.codec_ctx.is_null() {
                avcodec_free_context(&mut ffmpeg.codec_ctx);
            }
            if !ffmpeg.audio_frame.is_null() {
                av_frame_free(&mut ffmpeg.audio_frame);
            }
            if !ffmpeg.audio_codec_ctx.is_null() {
                avcodec_free_context(&mut ffmpeg.audio_codec_ctx);
            }
            if !ffmpeg.swr_ctx.is_null() {
                swr_free(&mut ffmpeg.swr_ctx);
            }
            if !ffmpeg.format_ctx.is_null() {
                avformat_close_input(&mut ffmpeg.format_ctx);
            }
            if !ffmpeg.audio_format_ctx.is_null() {
                avformat_close_input(&mut ffmpeg.audio_format_ctx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_art_does_not_extend_stream_enumeration() {
        unsafe {
            let mut cover = std::mem::zeroed::<AVCodecParameters>();
            cover.codec_type = AVMEDIA_TYPE_VIDEO;
            let mut video = std::mem::zeroed::<AVCodecParameters>();
            video.codec_type = AVMEDIA_TYPE_VIDEO;
            let mut audio = std::mem::zeroed::<AVCodecParameters>();
            audio.codec_type = AVMEDIA_TYPE_AUDIO;

            let mut cover_stream = std::mem::zeroed::<AVStream>();
            cover_stream.codecpar = &mut cover;
            cover_stream.disposition = AV_DISPOSITION_ATTACHED_PIC as i32;
            let mut audio_stream = std::mem::zeroed::<AVStream>();
            audio_stream.codecpar = &mut audio;
            let mut video_stream = std::mem::zeroed::<AVStream>();
            video_stream.codecpar = &mut video;
            let mut streams = [&mut cover_stream as *mut _, &mut audio_stream, &mut video_stream];
            let mut input = std::mem::zeroed::<AVFormatContext>();
            input.nb_streams = streams.len() as u32;
            input.streams = streams.as_mut_ptr();

            assert_eq!(select_streams(&mut input, 0), (2, 1));
            assert_eq!(select_streams(&mut input, 1).0, -1);
        }
    }

    unsafe fn video_stream(
        codecpar: &mut AVCodecParameters,
        codec_id: AVCodecID,
        duration: i64,
        nb_frames: i64,
        fps_num: i32,
        fps_den: i32,
    ) -> AVStream {
        let mut stream = std::mem::zeroed::<AVStream>();
        codecpar.codec_type = AVMEDIA_TYPE_VIDEO;
        codecpar.codec_id = codec_id;
        stream.codecpar = codecpar;
        stream.duration = duration;
        stream.nb_frames = nb_frames;
        stream.avg_frame_rate = AVRational { num: fps_num, den: fps_den };
        stream
    }

    unsafe fn audio_stream(codecpar: &mut AVCodecParameters) -> AVStream {
        let mut stream = std::mem::zeroed::<AVStream>();
        codecpar.codec_type = AVMEDIA_TYPE_AUDIO;
        stream.codecpar = codecpar;
        stream
    }

    #[test]
    fn matroska_cover_without_attached_pic_disposition_is_not_video() {
        unsafe {
            // Reporter's opus_test.mkv: MJPEG cover (no disposition bit,
            // zero duration, absurd 30000 fps) + Opus audio + a real VP9.
            let mut cover_par = std::mem::zeroed::<AVCodecParameters>();
            let mut cover = video_stream(&mut cover_par, AV_CODEC_ID_MJPEG, 0, 1, 30000, 1);
            let mut audio_par = std::mem::zeroed::<AVCodecParameters>();
            let mut audio = audio_stream(&mut audio_par);
            let mut vp9_par = std::mem::zeroed::<AVCodecParameters>();
            let mut vp9 = video_stream(&mut vp9_par, AV_CODEC_ID_VP9, 474, 475, 30, 1);

            let mut streams = [
                &mut cover as *mut AVStream,
                &mut audio,
                &mut vp9 as *mut AVStream,
            ];
            let mut input = std::mem::zeroed::<AVFormatContext>();
            input.nb_streams = streams.len() as u32;
            input.streams = streams.as_mut_ptr();

            assert_eq!(select_streams(&mut input, 0), (2, 1));
            assert_eq!(select_streams(&mut input, 1).0, -1);

            // Without the VP9 track the same cover must yield audio-only.
            let mut streams = [&mut cover as *mut AVStream, &mut audio as *mut AVStream];
            input.nb_streams = streams.len() as u32;
            input.streams = streams.as_mut_ptr();
            assert_eq!(select_streams(&mut input, 0), (-1, 1));
        }
    }

    #[test]
    fn still_image_heuristic_never_hides_real_video_codecs() {
        // VP9 with degenerate timing must stay video (codec gate).
        assert!(!attached_picture_like(false, Some("vp9"), true, 0, 1, true));
        assert!(!attached_picture_like(false, Some("av1"), true, 0, 1, true));
        // Moving MJPEG video must stay video.
        assert!(!attached_picture_like(false, Some("mjpeg"), false, 100, 900, false));
        // Cover signals on a still-image codec are cover art.
        assert!(attached_picture_like(false, Some("mjpeg"), true, 100, 900, false));
        assert!(attached_picture_like(false, Some("png"), false, 100, 1, false));
        assert!(attached_picture_like(false, Some("mjpeg"), false, 0, 0, true));
        assert!(attached_picture_like(true, Some("vp9"), false, 100, 900, false));
    }

    #[test]
    fn multi_track_audio_enumeration_terminates() {
        unsafe {
            // 1 video + 3 audio (OBS-style): stream 0 pairs V0+A0, streams
            // 1..2 are the additional audio tracks, stream 3 ends enumeration.
            let mut vpar = std::mem::zeroed::<AVCodecParameters>();
            let mut v = video_stream(&mut vpar, AV_CODEC_ID_VP9, 100, 900, 30, 1);
            let mut apars = [std::mem::zeroed::<AVCodecParameters>(),
                             std::mem::zeroed::<AVCodecParameters>(),
                             std::mem::zeroed::<AVCodecParameters>()];
            let mut a0 = audio_stream(&mut apars[0]);
            let mut a1 = audio_stream(&mut apars[1]);
            let mut a2 = audio_stream(&mut apars[2]);
            let mut streams = [
                &mut v as *mut AVStream,
                &mut a0 as *mut AVStream,
                &mut a1 as *mut AVStream,
                &mut a2 as *mut AVStream,
            ];
            let mut input = std::mem::zeroed::<AVFormatContext>();
            input.nb_streams = streams.len() as u32;
            input.streams = streams.as_mut_ptr();

            assert_eq!(select_streams(&mut input, 0), (0, 1));
            assert_eq!(select_streams(&mut input, 1), (-1, 2));
            assert_eq!(select_streams(&mut input, 2), (-1, 3));
            assert_eq!(select_streams(&mut input, 3), (-1, -1));
        }
    }

    #[test]
    fn multi_video_streams_enumerate_as_separate_streams() {
        unsafe {
            // 2 video + 2 audio (multi-stream file): stream 0 = V0+A0,
            // stream 1 = V1+A1, stream 2 ends enumeration. Every video
            // stream must be reachable through streamIdx (Issue #5).
            let mut vpars = [std::mem::zeroed::<AVCodecParameters>(),
                             std::mem::zeroed::<AVCodecParameters>()];
            let mut v0 = video_stream(&mut vpars[0], AV_CODEC_ID_VP9, 100, 900, 30, 1);
            let mut v1 = video_stream(&mut vpars[1], AV_CODEC_ID_AV1, 100, 900, 25, 1);
            let mut apars = [std::mem::zeroed::<AVCodecParameters>(),
                             std::mem::zeroed::<AVCodecParameters>()];
            let mut a0 = audio_stream(&mut apars[0]);
            let mut a1 = audio_stream(&mut apars[1]);
            let mut streams = [
                &mut v0 as *mut AVStream,
                &mut a0 as *mut AVStream,
                &mut v1 as *mut AVStream,
                &mut a1 as *mut AVStream,
            ];
            let mut input = std::mem::zeroed::<AVFormatContext>();
            input.nb_streams = streams.len() as u32;
            input.streams = streams.as_mut_ptr();

            assert_eq!(select_streams(&mut input, 0), (0, 1));
            assert_eq!(select_streams(&mut input, 1), (2, 3));
            assert_eq!(select_streams(&mut input, 2), (-1, -1));

            // Two video tracks but a single audio track: the unpaired video
            // stream pairs with the first (only) audio track.
            let mut streams = [
                &mut v0 as *mut AVStream,
                &mut a0 as *mut AVStream,
                &mut v1 as *mut AVStream,
            ];
            input.nb_streams = streams.len() as u32;
            input.streams = streams.as_mut_ptr();
            assert_eq!(select_streams(&mut input, 0), (0, 1));
            assert_eq!(select_streams(&mut input, 1), (2, 1));
            assert_eq!(select_streams(&mut input, 2), (-1, -1));
        }
    }

    #[test]
    fn audio_only_enumeration_terminates() {
        unsafe {
            let mut apar = std::mem::zeroed::<AVCodecParameters>();
            let mut a = audio_stream(&mut apar);
            let mut streams = [&mut a as *mut AVStream];
            let mut input = std::mem::zeroed::<AVFormatContext>();
            input.nb_streams = streams.len() as u32;
            input.streams = streams.as_mut_ptr();

            assert_eq!(select_streams(&mut input, 0), (-1, 0));
            assert_eq!(select_streams(&mut input, 1), (-1, -1));
        }
    }

    #[test]
    fn importer_prefs_serialize_roundtrip() {
        let prefs = ImporterPrefs {
            force_software: true,
            color_range_override: 1,
            audio_passthrough: true,
        };
        let bytes = serialize_importer_prefs(&prefs);
        assert_eq!(parse_importer_prefs(&bytes), Some(prefs));
        // Foreign/truncated buffers are rejected.
        assert_eq!(parse_importer_prefs(&[0u8; 20]), None);
        assert_eq!(parse_importer_prefs(&bytes[..10]), None);
        assert_eq!(
            parse_importer_prefs(&serialize_importer_prefs(&ImporterPrefs::default())),
            Some(ImporterPrefs::default())
        );
    }

    #[test]
    fn moving_mjpeg_stays_video_in_select_streams() {
        unsafe {
            let mut par = std::mem::zeroed::<AVCodecParameters>();
            let mut video = video_stream(&mut par, AV_CODEC_ID_MJPEG, 100, 900, 30, 1);
            let mut audio_par = std::mem::zeroed::<AVCodecParameters>();
            let mut audio = audio_stream(&mut audio_par);
            let mut streams = [&mut video as *mut AVStream, &mut audio as *mut AVStream];
            let mut input = std::mem::zeroed::<AVFormatContext>();
            input.nb_streams = streams.len() as u32;
            input.streams = streams.as_mut_ptr();
            assert_eq!(select_streams(&mut input, 0), (0, 1));
        }
    }

    #[test]
    fn audio_buffer_state_cursor_and_compaction() {
        let mut state = AudioBufferState {
            buffer: vec![vec![1.0, 2.0, 3.0, 4.0], vec![10.0, 20.0, 30.0, 40.0]],
            start_sample: 0,
            needs_first_pts: false,
            read_offset: 0,
            resample_scratch: Vec::new(),
        };
        assert_eq!(state.available_len(2), 4);
        state.advance(2, 2);
        assert_eq!(state.read_offset, 2);
        assert_eq!(state.available_len(2), 2);
        // In-place prepend reuses space before read_offset without reallocating.
        state.prepend_zeros(2, 2);
        assert_eq!(state.read_offset, 0);
        assert_eq!(state.buffer[0], vec![0.0, 0.0, 3.0, 4.0]);
        assert_eq!(state.buffer[1], vec![0.0, 0.0, 30.0, 40.0]);
        // Reallocating prepend when read_offset < gap.
        state.prepend_zeros(1, 2);
        assert_eq!(state.read_offset, 0);
        assert_eq!(state.buffer[0], vec![0.0, 0.0, 0.0, 3.0, 4.0]);
        // Consuming all samples resets buffers and offset.
        state.advance(5, 2);
        assert_eq!(state.read_offset, 0);
        assert!(state.buffer[0].is_empty());
        assert_eq!(state.available_len(2), 0);

        // Large buffer compacts when read_offset >= 4096 and >= half max_len.
        state.buffer = vec![vec![1.0; 6000], vec![2.0; 6000]];
        state.advance(4096, 2);
        assert_eq!(state.read_offset, 0);
        assert_eq!(state.buffer[0].len(), 1904);
        assert_eq!(state.available_len(2), 1904);
    }
}
