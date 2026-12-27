use std::ffi::{c_void, CString};
use std::ptr;
use crate::*;
use crate::ffmpeg_ffi::*;
use crate::importer::types::*;
use crate::utils::get_utf16_string;
use std::sync::{Arc, Mutex, Condvar};
use std::collections::{HashSet, VecDeque};

pub unsafe extern "C" fn get_format(
    ctx: *mut AVCodecContext,
    pix_fmts: *const AVPixelFormat,
) -> AVPixelFormat {
    // Invoked from inside FFmpeg's decoder: a panic here would escape
    // across the C boundary and abort the host. Fall back to the first
    // offered format (usually a software format) on any failure.
    let fallback = if pix_fmts.is_null() {
        AV_PIX_FMT_NONE
    } else {
        *pix_fmts
    };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        get_format_inner(ctx, pix_fmts)
    })) {
        Ok(fmt) => fmt,
        Err(_) => fallback,
    }
}

unsafe fn get_format_inner(
    ctx: *mut AVCodecContext,
    pix_fmts: *const AVPixelFormat,
) -> AVPixelFormat {
    if pix_fmts.is_null() {
        return AV_PIX_FMT_NONE;
    }
    // Only accept a HW format matching the device actually created
    // (D3D11VA vs CUDA vs VideoToolbox); otherwise keep scanning so a
    // software format further down the list is selected.
    let hw_type = if ctx.is_null() || (*ctx).hw_device_ctx.is_null() {
        AV_HWDEVICE_TYPE_NONE
    } else {
        let device = (*(*ctx).hw_device_ctx).data as *mut AVHWDeviceContext;
        if device.is_null() {
            AV_HWDEVICE_TYPE_NONE
        } else {
            (*device).type_
        }
    };
    let mut i = 0usize;
    while i < 64 {
        let fmt = *pix_fmts.add(i);
        if fmt == AV_PIX_FMT_NONE {
            break;
        }
        let want = if fmt == AV_PIX_FMT_D3D11 || fmt == AV_PIX_FMT_D3D11VA_VLD {
            AV_HWDEVICE_TYPE_D3D11VA
        } else if fmt == AV_PIX_FMT_CUDA {
            AV_HWDEVICE_TYPE_CUDA
        } else if fmt == AV_PIX_FMT_VIDEOTOOLBOX {
            AV_HWDEVICE_TYPE_VIDEOTOOLBOX
        } else if fmt == AV_PIX_FMT_DXVA2_VLD {
            AV_HWDEVICE_TYPE_DXVA2
        } else {
            AV_HWDEVICE_TYPE_NONE
        };
        if want != AV_HWDEVICE_TYPE_NONE && want == hw_type {
            crate::log_verbose!("get_format: SELECTED HW FORMAT = {}", fmt);
            return fmt;
        }
        i += 1;
    }
    *pix_fmts
}

