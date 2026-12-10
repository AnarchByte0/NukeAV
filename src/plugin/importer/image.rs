use std::ffi::c_void;
use std::ptr;
use crate::*;
use crate::ffmpeg_ffi::*;
use crate::importer::types::{get_instance, ImporterShared, CachedFrame, WorkerCommand, CacheState, FFmpegContext, SwsParams, CachedSws};
use std::sync::{Arc, Mutex, Condvar};
use std::time::Duration;

// Constants for decoding logic
const SEEK_THRESHOLD_FRAMES: i32 = 10;          // Frames ahead before seeking
const MAX_DECODE_ATTEMPTS: i32 = 1000;          // Max decode loop iterations
const CONDVAR_TIMEOUT_SECS: u64 = 5;            // Condvar wait timeout

// AV_NOPTS_VALUE = INT64_MIN (i64::MIN) per FFmpeg definition
// Not exposed by bindgen, so we define it locally with the correct value
const AV_NOPTS_VALUE: i64 = i64::MIN;
// FFERRTAG('E','O','F',' ') = -541478725; function-like macro, not in bindgen output.
const AVERROR_EOF: i32 = -541_478_725;

fn pts_to_frame(pts: i64, start_time: i64, time_base: AVRational, avg_frame_rate: AVRational) -> i32 {
    let pts_offset = if start_time != AV_NOPTS_VALUE {
        pts - start_time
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

/// Background thread worker loop for decoding video frames
pub fn worker_thread_loop(
    ffmpeg: Arc<Mutex<FFmpegContext>>,
    video_stream_idx: i32,
    cache: Arc<(Mutex<CacheState>, Condvar)>,
    rx: std::sync::mpsc::Receiver<WorkerCommand>,
) {
    let mut last_decoded_frame = -999999;
    // Kept across commands: at EOF a later request may decode nothing, and
    // must still be clamped to the last frame seen earlier.
    let mut last_frame_number = i32::MIN;
    let mut last_frame_clone: *mut AVFrame = ptr::null_mut();

    while let Ok(cmd) = rx.recv() {
        match cmd {
            WorkerCommand::DecodeVideoFrame(requested_frame) => {
                // Check if already in cache
                {
                    let guard = cache.0.lock().unwrap();
                    if guard.frame_cache.iter().any(|f| f.frame_number == requested_frame) {
                        cache.1.notify_all();
                        continue;
                    }
                }

                // Lock context to perform seek and decode
                let mut ffmpeg_guard = ffmpeg.lock().unwrap();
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

                    let fps = if avg_frame_rate.num > 0 && avg_frame_rate.den > 0 {
                        avg_frame_rate.num as f64 / avg_frame_rate.den as f64
                    } else {
                        24.0
                    };
                    let time_sec = requested_frame as f64 / fps;
                    let mut base_pts = (time_sec / (time_base.num as f64 / time_base.den as f64)) as i64;
                    if start_time != AV_NOPTS_VALUE {
                        base_pts += start_time;
                    }
                    let target_pts = base_pts;

                    // Only seek if going backwards or jumping forward by more than SEEK_THRESHOLD_FRAMES
                    let needs_seek = requested_frame < last_decoded_frame || requested_frame > last_decoded_frame + SEEK_THRESHOLD_FRAMES;
                    if needs_seek {
                        // Decode from the preceding keyframe: seeking with
                        // AVSEEK_FLAG_ANY can land on a non-keyframe and
                        // produce corrupt frames with missing references.
                        let seek_res = av_seek_frame(
                            ffmpeg.format_ctx,
                            video_stream_idx,
                            target_pts,
                            AVSEEK_FLAG_BACKWARD as i32,
                        );
                        if seek_res < 0 {
                            crate::log_debug!("worker: seek to frame {} failed: {}", requested_frame, seek_res);
                            break;
                        }
                        avcodec_flush_buffers(ffmpeg.codec_ctx);
                    }

                    let mut decode_attempts = 0;
                    let mut overshoot_seeks = 0;
                    let mut flushed = false;
                    let mut reached_eof = false;
                    loop {
                        let receive_res = avcodec_receive_frame(ffmpeg.codec_ctx, ffmpeg.frame);
                        if receive_res == 0 {
                            let fmt = (*ffmpeg.frame).format;
                            let is_hw = fmt == AV_PIX_FMT_D3D11
                                || fmt == AV_PIX_FMT_D3D11VA_VLD
                                || fmt == AV_PIX_FMT_DXVA2_VLD
                                || fmt == AV_PIX_FMT_CUDA;
                            
                            let mut sw_frame: *mut AVFrame = ptr::null_mut();
                            let target_frame = if is_hw {
                                sw_frame = av_frame_alloc();
                                if av_hwframe_transfer_data(sw_frame, ffmpeg.frame, 0) == 0 {
                                    (*sw_frame).pts = (*ffmpeg.frame).pts;
                                    (*sw_frame).best_effort_timestamp = (*ffmpeg.frame).best_effort_timestamp;
                                    sw_frame
                                } else {
                                    av_frame_free(&mut sw_frame);
                                    sw_frame = ptr::null_mut();
                                    ffmpeg.frame
                                }
                            } else {
                                ffmpeg.frame
                            };

                            let pts = if (*target_frame).best_effort_timestamp != AV_NOPTS_VALUE {
                                (*target_frame).best_effort_timestamp
                            } else {
                                (*target_frame).pts
                            };
                            
                            let decoded_frame = pts_to_frame(pts, start_time, time_base, avg_frame_rate);

                            // Remember the last frame actually seen so an
                            // end-of-stream request can be clamped instead of
                            // failing forever.
                            last_frame_number = decoded_frame;
                            av_frame_free(&mut last_frame_clone);
                            last_frame_clone = av_frame_clone(target_frame);

                            if decoded_frame == requested_frame {
                                let cloned = av_frame_clone(target_frame);
                                if cloned.is_null() {
                                    crate::log_debug!("handle_import_image: av_frame_clone failed for frame={}", requested_frame);
                                    if !sw_frame.is_null() {
                                        av_frame_free(&mut sw_frame);
                                    }
                                    break;
                                }
                                let mut cache_guard = cache.0.lock().unwrap();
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
                                break;
                            }
                            if decoded_frame < requested_frame {
                                if !sw_frame.is_null() {
                                    av_frame_free(&mut sw_frame);
                                }
                                continue;
                            }
                            if decoded_frame > requested_frame {
                                // Overshot (VFR, dropped frame or rounding):
                                // cache the frame under its real number and
                                // retry once from the preceding keyframe.
                                // Never serve it as `requested_frame`.
                                let cloned = av_frame_clone(target_frame);
                                if cloned.is_null() {
                                    crate::log_debug!("handle_import_image: av_frame_clone failed for decoded_frame={}", decoded_frame);
                                } else {
                                    let mut cache_guard = cache.0.lock().unwrap();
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
                                if overshoot_seeks >= 1 {
                                    break;
                                }
                                overshoot_seeks += 1;
                                last_decoded_frame = requested_frame;
                                if av_seek_frame(
                                    ffmpeg.format_ctx,
                                    video_stream_idx,
                                    target_pts,
                                    AVSEEK_FLAG_BACKWARD as i32,
                                ) < 0 {
                                    break;
                                }
                                avcodec_flush_buffers(ffmpeg.codec_ctx);
                                flushed = false;
                                continue;
                            }
                        // EAGAIN is platform-dependent (Linux/Windows 11, macOS 35):
                        // always derive it from libc instead of hardcoding a value.
                        } else if receive_res == -libc::EAGAIN {
                            if av_read_frame(ffmpeg.format_ctx, ffmpeg.packet) >= 0 {
                                if (*ffmpeg.packet).stream_index == video_stream_idx {
                                    let send_res = avcodec_send_packet(ffmpeg.codec_ctx, ffmpeg.packet);
                                    av_packet_unref(ffmpeg.packet);
                                    if send_res < 0 {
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

                    // At end of stream a request near the last frame is
                    // clamped to it instead of failing forever (durations
                    // often round past the real last frame). Keep a small
                    // tolerance so a wild seek is still reported as an error.
                    let near_end = last_frame_number != i32::MIN
                        && (requested_frame as i64 - last_frame_number as i64).abs() <= 10;
                    if reached_eof && near_end && !last_frame_clone.is_null() {
                        let clamped = av_frame_clone(last_frame_clone);
                        if !clamped.is_null() {
                            let mut cache_guard = cache.0.lock().unwrap();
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
                    let mut cache_guard = cache.0.lock().unwrap();
                    cache_guard.decoding_in_progress.remove(&requested_frame);
                    cache.1.notify_all();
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

    crate::log_debug!("handle_import_image: frame={}, dstSize={}x{}, format={}", requested_frame, dst_w, dst_h, pix_fmt);

    if import_image.pix.is_null() || dst_w <= 0 || dst_h <= 0 {
        return malUnknownError as prMALError;
    }

    // Lock cache to look up or request decoding
    let mut target_frame: *mut AVFrame = ptr::null_mut();
    {
        let (lock, cvar) = &*shared.cache;
        let mut state = lock.lock().unwrap();
        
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
                let _ = shared.worker_tx.send(WorkerCommand::DecodeVideoFrame(requested_frame));
            }

            while state.decoding_in_progress.contains(&requested_frame) && !state.frame_cache.iter().any(|f| f.frame_number == requested_frame) {
                let (new_state, timeout_result) = cvar.wait_timeout(state, Duration::from_secs(CONDVAR_TIMEOUT_SECS)).unwrap();
                if timeout_result.timed_out() {
                    crate::log_debug!("handle_import_image: timeout waiting for frame={}", requested_frame);
                    return malUnknownError as prMALError;
                }
                state = new_state;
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
        SWS_FAST_BILINEAR as i32  // Fast for SDR
    };

    let run_sws = |dst_fmt: AVPixelFormat, dest_data: &mut [*mut u8; 4], dest_linesize: &mut [i32; 4]| -> bool {
        let params = SwsParams {
            src_w: (*target_frame).width,
            src_h: (*target_frame).height,
            src_fmt: (*target_frame).format,
            dst_w: import_image.dstWidth,
            dst_h: import_image.dstHeight,
            dst_fmt,
        };
        let mut sws_guard = shared.sws_cache.lock().unwrap_or_else(|e| e.into_inner());
        let needs_recreate = match sws_guard.as_ref() {
            Some(cached) => cached.params != params || cached.ctx.is_null(),
            None => true,
        };
        if needs_recreate {
            if let Some(old) = sws_guard.take()
                && !old.ctx.is_null() {
                    sws_freeContext(old.ctx);
                }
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
            *sws_guard = Some(CachedSws { ctx, params });
        }
        let ctx = sws_guard.as_ref().unwrap().ctx;
        sws_scale(
            ctx,
            (*target_frame).data.as_ptr() as *const *const u8,
            (*target_frame).linesize.as_ptr(),
            0,
            (*target_frame).height,
            dest_data.as_mut_ptr(),
            dest_linesize.as_mut_ptr(),
        );
        true
    };

    if target_pix_fmt == PrPixelFormat_PrPixelFormat_BGRA_4444_32f
        || target_pix_fmt == PrPixelFormat_PrPixelFormat_BGRA_4444_16u
    {
        let width = import_image.dstWidth;
        let height = import_image.dstHeight;
        let num_pixels = (width * height) as usize;
        let row_values = (width * 4) as usize;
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
        let mut dest_linesize: [i32; 4] = [-(width * 8), 0, 0, 0];

        let sws_success = run_sws(AV_PIX_FMT_BGRA64LE, &mut dest_data, &mut dest_linesize);

        // Keep the buffer locked during conversion: dropping the guard here
        // would let another aiGetFrame call resize and overwrite it.
        let rowbytes = import_image.rowbytes.max(0) as usize;
        if sws_success && rowbytes > 0 {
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
    } else {
        let dest_start = (import_image.pix as *mut u8).add(((import_image.dstHeight - 1) * import_image.rowbytes) as usize);
        let mut dest_data: [*mut u8; 4] = [dest_start, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()];
        let mut dest_linesize: [i32; 4] = [-import_image.rowbytes, 0, 0, 0];

        if run_sws(AV_PIX_FMT_BGRA, &mut dest_data, &mut dest_linesize) {
            return_error = malNoError as prMALError;
        }
    }

    av_frame_free(&mut target_frame);
    
    crate::log_debug!("handle_import_image returned: {} for frame={}", return_error, requested_frame);
    
    return_error
}
