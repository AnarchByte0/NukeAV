use std::ffi::c_void;
use std::ptr;
use crate::*;
use crate::ffmpeg_ffi::*;
use crate::importer::types::{AudioBufferState, get_instance};

// AV_NOPTS_VALUE = INT64_MIN (i64::MIN) per FFmpeg definition
const AV_NOPTS_VALUE: i64 = i64::MIN;

pub unsafe fn handle_import_audio(param1: *mut c_void, param2: *mut c_void) -> prMALError {
    let import_audio = param2 as *mut imImportAudioRec7;
    if import_audio.is_null() {
        return malUnknownError as prMALError;
    }
    let import_audio = &mut *import_audio;
    let Some(shared) = get_instance(import_audio.privateData).or_else(|| get_instance(param1)) else {
        return malUnknownError as prMALError;
    };

    let ffmpeg = shared.ffmpeg.lock().unwrap_or_else(|e| e.into_inner());
    if ffmpeg.audio_codec_ctx.is_null() {
        return malUnknownError as prMALError;
    }

    let requested_position = import_audio.position;
    let size = import_audio.size;
    let buffer = import_audio.buffer;
    // `size` is unsigned in the SDK struct: a negative host value would
    // wrap to a huge length and the zero-fill below would overrun the
    // host buffer. Reject zero and implausibly large requests.
    const MAX_AUDIO_REQUEST_SAMPLES: u32 = 16_777_216;
    if size == 0 || size > MAX_AUDIO_REQUEST_SAMPLES || buffer.is_null() {
        return malUnknownError as prMALError;
    }

    let mut audio = shared.audio.lock().unwrap_or_else(|e| e.into_inner());

    // A negative position means the request is sequential: continue from the
    // last served sample instead of seeking to a negative timestamp.
    let position = if requested_position < 0 {
        audio.start_sample
    } else {
        requested_position
    };

    let in_channels = (*ffmpeg.audio_codec_ctx).ch_layout.nb_channels as usize;
    let num_channels = if shared.prefs.audio_passthrough {
        in_channels
    } else {
        crate::utils::importer::output_channels(in_channels as i32)
    };
    if num_channels == 0 || audio.buffer.is_empty() || buffer.is_null() {
        return malUnknownError as prMALError;
    }
    // The host sized `buffer` from the channel count we reported in
    // imGetInfo8; never write past it if the decoder disagrees.
    let host_channels = (shared.audio_channels.max(0) as usize)
        .min(num_channels)
        .min(audio.buffer.len());
    let num_channels = num_channels.min(audio.buffer.len());

    // Check if we need to seek (use the shortest channel as the bound so
    // divergent channel lengths can never cause an out-of-range advance).
    let min_buffer_len = audio.available_len(num_channels) as i64;
    let in_buffer_range = position >= audio.start_sample
        && position < audio.start_sample.saturating_add(min_buffer_len);

    if !in_buffer_range {
        let audio_stream = *(*ffmpeg.audio_format_ctx).streams.add(shared.audio_stream_idx as usize);
        let time_base = (*audio_stream).time_base;
        let sample_rate = (*ffmpeg.audio_codec_ctx).sample_rate as i64;

        let target_pts = if time_base.num > 0 && time_base.den > 0 && sample_rate > 0 {
            (position as i128 * time_base.den as i128
                / (sample_rate as i128 * time_base.num as i128)) as i64
        } else {
            0
        };

        crate::log_verbose!("[audio] seek: pos={} target_pts={} old_start={} old_len={}", position, target_pts, audio.start_sample, min_buffer_len);

        let seek_res = av_seek_frame(
            ffmpeg.audio_format_ctx,
            shared.audio_stream_idx,
            target_pts,
            (AVSEEK_FLAG_BACKWARD | AVSEEK_FLAG_ANY) as i32,
        );
        if seek_res < 0 {
            crate::log_debug!("[audio] seek to pts {} failed: {}", target_pts, seek_res);
        }
        avcodec_flush_buffers(ffmpeg.audio_codec_ctx);

        audio.clear_buffers(num_channels);
        audio.start_sample = position;
        audio.needs_first_pts = true;
    } else {
        let discard = (position - audio.start_sample) as usize;
        if discard > 0 {
            audio.advance(discard, num_channels);
            audio.start_sample = position;
        }
    }

    let sample_rate = (*ffmpeg.audio_codec_ctx).sample_rate as i64;
    let audio_stream = *(*ffmpeg.audio_format_ctx).streams.add(shared.audio_stream_idx as usize);
    let time_base = (*audio_stream).time_base;

    // Fill until the buffer covers position..position+size — not just size
    // samples: when the first decoded PTS rewinds audio_buffer_start_sample
    // below position (AVSEEK_FLAG_BACKWARD lands early), the buffer needs
    // extra content before anything maps onto the requested range.
    while audio.start_sample.saturating_add(audio.available_len(num_channels) as i64) < position.saturating_add(size as i64) {
        if av_read_frame(ffmpeg.audio_format_ctx, ffmpeg.audio_packet) < 0 {
            break;
        }

        if (*ffmpeg.audio_packet).stream_index == shared.audio_stream_idx {
            let mut send_res = avcodec_send_packet(ffmpeg.audio_codec_ctx, ffmpeg.audio_packet);
            loop {
                while avcodec_receive_frame(ffmpeg.audio_codec_ctx, ffmpeg.audio_frame) == 0 {
                    let frame = ffmpeg.audio_frame;

                    if audio.needs_first_pts {
                        let pts = if (*frame).pts != AV_NOPTS_VALUE {
                            (*frame).pts
                        } else {
                            (*frame).best_effort_timestamp
                        };
                        if pts != AV_NOPTS_VALUE && time_base.den > 0 && time_base.num > 0 && sample_rate > 0 {
                            let actual_start_sample = (pts as i128 * sample_rate as i128
                                * time_base.num as i128 / time_base.den as i128) as i64;
                            audio.start_sample = actual_start_sample;
                            audio.needs_first_pts = false;
                        }
                        crate::log_verbose!("[audio] first pts: actual_start={} requested={}", audio.start_sample, position);
                    }

                    if audio.start_sample > position {
                        let gap = (audio.start_sample - position) as usize;
                        audio.prepend_zeros(gap, num_channels);
                        audio.start_sample = position;
                        crate::log_verbose!("[audio] gap padded: {} samples", gap);
                    }

                    let nb_samples = (*frame).nb_samples;

                    // Planar source planes: extended_data for >8 channels,
                    // data[ch] fallback only within the 8-entry array.
                    let frame_plane = |ch: usize| -> *const u8 {
                        if !(*frame).extended_data.is_null() {
                            *(*frame).extended_data.add(ch) as *const u8
                        } else if ch < 8 {
                            (*frame).data[ch] as *const u8
                        } else {
                            ptr::null()
                        }
                    };

                    if !ffmpeg.swr_ctx.is_null() {
                        let out_samples = swr_get_out_samples(ffmpeg.swr_ctx, nb_samples);
                        if out_samples > 0 {
                            let out_len = out_samples as usize;
                            let AudioBufferState {
                                ref mut buffer,
                                ref mut resample_scratch,
                                ..
                            } = *audio;
                            if resample_scratch.len() < num_channels {
                                resample_scratch.resize_with(num_channels, Vec::new);
                            }
                            for ch_buf in &mut resample_scratch[..num_channels] {
                                if ch_buf.len() < out_len {
                                    ch_buf.resize(out_len, 0.0f32);
                                }
                            }

                            let mut out_ptrs_stack = [ptr::null_mut::<u8>(); 16];
                            let mut out_ptrs_vec: Vec<*mut u8>;
                            let out_ptrs: &mut [*mut u8] = if num_channels <= 16 {
                                for ch in 0..num_channels {
                                    out_ptrs_stack[ch] = resample_scratch[ch].as_mut_ptr() as *mut u8;
                                }
                                &mut out_ptrs_stack[..num_channels]
                            } else {
                                out_ptrs_vec = resample_scratch[..num_channels]
                                    .iter_mut()
                                    .map(|ch| ch.as_mut_ptr() as *mut u8)
                                    .collect();
                                out_ptrs_vec.as_mut_slice()
                            };

                            // Input planes come from the source layout (e.g. 6 for 5.1),
                            // which differs from num_channels when downmixing.
                            let in_planes = if av_sample_fmt_is_planar((*frame).format) != 0 {
                                in_channels
                            } else {
                                1
                            };
                            let mut in_ptrs_stack = [ptr::null::<u8>(); 16];
                            let mut in_ptrs_vec: Vec<*const u8>;
                            let in_ptrs: &[*const u8] = if in_planes <= 16 {
                                for ch in 0..in_planes {
                                    in_ptrs_stack[ch] = frame_plane(ch);
                                }
                                &in_ptrs_stack[..in_planes]
                            } else {
                                in_ptrs_vec = (0..in_planes).map(&frame_plane).collect();
                                in_ptrs_vec.as_slice()
                            };

                            let converted = swr_convert(
                                ffmpeg.swr_ctx,
                                out_ptrs.as_mut_ptr(),
                                out_samples,
                                in_ptrs.as_ptr(),
                                nb_samples,
                            );

                            if converted > 0 {
                                let n = converted as usize;
                                for ch in 0..num_channels {
                                    buffer[ch].extend_from_slice(&resample_scratch[ch][..n]);
                                }
                            }
                        }
                    } else if (*frame).format == AV_SAMPLE_FMT_FLTP {
                        for ch in 0..num_channels {
                            let data_ptr = frame_plane(ch) as *const f32;
                            if data_ptr.is_null() {
                                continue;
                            }
                            let slice = core::slice::from_raw_parts(data_ptr, nb_samples as usize);
                            audio.buffer[ch].extend_from_slice(slice);
                        }
                    } else {
                        crate::log_debug!(
                            "[audio] no resampler for frame format {}; cannot import audio",
                            (*frame).format
                        );
                        return malUnknownError as prMALError;
                    }
                }
                if send_res == 0 {
                    break;
                }
                // Decoder was full (EAGAIN) or send failed: queued frames
                // are drained above, so retry this packet once before
                // dropping it instead of losing it silently.
                send_res = avcodec_send_packet(ffmpeg.audio_codec_ctx, ffmpeg.audio_packet);
                if send_res != 0 {
                    break;
                }
            }
        }
        av_packet_unref(ffmpeg.audio_packet);
    }

    // Normalize so buffer[read_offset] maps exactly to `position`: without
    // this advance, audio content from before `position` would be served at
    // `position` (audio lagging behind video after every seek).
    let delta = position - audio.start_sample;
    if delta > 0 {
        let skip = delta as usize;
        let min_len = audio.available_len(num_channels);
        if skip <= min_len {
            audio.advance(skip, num_channels);
            audio.start_sample = position;
            crate::log_verbose!("[audio] realign: drained {} samples", skip);
        } else {
            crate::log_debug!("[audio] realign skipped: skip={} > buffer len={}", skip, min_len);
        }
    }

    // Shortest channel bounds the copy so divergent lengths cannot panic.
    let min_len = audio.available_len(num_channels);
    let copy_size = std::cmp::min(size as usize, min_len);
    let read_offset = audio.read_offset;

    for ch in 0..host_channels {
        let dest = *buffer.add(ch);
        if dest.is_null() {
            continue;
        }
        if copy_size > 0 {
            let src = &audio.buffer[ch][read_offset..read_offset + copy_size];
            ptr::copy_nonoverlapping(src.as_ptr(), dest, copy_size);
        }

        if copy_size < size as usize {
            let remaining = size as usize - copy_size;
            let dest_remaining = dest.add(copy_size);
            ptr::write_bytes(dest_remaining, 0, remaining);
        }
    }

    if copy_size > 0 {
        audio.advance(copy_size, num_channels);
    }
    audio.start_sample += copy_size as i64;
    crate::log_verbose!("[audio] served: pos={} size={} copy={} short_fill={}", position, size, copy_size, copy_size < size as usize);

    malNoError as prMALError
}