pub unsafe fn handle_open_file8(_std_parms: *mut imStdParms, param1: *mut c_void, param2: *mut c_void) -> prMALError {
    let file_ref_ptr = param1 as *mut *mut c_void;
    let file_open = param2 as *mut imFileOpenRec8;
    if file_open.is_null() || file_ref_ptr.is_null() {
        return malUnknownError as prMALError;
    }
    let file_open = &mut *file_open;

    // Premiere can call imOpenFile8 again for a file that was only "quieted"
    // (imQuietFile keeps the private data alive). Reusing the existing
    // the registered state avoids leaking it and avoids spawning a second worker
    // thread for the same file.
    let private_data = file_open.privatedata;
    if get_instance(private_data).is_some() {
        *file_ref_ptr = private_data;
        file_open.fileinfo.fileref = private_data;
        return malNoError as prMALError;
    }

    let file_info = &file_open.fileinfo;

    let path_str = get_utf16_string(file_info.filepath);
    let Ok(path_c) = CString::new(path_str.clone()) else {
        return malUnknownError as prMALError;
    };

    let mut fmt_ctx: *mut AVFormatContext = ptr::null_mut();
    if avformat_open_input(&mut fmt_ctx, path_c.as_ptr(), ptr::null_mut(), ptr::null_mut()) != 0 {
        return malUnknownError as prMALError;
    }

    if avformat_find_stream_info(fmt_ctx, ptr::null_mut()) < 0 {
        avformat_close_input(&mut fmt_ctx);
        return malUnknownError as prMALError;
    }

    let (video_stream_idx, audio_stream_idx) =
        crate::importer::types::select_streams(fmt_ctx, file_open.inStreamIdx);

    if video_stream_idx == -1 && audio_stream_idx == -1 {
        avformat_close_input(&mut fmt_ctx);
        return if file_open.inStreamIdx <= 0 {
            PrImporterReturnValue_imBadFile as prMALError
        } else {
            PrImporterReturnValue_imBadStreamIndex as prMALError
        };
    }

    // The video demuxer context only needs the video stream: drop every other
    // stream so MKVs with multiple audio/subtitle tracks don't flood the loop.
    if video_stream_idx != -1 {
        for i in 0..(*fmt_ctx).nb_streams {
            if i as i32 != video_stream_idx {
                (*(*(*fmt_ctx).streams.add(i as usize))).discard = AVDISCARD_ALL;
            }
        }
    }

    let mut codec_ctx: *mut AVCodecContext = ptr::null_mut();
    let mut hw_device_ctx: *mut AVBufferRef = ptr::null_mut();
    let mut bit_depth: u8 = 8;
    let mut hw_unsupported_profile = false;
    let prefs = crate::utils::importer::default_importer_prefs();

    // Audio-only files (e.g. Opus with cover art) are valid: skip the video
    // decoder and worker in that case.
    if video_stream_idx != -1 {
    let video_stream = *(*fmt_ctx).streams.add(video_stream_idx as usize);
    let video_codec_par = (*video_stream).codecpar;
    
    let codec_id = (*video_codec_par).codec_id;
    let codec_name_ptr = avcodec_get_name(codec_id);
    let codec_name = if !codec_name_ptr.is_null() {
        std::ffi::CStr::from_ptr(codec_name_ptr).to_string_lossy().into_owned()
    } else {
        "unknown".to_string()
    };
    
    crate::log_debug!("Importer opened file: {}, video codec: {} ({})", path_str, codec_name, codec_id);

    // Match by decoder name instead of numeric codec IDs: FFmpeg has renumbered
    // AVCodecID values across major versions (e.g. AV1 225 -> 222 in FFmpeg 8),
    // so compiled-in constants can reject files the runtime FFmpeg accepts.
    if !crate::utils::importer::is_supported_import_codec(&path_str, codec_name.as_str()) {
        crate::log_debug!("Importer rejected file: unsupported codec {} for {}", codec_name, path_str);
        avformat_close_input(&mut fmt_ctx);
        return PrImporterReturnValue_imBadFile as prMALError;
    }

    // Alpha: WebM VP9/VP8 alpha (Matroska BlockAdditional, alpha_mode=1)
    // is dropped by the native decoders; libvpx decoders preserve it.
    let alpha_mode = crate::importer::info::stream_metadata_value(video_stream, "alpha_mode");
    let has_alpha = crate::importer::info::pix_fmt_has_alpha((*video_codec_par).format)
        || crate::importer::info::alpha_mode_is_one(alpha_mode.as_deref());

    // With GPU acceleration on Windows, prefer the native AV1 decoder: it
    // honors D3D11VA/CUDA hw_device_ctx, while libdav1d silently ignores
    // it and decodes on CPU. Fall back to the generic decoder if unavailable.
    let codec = if has_alpha && codec_name == "vp9" {
        let libvpx = avcodec_find_decoder_by_name(c"libvpx-vp9".as_ptr());
        if !libvpx.is_null() { libvpx } else { avcodec_find_decoder(codec_id) }
    } else if has_alpha && codec_name == "vp8" {
        let libvpx = avcodec_find_decoder_by_name(c"libvpx".as_ptr());
        if !libvpx.is_null() { libvpx } else { avcodec_find_decoder(codec_id) }
    } else if codec_name == "av1" && crate::utils::importer::is_gpu_acceleration_enabled() {
        let native = avcodec_find_decoder_by_name(c"av1".as_ptr());
        if !native.is_null() { native } else { avcodec_find_decoder(codec_id) }
    } else {
        avcodec_find_decoder(codec_id)
    };
    if codec.is_null() {
        avformat_close_input(&mut fmt_ctx);
        return malUnknownError as prMALError;
    }

    codec_ctx = avcodec_alloc_context3(codec);
    if codec_ctx.is_null() {
        avformat_close_input(&mut fmt_ctx);
        return malUnknownError as prMALError;
    }

    let video_codec_par = (*(*(*fmt_ctx).streams.add(video_stream_idx as usize))).codecpar;
    if avcodec_parameters_to_context(codec_ctx, video_codec_par) < 0 {
        avcodec_free_context(&mut codec_ctx);
        avformat_close_input(&mut fmt_ctx);
        return malUnknownError as prMALError;
    }

    // Source bit depth gates HDR pixel-format preference in the importer.
    // HW decoders reject some profiles (H.264 Hi10P, 4:2:2/4:4:4 chroma);
    // route those to software decode instead of black/corrupt frames.
    {
        let desc = av_pix_fmt_desc_get((*codec_ctx).pix_fmt);
        if !desc.is_null() && (*desc).comp[0].depth > 0 {
            bit_depth = (*desc).comp[0].depth.clamp(0, u8::MAX as i32) as u8;
            hw_unsupported_profile = (codec_name == "h264" && bit_depth > 8)
                || (*desc).log2_chroma_w != 1
                || (*desc).log2_chroma_h != 1;
        } else if (*video_codec_par).bits_per_raw_sample > 0 {
            bit_depth = (*video_codec_par).bits_per_raw_sample.clamp(0, u8::MAX as i32) as u8;
            hw_unsupported_profile = codec_name == "h264" && bit_depth > 8;
        }
    }

    // Configure multi-threaded slice decoding (zero latency, high CPU parallelization)
    (*codec_ctx).thread_count = 0; // Auto-detect core count
    (*codec_ctx).thread_type = crate::ffmpeg_ffi::FF_THREAD_SLICE as i32;

    // Try hardware candidates in order, then software. A device context
    // can be created successfully even when the GPU lacks NVDEC support
    // for this codec/profile (e.g. AV1 on GTX 16xx / RTX 20xx), so a
    // failed avcodec_open2 must fall through to the next candidate
    // (CUDA -> D3D11VA -> software) instead of skipping D3D11VA.
    let mut candidates: Vec<(*mut AVBufferRef, &'static str)> = Vec::new();
    if crate::utils::importer::is_gpu_acceleration_enabled() && !prefs.force_software && !has_alpha && !hw_unsupported_profile {
        #[cfg(target_os = "macos")]
        {
            let mut device = ptr::null_mut();
            let err = av_hwdevice_ctx_create(
                &mut device,
                AV_HWDEVICE_TYPE_VIDEOTOOLBOX,
                ptr::null(),
                ptr::null_mut(),
                0
            );
            if err == 0 && !device.is_null() {
                candidates.push((device, "VideoToolbox"));
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            // A CUDA device alone does not imply that this decoder includes NVDEC.
            candidates = select_decode_devices(codec);
        }
    }
    candidates.push((ptr::null_mut(), "software"));

    let mut opened = false;
    for (index, (device, name)) in candidates.iter().enumerate() {
        if index > 0 {
            codec_ctx = avcodec_alloc_context3(codec);
            if codec_ctx.is_null()
                || avcodec_parameters_to_context(codec_ctx, video_codec_par) < 0
            {
                if !codec_ctx.is_null() {
                    avcodec_free_context(&mut codec_ctx);
                }
                continue;
            }
            (*codec_ctx).thread_count = 0;
            (*codec_ctx).thread_type = crate::ffmpeg_ffi::FF_THREAD_SLICE as i32;
        }
        if !device.is_null() {
            (*codec_ctx).hw_device_ctx = av_buffer_ref(*device);
            (*codec_ctx).get_format = Some(get_format);
            if *name == "CUDA" {
                // Reserve surfaces for frames held across seeks by the importer.
                (*codec_ctx).extra_hw_frames = 8;
            }
        }
        crate::log_debug!("Trying decoder device: {}", name);
        if avcodec_open2(codec_ctx, codec, ptr::null_mut()) >= 0 {
            hw_device_ctx = *device;
            opened = true;
            crate::log_debug!("Selected decoder device: {}", name);
            break;
        }
        crate::log_debug!(
            "Importer: {} decoder open failed for {}; trying next candidate",
            name,
            codec_name
        );
        // The context holds its own ref-counted copy of the device;
        // freeing it releases that copy.
        avcodec_free_context(&mut codec_ctx);
    }
    // Release local references for every candidate we did not keep.
    for (device, _) in candidates.iter() {
        if !device.is_null() && *device != hw_device_ctx {
            let mut device = *device;
            av_buffer_unref(&mut device);
        }
    }
    if !opened {
        avformat_close_input(&mut fmt_ctx);
        return malUnknownError as prMALError;
    }
    } // if video_stream_idx != -1

    let mut audio_codec_ctx: *mut AVCodecContext = ptr::null_mut();
    let mut audio_frame: *mut AVFrame = ptr::null_mut();
    let mut swr_ctx: *mut SwrContext = ptr::null_mut();
    let mut audio_buffer = Vec::new();

    if audio_stream_idx != -1 {
        let audio_stream = *(*fmt_ctx).streams.add(audio_stream_idx as usize);
        let audio_codec_par = (*audio_stream).codecpar;
        let audio_codec = avcodec_find_decoder((*audio_codec_par).codec_id);
        if !audio_codec.is_null() {
            audio_codec_ctx = avcodec_alloc_context3(audio_codec);
            if !audio_codec_ctx.is_null() {
                if avcodec_parameters_to_context(audio_codec_ctx, audio_codec_par) >= 0 {
                    if avcodec_open2(audio_codec_ctx, audio_codec, ptr::null_mut()) >= 0 {
                        audio_frame = av_frame_alloc();
                        
                        let in_sample_fmt = (*audio_codec_ctx).sample_fmt;
                        let out_sample_fmt = AV_SAMPLE_FMT_FLTP;
                        let sample_rate = (*audio_codec_ctx).sample_rate;
                        let channels = (*audio_codec_ctx).ch_layout.nb_channels;
                        
                        let in_ch_layout = (*audio_codec_ctx).ch_layout;
                        let out_channels = if prefs.audio_passthrough {
                            channels
                        } else {
                            crate::utils::importer::output_channels(channels) as i32
                        };
                        let mut out_ch_layout = (*audio_codec_ctx).ch_layout;
                        if out_channels != channels {
                            // 5.1/7.1 -> stereo (swresample applies the standard downmix matrix)
                            av_channel_layout_default(&mut out_ch_layout, out_channels);
                        }
                        
                        let err = swr_alloc_set_opts2(
                            &mut swr_ctx,
                            &out_ch_layout,
                            out_sample_fmt,
                            sample_rate,
                            &in_ch_layout,
                            in_sample_fmt,
                            sample_rate,
                            0,
                            ptr::null_mut()
                        );
                        if !swr_ctx.is_null() && (err < 0 || swr_init(swr_ctx) < 0) {
                            swr_free(&mut swr_ctx);
                            swr_ctx = ptr::null_mut();
                        }
                        
                        audio_buffer = vec![Vec::new(); out_channels as usize];
                    } else {
                        avcodec_free_context(&mut audio_codec_ctx);
                        audio_codec_ctx = ptr::null_mut();
                    }
                } else {
                    avcodec_free_context(&mut audio_codec_ctx);
                    audio_codec_ctx = ptr::null_mut();
                }
            }
        }
    }

    // A null audio frame would crash the first receive; disable audio
    // cleanly instead of storing it in the shared context.
    if audio_frame.is_null() {
        if !swr_ctx.is_null() {
            swr_free(&mut swr_ctx);
        }
        if !audio_codec_ctx.is_null() {
            avcodec_free_context(&mut audio_codec_ctx);
        }
        audio_buffer.clear();
    }

    let mut frame = av_frame_alloc();
    let mut packet = av_packet_alloc();
    if frame.is_null() || packet.is_null() {
        if !packet.is_null() {
            av_packet_free(&mut packet);
        }
        if !frame.is_null() {
            av_frame_free(&mut frame);
        }
        if !audio_frame.is_null() {
            av_frame_free(&mut audio_frame);
        }
        if !audio_codec_ctx.is_null() {
            avcodec_free_context(&mut audio_codec_ctx);
        }
        if !swr_ctx.is_null() {
            swr_free(&mut swr_ctx);
        }
        if !codec_ctx.is_null() {
            avcodec_free_context(&mut codec_ctx);
        }
        if !hw_device_ctx.is_null() {
            av_buffer_unref(&mut hw_device_ctx);
        }
        avformat_close_input(&mut fmt_ctx);
        return malUnknownError as prMALError;
    }

    // Open a second demuxer context for the audio path so the video worker and
    // audio decoding never interleave av_read_frame calls on one AVFormatContext
    // (interleaving discarded video packets and let audio seeks drag the shared
    // demuxer away mid-decode, producing missing frames).
    let mut audio_format_ctx: *mut AVFormatContext = ptr::null_mut();
    let mut audio_packet = av_packet_alloc();
    if audio_stream_idx != -1 && !audio_codec_ctx.is_null() && !audio_packet.is_null() {
        if avformat_open_input(&mut audio_format_ctx, path_c.as_ptr(), ptr::null_mut(), ptr::null_mut()) != 0 {
            audio_format_ctx = ptr::null_mut();
        } else if avformat_find_stream_info(audio_format_ctx, ptr::null_mut()) < 0
            || audio_stream_idx >= (*audio_format_ctx).nb_streams as i32
        {
            // Dedicated demuxer must agree on the audio stream index;
            // otherwise disable audio instead of reading the wrong stream.
            avformat_close_input(&mut audio_format_ctx);
            audio_format_ctx = ptr::null_mut();
        } else {
            for i in 0..(*audio_format_ctx).nb_streams {
                if i as i32 != audio_stream_idx {
                    (*(*(*audio_format_ctx).streams.add(i as usize))).discard = AVDISCARD_ALL;
                }
            }
        }
    }
    if audio_format_ctx.is_null() {
        // No separate context available: disable the audio path rather than
        // fall back to sharing the video demuxer.
        if !audio_codec_ctx.is_null() {
            avcodec_free_context(&mut audio_codec_ctx);
            audio_codec_ctx = ptr::null_mut();
        }
        av_packet_free(&mut audio_packet);
        audio_packet = ptr::null_mut();
    }

    let ffmpeg_ctx = Arc::new(Mutex::new(FFmpegContext {
        format_ctx: fmt_ctx,
        audio_format_ctx,
        codec_ctx,
        frame,
        packet,
        audio_codec_ctx,
        audio_packet,
        audio_frame,
        swr_ctx,
    }));

    let cache = Arc::new((
        Mutex::new(CacheState {
            frame_cache: VecDeque::new(),
            decoding_in_progress: HashSet::new(),
        }),
        Condvar::new(),
    ));

    let (worker_tx, rx) = std::sync::mpsc::channel();

    // The decode worker only exists for files with a video stream.
    let worker_thread = if video_stream_idx != -1 {
        let ffmpeg_clone = Arc::clone(&ffmpeg_ctx);
        let cache_clone = Arc::clone(&cache);
        let video_stream_idx_val = video_stream_idx;
        Some(std::thread::spawn(move || {
            // Contain worker panics: without this a panic in the decode
            // loop kills the only decode thread (and, pre-1.81 semantics,
            // could abort the host). On panic the receiver drops, so
            // senders fail fast instead of waiting out the condvar timeout
            // for every subsequent frame.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::importer::image::worker_thread_loop(ffmpeg_clone, video_stream_idx_val, cache_clone, rx);
            }));
            crate::log_debug!("importer worker thread exited (panic contained)");
        }))
    } else {
        drop(rx);
        None
    };

    let audio_channels = if audio_stream_idx != -1 {
        let stream = *(*fmt_ctx).streams.add(audio_stream_idx as usize);
        let raw = (*(*stream).codecpar).ch_layout.nb_channels;
        if prefs.audio_passthrough {
            raw
        } else {
            crate::utils::importer::output_channels(raw) as i32
        }
    } else {
        0
    };

    let shared = Arc::new(ImporterShared {
        ffmpeg: ffmpeg_ctx,
        video_stream_idx,
        audio_stream_idx,
        audio_channels,
        cache,
        worker_tx,
        worker_thread: Mutex::new(worker_thread),
        audio: Mutex::new(AudioBufferState {
            buffer: audio_buffer,
            start_sample: 0,
            needs_first_pts: false,
        }),
        hw_device_ctx,
        bit_depth,
        prefs,
        last_decoded_frame: Mutex::new(-999999),
        temp_bgra64_buffer: Mutex::new(Vec::new()),
        sws_cache: Mutex::new(None),
    });

    let handle = register_instance(shared);
    file_open.privatedata = handle;
    file_open.fileinfo.fileref = handle;
    *file_ref_ptr = handle;

    malNoError as prMALError
}

