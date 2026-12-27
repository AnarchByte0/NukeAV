use std::ffi::c_void;
use std::ptr;
use crate::*;
use crate::ffmpeg_ffi::*;
use crate::importer::types::{get_instance, ImporterShared, CachedFrame, WorkerCommand, CacheState, FFmpegContext, SwsParams, CachedSws};
use std::sync::{Arc, Mutex, Condvar};
use std::time::Duration;

// Constants for decoding logic
// Long-GOP sources (H.264/HEVC web releases) put keyframes 100-300 frames apart.
// Decoding forward from the current position is cheaper than seeking back to an
// earlier keyframe, so only seek for genuinely large jumps.
const SEEK_THRESHOLD_FRAMES: i32 = 120;         // Frames ahead before seeking
const MAX_DECODE_ATTEMPTS: i32 = 20000;         // Max decode loop iterations (covers a full long GOP)
// Cache a small window of frames just before the target so retiming tools
// (Twixtor, frame blending) and backward scrubbing hit cache.
const PREROLL_CACHE_FRAMES: i32 = 8;
const CONDVAR_TIMEOUT_SECS: u64 = 5;            // Condvar wait timeout

// AV_NOPTS_VALUE = INT64_MIN (i64::MIN) per FFmpeg definition
// Not exposed by bindgen, so we define it locally with the correct value
const AV_NOPTS_VALUE: i64 = i64::MIN;
// FFERRTAG('E','O','F',' ') = -541478725; function-like macro, not in bindgen output.
const AVERROR_EOF: i32 = -541_478_725;

/// Where an MPEG-TS seek should land.
#[derive(Debug, PartialEq, Eq)]
enum TsSeekPlan {
    /// Seek to byte 0; only valid near the start of the file.
    ByteZero,
    /// Timestamp seek (AVSEEK_FLAG_BACKWARD) to this pts.
    Timestamp(i64),
}

/// Pure MPEG-TS seek calculation: preroll `preroll_secs` before the
/// target so HEVC reference pictures can be recovered. Byte-0 seeking
/// is only used when the prerolled position is at or before the stream
/// origin; late seeks in long recordings keep growing the timestamp
/// preroll instead of jumping back to the start of the file.
fn ts_seek_plan(
    target_pts: i64,
    origin: i64,
    preroll_secs: f64,
    time_base_num: i32,
    time_base_den: i32,
) -> TsSeekPlan {
    let preroll = if time_base_den > 0 {
        (preroll_secs * time_base_den as f64 / time_base_num.max(1) as f64) as i64
    } else {
        0
    };
    let seek_pts = target_pts.saturating_sub(preroll);
    if seek_pts <= origin {
        TsSeekPlan::ByteZero
    } else {
        TsSeekPlan::Timestamp(seek_pts)
    }
}

/// Map an `AVCOL_SPC_*` value to an `SWS_CS_*` matrix for sws conversion.
/// Unspecified matrices default to BT.709 for HD widths and BT.601 for SD,
/// instead of swscale's BT.601 default shifting colors on HD sources.
fn importer_sws_matrix(colorspace: i32, src_w: i32) -> i32 {
    match colorspace {
        x if x == AVCOL_SPC_BT2020_NCL as i32 || x == AVCOL_SPC_BT2020_CL as i32 => {
            SWS_CS_BT2020 as i32
        }
        x if x == AVCOL_SPC_BT709 as i32 => SWS_CS_ITU709 as i32,
        x if x == AVCOL_SPC_BT470BG as i32 || x == AVCOL_SPC_SMPTE170M as i32 => {
            SWS_CS_ITU601 as i32
        }
        x if x == AVCOL_SPC_SMPTE240M as i32 => SWS_CS_SMPTE240M as i32,
        _ => {
            if src_w >= 1280 {
                SWS_CS_ITU709 as i32
            } else {
                SWS_CS_ITU601 as i32
            }
        }
    }
}

/// Checked pixel count: cast to usize BEFORE multiplying so large frame
/// dimensions cannot overflow i32.
fn checked_pixel_count(width: i32, height: i32) -> Option<usize> {
    if width <= 0 || height <= 0 {
        return None;
    }
    (width as usize).checked_mul(height as usize)
}

fn pts_to_frame(pts: i64, start_time: i64, time_base: AVRational, avg_frame_rate: AVRational) -> i32 {
    if pts == AV_NOPTS_VALUE {
        return 0;
    }
    let pts_offset = if start_time != AV_NOPTS_VALUE {
        pts.checked_sub(start_time).unwrap_or(0)
    } else {
        pts
    };
    if avg_frame_rate.num > 0 && avg_frame_rate.den > 0 && time_base.num > 0 && time_base.den > 0 {
        let fps = avg_frame_rate.num as f64 / avg_frame_rate.den as f64;
        let time_sec = pts_offset as f64 * (time_base.num as f64 / time_base.den as f64);
        (time_sec * fps).round() as i32
    } else {
        0
    }
}