pub unsafe fn handle_get_peak_audio(file_ref: *mut c_void, param: *mut c_void) -> prMALError {
    let peak_rec = param as *mut imPeakAudioRec;
    if peak_rec.is_null() || file_ref.is_null() {
        return malUnknownError as prMALError;
    }
    let peak_rec = &mut *peak_rec;

    if peak_rec.inNumSampleFrames <= 0
        || peak_rec.outMaxima.is_null()
        || peak_rec.outMinima.is_null()
    {
        return malUnknownError as prMALError;
    }
    let num_samples = peak_rec.inNumSampleFrames as usize;
    let Some(shared) = get_instance(file_ref) else {
        return malUnknownError as prMALError;
    };

    let codec_channels = {
        let ffmpeg = shared.ffmpeg.lock().unwrap_or_else(|e| e.into_inner());
        if !ffmpeg.audio_codec_ctx.is_null() {
            let raw = (*ffmpeg.audio_codec_ctx).ch_layout.nb_channels;
            if shared.prefs.audio_passthrough {
                raw as usize
            } else {
                crate::utils::importer::output_channels(raw)
            }
        } else {
            2
        }
    };
    // Never write past the channel arrays the host allocated for the
    // channel count reported in imGetInfo8.
    let num_channels = codec_channels.min(shared.audio_channels.max(0) as usize);

    for ch in 0..num_channels {
        let max_buf = *peak_rec.outMaxima.add(ch);
        let min_buf = *peak_rec.outMinima.add(ch);
        if !max_buf.is_null() && !min_buf.is_null() {
            let max_slice = std::slice::from_raw_parts_mut(max_buf, num_samples);
            let min_slice = std::slice::from_raw_parts_mut(min_buf, num_samples);
            max_slice.fill(0.0);
            min_slice.fill(0.0);
        }
    }

    malNoError as prMALError
}