/// Hardware decoder candidates in preference order. Every supported
/// device that can be created is returned so the caller can fall
/// through on `avcodec_open2` failure (CUDA -> D3D11VA).
#[cfg(not(target_os = "macos"))]
unsafe fn select_decode_devices(codec: *const AVCodec) -> Vec<(*mut AVBufferRef, &'static str)> {
    let mut devices = Vec::new();
    for (kind, name) in [(AV_HWDEVICE_TYPE_CUDA, "CUDA"), (AV_HWDEVICE_TYPE_D3D11VA, "D3D11VA")] {
        let supported = (0..).map_while(|index| unsafe {
            avcodec_get_hw_config(codec, index).as_ref()
        }).any(|cfg| cfg.device_type == kind
            && (cfg.methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX as i32) != 0);
        if !supported {
            crate::log_debug!("Decoder has no {} hardware support", name);
            continue;
        }
        let mut device = ptr::null_mut();
        let result = unsafe {
            av_hwdevice_ctx_create(&mut device, kind, ptr::null(), ptr::null_mut(), 0)
        };
        if result == 0 && !device.is_null() {
            devices.push((device, name));
        } else {
            crate::log_debug!("{} device creation failed: {}", name, result);
        }
    }
    devices
}

pub unsafe fn handle_quiet_file(_param1: *mut c_void) -> prMALError {
    // We do not free the private data here, as it will be freed in handle_close_file.
    malNoError as prMALError
}

pub unsafe fn handle_close_file(file_ref_ptr: *mut c_void, private_data: *mut c_void) -> prMALError {
    let mut closed = remove_instance(private_data);
    if !file_ref_ptr.is_null() {
        let slot = file_ref_ptr as *mut *mut c_void;
        if closed.is_none() {
            closed = remove_instance(*slot);
        }
        if closed.is_some() {
            *slot = ptr::without_provenance_mut(usize::MAX);
        }
    }
    malNoError as prMALError
}