fn is_hw_frame_format(fmt: AVPixelFormat) -> bool {
    fmt == AV_PIX_FMT_D3D11
        || fmt == AV_PIX_FMT_D3D11VA_VLD
        || fmt == AV_PIX_FMT_DXVA2_VLD
        || fmt == AV_PIX_FMT_CUDA
        || fmt == AV_PIX_FMT_VIDEOTOOLBOX
}

/// VFR gap: the previously decoded frame is still the active frame at
/// `requested_frame`, and decoding overshot to `decoded_frame`.
fn vfr_gap_should_clamp(prev_frame: i32, requested_frame: i32, decoded_frame: i32) -> bool {
    prev_frame != i32::MIN && prev_frame < requested_frame && decoded_frame > requested_frame
}

/// Background thread worker loop for decoding video frames
pub fn worker_thread_loop(
    ffmpeg: Arc<Mutex<FFmpegContext>>,
    video_stream_idx: i32,
    cache: Arc<(Mutex<CacheState>, Condvar)>,
    rx: std::sync::mpsc::Receiver<WorkerCommand>,
) {
    let mut last_decoded_frame = -999999;
    let mut last_pixel_format = None;
    // Kept across commands: at EOF a later request may decode nothing, and
    // must still be clamped to the last frame seen earlier.
    let mut last_frame_number = i32::MIN;
    let mut last_frame_clone: *mut AVFrame = ptr::null_mut();

    while let Ok(cmd) = rx.recv() {
        match cmd {
            WorkerCommand::DecodeVideoFrame(mut requested_frame) => {
                // Drain stale queued requests (timeline scrubbing can queue
                // hundreds of obsolete decodes): keep only the most recent.
                let mut terminate_after = false;
                while let Ok(next_cmd) = rx.try_recv() {
                    match next_cmd {
                        WorkerCommand::DecodeVideoFrame(next_frame) => {
                            if next_frame != requested_frame {
                                let superseded = requested_frame;
                                requested_frame = next_frame;
                                {
                                    let mut cache_guard = cache.0.lock().unwrap_or_else(|e| e.into_inner());
                                    cache_guard.decoding_in_progress.remove(&superseded);
                                }
                                cache.1.notify_all();
                            }
                        }
                        WorkerCommand::Terminate => {
                            terminate_after = true;
                            break;
                        }
                    }
                }
                // Check if already in cache
                {
                    let mut guard = cache.0.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.frame_cache.iter().any(|f| f.frame_number == requested_frame) {
                        guard.decoding_in_progress.remove(&requested_frame);
                        drop(guard);
                        cache.1.notify_all();
                        if terminate_after {
                            break;
                        }
                        continue;
                    }
                }
                if terminate_after {
                    {
                        let mut guard = cache.0.lock().unwrap_or_else(|e| e.into_inner());
                        guard.decoding_in_progress.remove(&requested_frame);
                    }
                    cache.1.notify_all();
                    break;
                }

                // Lock context to perform seek and decode
                let mut ffmpeg_guard = ffmpeg.lock().unwrap_or_else(|e| e.into_inner());
                let ffmpeg = &mut *ffmpeg_guard;

                unsafe {
                    let stream = *(*ffmpeg.format_ctx).streams.add(video_stream_idx as usize);
                    let time_base = (*stream).time_base;
                    let mut avg_frame_rate = (*stream).avg_frame_rate;
                    if avg_frame_rate.num <= 0 || avg_frame_rate.den <= 0 {
                        // Some streams only expose r_frame_rate; without a
                        // valid rate pts_to_frame would always return 0.
                        avg_frame_rate = (*stream).r_frame_rate;
                    }
                    let start_time = (*stream).start_time;
                    let demuxer = (*ffmpeg.format_ctx).iformat;
                    let is_ts = !demuxer.is_null() && !(*demuxer).name.is_null()
                        && std::ffi::CStr::from_ptr((*demuxer).name).to_bytes().starts_with(b"mpegts");

                    let fps = if avg_frame_rate.num > 0 && avg_frame_rate.den > 0 {
                        avg_frame_rate.num as f64 / avg_frame_rate.den as f64
                    } else {
                        24.0
                    };
                    let time_sec = requested_frame as f64 / fps;
                    let mut base_pts = if time_base.num > 0 && time_base.den > 0 {
                        (time_sec / (time_base.num as f64 / time_base.den as f64)) as i64
                    } else {
                        0
                    };
                    if start_time != AV_NOPTS_VALUE {
                        base_pts = base_pts.checked_add(start_time).unwrap_or(i64::MAX);
                    }
                    let target_pts = base_pts;

                    // Only seek if going backwards or jumping forward by more than SEEK_THRESHOLD_FRAMES
                    let needs_seek = requested_frame < last_decoded_frame || requested_frame > last_decoded_frame + SEEK_THRESHOLD_FRAMES;
                    if needs_seek {
                        // Decode from the preceding keyframe: seeking with
                        // AVSEEK_FLAG_ANY can land on a non-keyframe and
                        // produce corrupt frames with missing references.
                        // MPEG-TS timestamp seeking is not necessarily keyframe
                        // seeking. Preroll to recover HEVC reference pictures.
                        let origin = if start_time == AV_NOPTS_VALUE { 0 } else { start_time };
                        let seek_res = if is_ts {
                            match ts_seek_plan(target_pts, origin, 5.0, time_base.num, time_base.den) {
                                TsSeekPlan::ByteZero => av_seek_frame(ffmpeg.format_ctx, -1, 0, AVSEEK_FLAG_BYTE as i32),
                                TsSeekPlan::Timestamp(seek_pts) => av_seek_frame(ffmpeg.format_ctx, video_stream_idx, seek_pts, AVSEEK_FLAG_BACKWARD as i32),
                            }
                        } else {
                            av_seek_frame(ffmpeg.format_ctx, video_stream_idx, target_pts, AVSEEK_FLAG_BACKWARD as i32)
                        };
                        if seek_res < 0 {
                            crate::log_debug!("worker: seek to frame {} failed: {}", requested_frame, seek_res);
                            // Do NOT break the worker loop: clear the pending
                            // flag, wake waiters, and take the next command.
                            drop(ffmpeg_guard);
                            {
                                let mut cache_guard = cache.0.lock().unwrap_or_else(|e| e.into_inner());
                                cache_guard.decoding_in_progress.remove(&requested_frame);
                            }
                            cache.1.notify_all();
                            if terminate_after {
                                break;
                            }
                            continue;
                        }
                        avcodec_flush_buffers(ffmpeg.codec_ctx);
                        last_frame_number = i32::MIN;
                        av_frame_free(&mut last_frame_clone);
                    }

                    let mut decode_attempts = 0;
                    let mut overshoot_seeks = 0;
                    let mut flushed = false;
                    let mut reached_eof = false;
                    let mut pending_packet = false;
                    loop {
                        let receive_res = avcodec_receive_frame(ffmpeg.codec_ctx, ffmpeg.frame);
                        if receive_res == 0 {
                            let fmt = (*ffmpeg.frame).format;
                            let is_hw = is_hw_frame_format(fmt);
                            if last_pixel_format != Some(fmt) {
                                let backend = match fmt {
                                    AV_PIX_FMT_CUDA => "CUDA/NVDEC",
                                    AV_PIX_FMT_D3D11 | AV_PIX_FMT_D3D11VA_VLD => "D3D11VA",
                                    _ if is_hw => "other hardware",
                                    _ => "software",
                                };
                                crate::log_debug!("Decoded frame backend: {} (format {})", backend, fmt);
                                last_pixel_format = Some(fmt);
                            }

                            // Read the timestamp BEFORE any GPU->CPU transfer so
                            // intermediate GOP frames can be skipped on the GPU
                            // instead of transferring every frame to RAM.
                            let pts = if (*ffmpeg.frame).best_effort_timestamp != AV_NOPTS_VALUE {
                                (*ffmpeg.frame).best_effort_timestamp
                            } else {
                                (*ffmpeg.frame).pts
                            };
                            let decoded_frame = pts_to_frame(pts, start_time, time_base, avg_frame_rate);

                            let mut sw_frame: *mut AVFrame = ptr::null_mut();
                            let target_frame = if is_hw && decoded_frame >= requested_frame - PREROLL_CACHE_FRAMES {
                                sw_frame = av_frame_alloc();
                                if sw_frame.is_null() {
                                    crate::log_debug!("worker: av_frame_alloc failed for HW transfer");
                                    break;
                                }
                                if av_hwframe_transfer_data(sw_frame, ffmpeg.frame, 0) == 0 {
                                    // Preserve color tags (matrix/range) for YUV->RGB conversion
                                    av_frame_copy_props(sw_frame, ffmpeg.frame);
                                    (*sw_frame).pts = (*ffmpeg.frame).pts;
                                    (*sw_frame).best_effort_timestamp = (*ffmpeg.frame).best_effort_timestamp;
                                    sw_frame
                                } else {
                                    // Never cache/serve a GPU frame: it would
                                    // be fed to sws_scale as CPU planes.
                                    crate::log_debug!("worker: HW transfer failed for frame={}", decoded_frame);
                                    av_frame_free(&mut sw_frame);
                                    break;
                                }
                            } else {
                                // Software frame, or HW frame far behind the
                                // request: keep the (cheap, ref-counted) HW
                                // frame and skip the GPU->CPU transfer.
                                ffmpeg.frame
                            };

                            // Remember the last frame actually seen so an
                            // end-of-stream or VFR request can be clamped
                            // instead of failing forever. Keep the previous
                            // frame clone separately for the VFR-gap case.
                            let prev_frame_number = last_frame_number;
                            let mut prev_frame_clone = last_frame_clone;
                            last_frame_number = decoded_frame;
                            last_frame_clone = av_frame_clone(target_frame);

                            if decoded_frame == requested_frame {
                                let cloned = if !sw_frame.is_null() {
                                    // Transfer ownership of the fresh CPU frame directly
                                    // into the cache instead of cloning and freeing it.
                                    let frame = sw_frame;
                                    sw_frame = ptr::null_mut();
                                    frame
                                } else {
                                    av_frame_clone(target_frame)
                                };
                                if cloned.is_null() {
                                    crate::log_debug!("handle_import_image: av_frame_clone failed for frame={}", requested_frame);
                                    if !sw_frame.is_null() {
                                        av_frame_free(&mut sw_frame);
                                    }
                                    av_frame_free(&mut prev_frame_clone);
                                    break;
                                }
                                let mut cache_guard = cache.0.lock().unwrap_or_else(|e| e.into_inner());
                                let limit = crate::utils::importer::get_dynamic_cache_size();
                                if cache_guard.frame_cache.len() >= limit
                                    && let Some(mut oldest) = cache_guard.frame_cache.pop_front() {
                                        av_frame_free(&mut oldest.frame);
                                    }
                                cache_guard.frame_cache.push_back(CachedFrame {
                                    frame_number: requested_frame,
                                    frame: cloned,
                                });
                                last_decoded_frame = requested_frame;
                                if !sw_frame.is_null() {
                                    av_frame_free(&mut sw_frame);
                                }
                                av_frame_free(&mut prev_frame_clone);
                                break;
                            }
                            if decoded_frame < requested_frame {
                                if decoded_frame >= requested_frame - PREROLL_CACHE_FRAMES {
                                    let mut cache_guard = cache.0.lock().unwrap_or_else(|e| e.into_inner());
                                    if !cache_guard.frame_cache.iter().any(|f| f.frame_number == decoded_frame) {
                                        let cloned = av_frame_clone(target_frame);
                                        if !cloned.is_null() {
                                            let limit = crate::utils::importer::get_dynamic_cache_size();
                                            if cache_guard.frame_cache.len() >= limit
                                                && let Some(mut oldest) = cache_guard.frame_cache.pop_front() {
                                                    av_frame_free(&mut oldest.frame);
                                                }
                                            cache_guard.frame_cache.push_back(CachedFrame {
                                                frame_number: decoded_frame,
                                                frame: cloned,
                                            });
                                        }
                                    }
                                }
                                if !sw_frame.is_null() {
                                    av_frame_free(&mut sw_frame);
                                }
                                av_frame_free(&mut prev_frame_clone);
                                continue;
                            }
                            if decoded_frame > requested_frame {
                                // Overshot (VFR, dropped frame or rounding):
                                // cache the frame under its real number.
                                // Never serve it as `requested_frame`.
                                let cloned = av_frame_clone(target_frame);
                                if cloned.is_null() {
                                    crate::log_debug!("handle_import_image: av_frame_clone failed for decoded_frame={}", decoded_frame);
                                } else {
                                    let mut cache_guard = cache.0.lock().unwrap_or_else(|e| e.into_inner());
                                    let limit = crate::utils::importer::get_dynamic_cache_size();
                                    if cache_guard.frame_cache.len() >= limit
                                        && let Some(mut oldest) = cache_guard.frame_cache.pop_front() {
                                            av_frame_free(&mut oldest.frame);
                                        }
                                    cache_guard.frame_cache.push_back(CachedFrame {
                                        frame_number: decoded_frame,
                                        frame: cloned,
                                    });
                                }
                                if !sw_frame.is_null() {
                                    av_frame_free(&mut sw_frame);
                                }
                                if vfr_gap_should_clamp(prev_frame_number, requested_frame, decoded_frame)
                                    && !prev_frame_clone.is_null()
                                    && !is_hw_frame_format((*prev_frame_clone).format)
                                {
                                    // VFR gap: the previous frame is still the
                                    // active frame at requested_frame. Serve a
                                    // clone of it under the requested number.
                                    let mut cache_guard = cache.0.lock().unwrap_or_else(|e| e.into_inner());
                                    let limit = crate::utils::importer::get_dynamic_cache_size();
                                    if cache_guard.frame_cache.len() >= limit
                                        && let Some(mut oldest) = cache_guard.frame_cache.pop_front() {
                                            av_frame_free(&mut oldest.frame);
                                        }
                                    cache_guard.frame_cache.push_back(CachedFrame {
                                        frame_number: requested_frame,
                                        frame: prev_frame_clone,
                                    });
                                    prev_frame_clone = ptr::null_mut(); // ownership transferred to cache
                                    last_decoded_frame = requested_frame;
                                    break;
                                }
                                av_frame_free(&mut prev_frame_clone);
                                if overshoot_seeks >= 3 {
                                    break;
                                }
                                overshoot_seeks += 1;
                                last_decoded_frame = requested_frame;
                                let origin = if start_time == AV_NOPTS_VALUE { 0 } else { start_time };
                                // Grow the preroll on each overshoot
                                // (10s -> 20s -> 40s). Byte 0 is only
                                // for targets near the origin; a late
                                // seek must never jump to the file start.
                                let preroll_secs = 5.0 * (1 << overshoot_seeks) as f64;
                                let result = if is_ts {
                                    match ts_seek_plan(target_pts, origin, preroll_secs, time_base.num, time_base.den) {
                                        TsSeekPlan::ByteZero => av_seek_frame(ffmpeg.format_ctx, -1, 0, AVSEEK_FLAG_BYTE as i32),
                                        TsSeekPlan::Timestamp(seek_pts) => av_seek_frame(ffmpeg.format_ctx, video_stream_idx, seek_pts, AVSEEK_FLAG_BACKWARD as i32),
                                    }
                                } else {
                                    av_seek_frame(ffmpeg.format_ctx, video_stream_idx, target_pts, AVSEEK_FLAG_BACKWARD as i32)
                                };
                                if result < 0 {
                                    break;
                                }
                                avcodec_flush_buffers(ffmpeg.codec_ctx);
                                last_frame_number = i32::MIN;
                                av_frame_free(&mut last_frame_clone);
                                flushed = false;
                                continue;
                            }
                        // EAGAIN is platform-dependent (Linux/Windows 11, macOS 35):
                        // always derive it from libc instead of hardcoding a value.
                        } else if receive_res == -libc::EAGAIN {
                            if pending_packet {
                                let send_res = avcodec_send_packet(ffmpeg.codec_ctx, ffmpeg.packet);
                                if send_res == 0 {
                                    pending_packet = false;
                                    av_packet_unref(ffmpeg.packet);
                                    continue;
                                } else if send_res == -libc::EAGAIN {
                                    // Decoder full: drain one frame to make
                                    // room, then retry the same packet.
                                    if avcodec_receive_frame(ffmpeg.codec_ctx, ffmpeg.frame) == 0 {
                                        continue;
                                    }
                                    break;
                                } else {
                                    pending_packet = false;
                                    av_packet_unref(ffmpeg.packet);
                                    break;
                                }
                            }
                            if av_read_frame(ffmpeg.format_ctx, ffmpeg.packet) >= 0 {
                                if (*ffmpeg.packet).stream_index == video_stream_idx {
                                    let send_res = avcodec_send_packet(ffmpeg.codec_ctx, ffmpeg.packet);
                                    if send_res == 0 {
                                        av_packet_unref(ffmpeg.packet);
                                    } else if send_res == -libc::EAGAIN {
                                        pending_packet = true;
                                    } else {
                                        av_packet_unref(ffmpeg.packet);
                                        break;
                                    }
                                } else {
                                    av_packet_unref(ffmpeg.packet);
                                }
                            } else if !flushed {
                                flushed = true;
                                let send_res = avcodec_send_packet(ffmpeg.codec_ctx, ptr::null_mut());
                                if send_res < 0 && send_res != AVERROR_EOF {
                                    break;
                                }
                            } else {
                                reached_eof = true;
                                break;
                            }
                        } else {
                            if receive_res == AVERROR_EOF {
                                reached_eof = true;
                            }
                            break;
                        }

                        decode_attempts += 1;
                        if decode_attempts > MAX_DECODE_ATTEMPTS {
                            break;
                        }
                    }

                    if pending_packet {
                        av_packet_unref(ffmpeg.packet);
                    }

                    // At end of stream a request near the last frame is
                    // clamped to it instead of failing forever (durations
                    // often round past the real last frame). Keep a small
                    // tolerance so a wild seek is still reported as an error.
                    let near_end = last_frame_number != i32::MIN
                        && (requested_frame as i64 - last_frame_number as i64).abs() <= 10;
                    if reached_eof && near_end && !last_frame_clone.is_null() {
                        // The kept last frame may still be a HW frame on the
                        // GPU (transfer skipped for far-behind frames);
                        // materialize a CPU copy before caching it.
                        let mut clamp_sw: *mut AVFrame = ptr::null_mut();
                        let clamp_src = if is_hw_frame_format((*last_frame_clone).format) {
                            clamp_sw = av_frame_alloc();
                            if !clamp_sw.is_null() && av_hwframe_transfer_data(clamp_sw, last_frame_clone, 0) == 0 {
                                clamp_sw
                            } else {
                                av_frame_free(&mut clamp_sw);
                                ptr::null_mut()
                            }
                        } else {
                            last_frame_clone
                        };
                        let clamped = if clamp_src.is_null() {
                            ptr::null_mut()
                        } else {
                            av_frame_clone(clamp_src)
                        };
                        av_frame_free(&mut clamp_sw);
                        if !clamped.is_null() {
                            let mut cache_guard = cache.0.lock().unwrap_or_else(|e| e.into_inner());
                            let limit = crate::utils::importer::get_dynamic_cache_size();
                            if cache_guard.frame_cache.len() >= limit
                                && let Some(mut oldest) = cache_guard.frame_cache.pop_front()
                            {
                                av_frame_free(&mut oldest.frame);
                            }
                            cache_guard.frame_cache.push_back(CachedFrame {
                                frame_number: requested_frame,
                                frame: clamped,
                            });
                        }
                    }
                }

                // Notify waiters
                {
                    let mut cache_guard = cache.0.lock().unwrap_or_else(|e| e.into_inner());
                    cache_guard.decoding_in_progress.remove(&requested_frame);
                    cache.1.notify_all();
                }
                if terminate_after {
                    break;
                }
            }
            WorkerCommand::Terminate => break,
        }
    }
    unsafe {
        av_frame_free(&mut last_frame_clone);
    }
}

pub unsafe fn handle_import_image(param1: *mut c_void, param2: *mut c_void) -> prMALError {
    let request = param2.cast::<imImportImageRec>();
    if request.is_null() {
        return malUnknownError as prMALError;
    }
    let Some(shared) = get_instance((*request).privatedata).or_else(|| get_instance(param1)) else {
        return malUnknownError as prMALError;
    };
    import_image_shared(&shared, param2)
}

/// Shared implementation used by the synchronous selector and the async
/// importer.
pub unsafe fn import_image_shared(shared: &ImporterShared, param2: *mut c_void) -> prMALError {
    let import_image = param2 as *mut imImportImageRec;
    if import_image.is_null() || shared.video_stream_idx < 0 {
        return malUnknownError as prMALError;
    }
    let import_image = &mut *import_image;

    let requested_frame = import_image.pos;
    let dst_w = import_image.dstWidth;
    let dst_h = import_image.dstHeight;
    let pix_fmt = import_image.pixformat;

    crate::log_verbose!("handle_import_image: frame={}, dstSize={}x{}, format={}", requested_frame, dst_w, dst_h, pix_fmt);

    if import_image.pix.is_null() || dst_w <= 0 || dst_h <= 0 {
        return malUnknownError as prMALError;
    }

    // Lock cache to look up or request decoding
    let mut target_frame: *mut AVFrame = ptr::null_mut();
    {
        let (lock, cvar) = &*shared.cache;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        
        for entry in &state.frame_cache {
            if entry.frame_number == requested_frame {
                target_frame = av_frame_clone(entry.frame);
                if target_frame.is_null() {
                    crate::log_debug!("handle_import_image: av_frame_clone failed for cached frame={}", requested_frame);
                }
                break;
            }
        }

        if target_frame.is_null() {
            if !state.decoding_in_progress.contains(&requested_frame) {
                state.decoding_in_progress.insert(requested_frame);
                if shared.worker_tx.send(WorkerCommand::DecodeVideoFrame(requested_frame)).is_err() {
                    state.decoding_in_progress.remove(&requested_frame);
                    return malUnknownError as prMALError;
                }
            }

            let mut timeouts = 0u32;
            while state.decoding_in_progress.contains(&requested_frame) && !state.frame_cache.iter().any(|f| f.frame_number == requested_frame) {
                let (new_state, timeout_result) = cvar.wait_timeout(state, Duration::from_secs(CONDVAR_TIMEOUT_SECS)).unwrap_or_else(|e| e.into_inner());
                state = new_state;
                if timeout_result.timed_out() {
                    timeouts += 1;
                    let worker_dead = shared
                        .worker_thread
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .as_ref()
                        .map(|h| h.is_finished())
                        .unwrap_or(true);
                    // Slow decodes (long GOP / 8K) legitimately exceed one
                    // timeout; only unwedge when the worker is gone or the
                    // generous total deadline has passed.
                    if !worker_dead && timeouts < 6 {
                        continue;
                    }
                    crate::log_debug!("handle_import_image: timeout waiting for frame={}", requested_frame);
                    state.decoding_in_progress.remove(&requested_frame);
                    cvar.notify_all();
                    return malUnknownError as prMALError;
                }
            }

            for entry in &state.frame_cache {
                if entry.frame_number == requested_frame {
                    target_frame = av_frame_clone(entry.frame);
                    if target_frame.is_null() {
                        crate::log_debug!("handle_import_image: av_frame_clone failed for decoded frame={}", requested_frame);
                    }
                    break;
                }
            }
        }
    }

    if target_frame.is_null() {
        crate::log_debug!("handle_import_image: failed to decode frame={}", requested_frame);
        return malUnknownError as prMALError;
    }

    // Frame is decoded, now scale/convert it using a cached SwsContext
    let target_pix_fmt = import_image.pixformat;
    let mut return_error = malUnknownError as prMALError;

    // Use higher quality scaler for HDR formats (32f/16u = HDR paths)
    let is_hdr_path = target_pix_fmt == PrPixelFormat_PrPixelFormat_BGRA_4444_32f
        || target_pix_fmt == PrPixelFormat_PrPixelFormat_BGRA_4444_16u;
    let sws_flag = if is_hdr_path {
        SWS_BICUBIC as i32  // Higher quality for HDR
    } else {
        // Accurate rounding + full horizontal chroma interpolation avoids
        // smearing 4:2:0 chroma compared to SWS_FAST_BILINEAR.
        (SWS_BILINEAR | SWS_ACCURATE_RND | SWS_FULL_CHR_H_INT) as i32
    };

    let run_sws = |dst_fmt: AVPixelFormat, dest_data: &mut [*mut u8; 4], dest_linesize: &mut [i32; 4]| -> bool {
        let params = SwsParams {
            src_w: (*target_frame).width,
            src_h: (*target_frame).height,
            src_fmt: (*target_frame).format,
            dst_w: import_image.dstWidth,
            dst_h: import_image.dstHeight,
            dst_fmt,
            colorspace: (*target_frame).colorspace as i32,
            color_range: (*target_frame).color_range as i32,
        };
        const MAX_SWS_CACHE: usize = 4;
        let mut sws_guard = shared.sws_cache.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = if let Some(hit_idx) = sws_guard.iter().position(|c| c.params == params && !c.ctx.is_null()) {
            if hit_idx != 0 {
                let entry = sws_guard.remove(hit_idx);
                sws_guard.insert(0, entry);
            }
            sws_guard[0].ctx
        } else {
            let ctx = sws_getContext(
                params.src_w,
                params.src_h,
                params.src_fmt,
                params.dst_w,
                params.dst_h,
                params.dst_fmt,
                sws_flag,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            if ctx.is_null() {
                return false;
            }
            // Match the conversion matrix/range to the frame tags instead
            // of swscale's BT.601 limited-range default.
            let matrix = importer_sws_matrix(params.colorspace, params.src_w);
            let coeffs = sws_getCoefficients(matrix);
            if !coeffs.is_null() {
                // Per-clip prefs override: 0=limited, 1=full, 2=auto (frame tags).
                let src_range = match shared.prefs.color_range_override {
                    0 => 0,
                    1 => 1,
                    _ => if params.color_range == AVCOL_RANGE_JPEG as i32 { 1 } else { 0 },
                };
                sws_setColorspaceDetails(ctx, coeffs, src_range, coeffs, 1, 0, 1 << 16, 1 << 16);
            }
            sws_guard.insert(0, CachedSws { ctx, params });
            if sws_guard.len() > MAX_SWS_CACHE
                && let Some(mut evicted) = sws_guard.pop()
                && !evicted.ctx.is_null()
            {
                sws_freeContext(evicted.ctx);
                evicted.ctx = ptr::null_mut();
            }
            ctx
        };
        let scale_res = sws_scale(
            ctx,
            (*target_frame).data.as_ptr() as *const *const u8,
            (*target_frame).linesize.as_ptr(),
            0,
            (*target_frame).height,
            dest_data.as_mut_ptr(),
            dest_linesize.as_mut_ptr(),
        );
        scale_res >= 0
    };

    if target_pix_fmt == PrPixelFormat_PrPixelFormat_BGRA_4444_32f
        || target_pix_fmt == PrPixelFormat_PrPixelFormat_BGRA_4444_16u
    {
        let width = import_image.dstWidth;
        let height = import_image.dstHeight;
        let num_pixels = checked_pixel_count(width, height).unwrap_or(usize::MAX);
        let row_values = (width as usize).saturating_mul(4);
        let mut temp_buf = shared.temp_bgra64_buffer.lock().unwrap_or_else(|e| e.into_inner());
        // Pre-allocate with capacity for max expected resolution (8K = 7680x4320 = 33M pixels)
        // Cap at 8K to avoid excessive memory: 7680*4320*4 = 132M elements * 2 bytes = 264MB
        const MAX_PIXELS: usize = 7680 * 4320;
        if num_pixels > MAX_PIXELS {
            crate::log_debug!("handle_import_image: {}x{} exceeds the 8K HDR buffer cap", width, height);
            av_frame_free(&mut target_frame);
            return malUnknownError as prMALError;
        }
        let capacity = temp_buf.capacity();
        let needed = (num_pixels * 4).min(MAX_PIXELS * 4);
        if capacity < needed {
            temp_buf.reserve(needed.saturating_sub(capacity));
        }
        if temp_buf.len() < num_pixels * 4 {
            temp_buf.resize(num_pixels * 4, 0);
        }

        let dest_start = temp_buf.as_mut_ptr().add((height - 1) as usize * row_values);
        let mut dest_data: [*mut u8; 4] = [dest_start as *mut u8, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()];
        let mut dest_linesize: [i32; 4] = [-width.saturating_mul(8), 0, 0, 0];

        let sws_success = run_sws(AV_PIX_FMT_BGRA64LE, &mut dest_data, &mut dest_linesize);

        // Keep the buffer locked during conversion: dropping the guard here
        // would let another aiGetFrame call resize and overwrite it.
        let rowbytes = import_image.rowbytes.max(0) as usize;
        let elem_size = if target_pix_fmt == PrPixelFormat_PrPixelFormat_BGRA_4444_32f {
            std::mem::size_of::<f32>()
        } else {
            std::mem::size_of::<u16>()
        };
        let rowbytes_ok = rowbytes >= (width as usize) * 4 * elem_size
            && rowbytes.is_multiple_of(elem_size);
        if sws_success && rowbytes_ok {
            for row in 0..height as usize {
                let src = &temp_buf[row * row_values..(row + 1) * row_values];
                let dst_row = (import_image.pix as *mut u8).add(row * rowbytes);
                if target_pix_fmt == PrPixelFormat_PrPixelFormat_BGRA_4444_32f {
                    let elems = (rowbytes / std::mem::size_of::<f32>()).min(row_values);
                    let dest_slice = core::slice::from_raw_parts_mut(dst_row as *mut f32, elems);
                    crate::plugin::shared::bgra64_to_f32(&src[..elems], dest_slice);
                } else {
                    let elems = (rowbytes / std::mem::size_of::<u16>()).min(row_values);
                    let dest_slice = core::slice::from_raw_parts_mut(dst_row as *mut u16, elems);
                    crate::plugin::shared::bgra64_to_u16(&src[..elems], dest_slice);
                }
            }
            return_error = malNoError as prMALError;
        }
    } else if import_image.rowbytes < dst_w.saturating_mul(4) {
        // Copy packed fields to locals first (no references into the
        // packed struct).
        let rowbytes_val = import_image.rowbytes;
        crate::log_debug!(
            "handle_import_image: rowbytes {} too small for width {}",
            rowbytes_val,
            dst_w
        );
        av_frame_free(&mut target_frame);
        return malUnknownError as prMALError;
    } else {
        let dest_start = (import_image.pix as *mut u8).add(((import_image.dstHeight - 1) as usize).saturating_mul(import_image.rowbytes.max(0) as usize));
        let mut dest_data: [*mut u8; 4] = [dest_start, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()];
        let mut dest_linesize: [i32; 4] = [-import_image.rowbytes, 0, 0, 0];

        if run_sws(AV_PIX_FMT_BGRA, &mut dest_data, &mut dest_linesize) {
            return_error = malNoError as prMALError;
        }
    }

    av_frame_free(&mut target_frame);
    
    crate::log_verbose!("handle_import_image returned: {} for frame={}", return_error, requested_frame);

    return_error
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sws_matrix_selection() {
        assert_eq!(
            importer_sws_matrix(AVCOL_SPC_BT2020_NCL as i32, 3840),
            SWS_CS_BT2020 as i32
        );
        assert_eq!(
            importer_sws_matrix(AVCOL_SPC_BT709 as i32, 1920),
            SWS_CS_ITU709 as i32
        );
        assert_eq!(
            importer_sws_matrix(AVCOL_SPC_SMPTE170M as i32, 720),
            SWS_CS_ITU601 as i32
        );
        // Unspecified: HD defaults to BT.709, SD to BT.601.
        assert_eq!(
            importer_sws_matrix(AVCOL_SPC_UNSPECIFIED as i32, 1920),
            SWS_CS_ITU709 as i32
        );
        assert_eq!(
            importer_sws_matrix(AVCOL_SPC_UNSPECIFIED as i32, 720),
            SWS_CS_ITU601 as i32
        );
    }

    #[test]
    fn checked_pixel_count_avoids_i32_overflow() {
        assert_eq!(checked_pixel_count(1920, 1080), Some(1920 * 1080));
        assert_eq!(checked_pixel_count(0, 1080), None);
        assert_eq!(checked_pixel_count(1920, -1), None);
        // Product exceeds i32::MAX but fits usize on 64-bit.
        assert_eq!(
            checked_pixel_count(100_000, 100_000),
            Some(10_000_000_000usize)
        );
    }

    #[test]
    fn vfr_gap_clamp_predicate() {
        assert!(vfr_gap_should_clamp(10, 15, 20));
        assert!(!vfr_gap_should_clamp(15, 15, 20));
        assert!(!vfr_gap_should_clamp(i32::MIN, 15, 20));
        assert!(!vfr_gap_should_clamp(20, 15, 20));
        assert!(!vfr_gap_should_clamp(10, 15, 15));
    }

    // 90 kHz MPEG-TS time base: 1/90000.
    const NUM: i32 = 1;
    const DEN: i32 = 90_000;
    const ORIGIN: i64 = 1_000_000;

    #[test]
    fn early_target_seeks_to_byte_zero() {
        // Target 2s after origin with a 5s preroll lands before origin.
        let target = ORIGIN + 2 * DEN as i64;
        assert_eq!(ts_seek_plan(target, ORIGIN, 5.0, NUM, DEN), TsSeekPlan::ByteZero);
        // Exactly at origin after preroll is still byte 0.
        let target = ORIGIN + 5 * DEN as i64;
        assert_eq!(ts_seek_plan(target, ORIGIN, 5.0, NUM, DEN), TsSeekPlan::ByteZero);
    }

    #[test]
    fn mid_target_prerolls_five_seconds() {
        let target = ORIGIN + 60 * DEN as i64;
        assert_eq!(
            ts_seek_plan(target, ORIGIN, 5.0, NUM, DEN),
            TsSeekPlan::Timestamp(ORIGIN + 55 * DEN as i64)
        );
    }

    #[test]
    fn late_overshoot_grows_preroll_instead_of_byte_zero() {
        // One hour in: even the largest overshoot preroll (40s) must
        // stay a timestamp seek, never byte 0.
        let target = ORIGIN + 3600 * DEN as i64;
        for secs in [10.0, 20.0, 40.0] {
            assert_eq!(
                ts_seek_plan(target, ORIGIN, secs, NUM, DEN),
                TsSeekPlan::Timestamp(target - (secs as i64) * DEN as i64)
            );
        }
    }
}
