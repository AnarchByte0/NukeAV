use std::ffi::c_void;
use std::os::raw::c_char;
use crate::*;

// Export format FourCC codes
const FOURCC_AV1: u32 = u32::from_be_bytes(*b"NukA");
const FOURCC_VP9: u32 = u32::from_be_bytes(*b"Nuk9");
const FOURCC_VP8: u32 = u32::from_be_bytes(*b"Nuk8"); // Default fallback (must match startup.rs)
const FOURCC_H264: u32 = u32::from_be_bytes(*b"NukH");
const FOURCC_HEVC: u32 = u32::from_be_bytes(*b"NukV");
const FOURCC_GIF: u32 = u32::from_be_bytes(*b"NukG");
const FOURCC_WEBP: u32 = u32::from_be_bytes(*b"NukW");
const FOURCC_PRORES: u32 = u32::from_be_bytes(*b"NukP");
const FOURCC_AUDIO: u32 = u32::from_be_bytes(*b"NukS");
const FOURCC_HAP: u32 = u32::from_be_bytes(*b"NukQ");
const MULTIPASS_SOFTWARE_PASSES: i32 = 2;
const MULTIPASS_HARDWARE_PASSES: i32 = 1;

/// Choose ordered video encoder candidates. Selecting 4:4:4/4:2:2/RGB chroma
/// or lossless CRF 0 forces software encoders that support those modes.
pub(crate) fn select_vcodec_candidates(
    codec_choice: i32,
    encoder_choice: i32,
    chroma_mode: i32,
    lossless_crf0: bool,
) -> &'static [&'static str] {
    if codec_choice == 3 && chroma_mode == 3 {
        return &["libx264rgb"];
    }
    if chroma_mode != 0 || lossless_crf0 {
        match codec_choice {
            0 => return &["libaom-av1"],
            3 => return &["libx264"],
            4 => return &["libx265"],
            _ => {}
        }
    }
    match (codec_choice, encoder_choice) {
        (0, 0) => &["av1_nvenc", "av1_amf", "av1_qsv", "libsvtav1", "libaom-av1"],
        (0, 1) => &["libsvtav1", "libaom-av1"],
        (0, 2) => &["av1_nvenc"],
        (0, 3) => &["av1_amf"],
        (0, 4) => &["av1_qsv"],
        (1, _) => &["libvpx-vp9"],
        (2, _) => &["libvpx"],
        (3, 0) => &["h264_nvenc", "h264_amf", "h264_qsv", "h264_videotoolbox", "libx264"],
        (3, 1) => &["libx264"],
        (3, 2) => &["h264_nvenc"],
        (3, 3) => &["h264_amf"],
        (3, 4) => &["h264_qsv"],
        (4, 0) => &["hevc_nvenc", "hevc_amf", "hevc_qsv", "hevc_videotoolbox", "libx265"],
        (4, 1) => &["libx265"],
        (4, 2) => &["hevc_nvenc"],
        (4, 3) => &["hevc_amf"],
        (4, 4) => &["hevc_qsv"],
        (5, _) => &["gif"],
        (6, _) => &["libwebp_anim"],
        (7, _) => &["prores_ks"],
        (8, _) => &["hap"],
        _ => &["libaom-av1"],
    }
}

/// Adobe reports channel *layout* types (1 = mono, 2 = stereo, 3 = 5.1),
/// not the physical channel count.
fn channel_count_from_type(channel_type: i32) -> i32 {
    match channel_type {
        1 => 1,
        2 => 2,
        3 => 6,
        n if n > 0 => n,
        _ => 2,
    }
}

/// Map the audio codec dropdown choice (0=AAC, 1=Opus, 2=PCM, 3=FLAC) and
/// container to an FFmpeg encoder name. WebM only accepts Opus-family audio.
/// Target File Size mode: video bitrate (bps) that fills `size_mb` over
/// `duration_sec` after audio bitrate and ~5% muxing overhead, floored at
/// 300 kbps so tiny targets still produce a playable file.
pub(crate) fn target_file_size_bitrate(size_mb: f64, duration_sec: f64, audio_bitrate_bps: f64) -> i64 {
    const MIN_VIDEO_BPS: f64 = 300_000.0;
    if size_mb <= 0.0 || duration_sec <= 0.0 {
        return MIN_VIDEO_BPS as i64;
    }
    let total_bps = size_mb * 8_000_000.0 / duration_sec / 1.05;
    (total_bps - audio_bitrate_bps.max(0.0)).max(MIN_VIDEO_BPS) as i64
}

/// Encoders that emit usable two-pass statistics (stats_out).
fn encoder_supports_two_pass(name: &str) -> bool {
    name.starts_with("libx26") || name.contains("libvpx") || name.contains("libaom")
}

fn audio_codec_name_for(choice: i32, container: i32) -> &'static str {
    if container == 7 {
        "opus"
    } else {
        match choice {
            1 => "opus",
            2 => "pcm_s16le",
            3 => "flac",
            _ => "aac",
        }
    }
}

fn gcd(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a.abs().max(1)
}

/// Ticks per second in Premiere's `PrTime` timebase.
const TICKS_PER_SEC: i64 = 254_016_000_000;

/// Convert a `PrTime` frame duration (ticks per frame) into a reduced
/// frames-per-second rational `(num, den)`.
///
/// Returns `None` when the value cannot be a real frame rate: non-positive
/// input, a reduced numerator/denominator that does not fit `i32` (the host
/// can hand back garbage `PrTime` values for some export dialog states, e.g.
/// one coprime to `TICKS_PER_SEC` yields `254016000000` which wraps to
/// `612929536` as `i32`), or an implausible rate (< 0.1 or > 1000 fps).
pub(crate) fn fps_rational_from_ticks(ticks: i64) -> Option<(i32, i32)> {
    if ticks <= 0 {
        return None;
    }
    let g = gcd(TICKS_PER_SEC, ticks);
    let num = TICKS_PER_SEC / g;
    let den = ticks / g;
    if num <= 0 || den <= 0 || num > i32::MAX as i64 || den > i32::MAX as i64 {
        return None;
    }
    let fps = num as f64 / den as f64;
    if !(0.1..=1000.0).contains(&fps) {
        return None;
    }
    Some((num as i32, den as i32))
}

/// Ticks per frame for a validated rational, using `i128` so a large
/// denominator cannot overflow.
pub(crate) fn ticks_from_fps_rational(num: i32, den: i32) -> i64 {
    if num <= 0 || den <= 0 {
        return TICKS_PER_SEC / 30;
    }
    let ticks = TICKS_PER_SEC as i128 * den as i128 / num as i128;
    i64::try_from(ticks).unwrap_or(TICKS_PER_SEC / 30)
}

#[allow(unused_variables)]
fn log_debug(msg: &str) {
    #[cfg(debug_assertions)]
    {
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        crate::log_debug!("[{:.4}] {}", time, msg);
    }
}

pub unsafe fn handle_export(std_parms: *mut exportStdParms, param1: *mut c_void) -> prMALError {
    log_debug("--- handle_export STARTED ---");
    let mut aborted_flag = false;
    let mut export_error: Option<prMALError> = None;
    let export_rec = param1 as *mut exDoExportRec;
    if export_rec.is_null() {
        log_debug("Error: export_rec is null");
        return PrExportReturnValue_exportReturn_InternalError as prMALError;
    }
    if std_parms.is_null() {
        log_debug("Error: std_parms is null");
        return PrExportReturnValue_exportReturn_InternalError as prMALError;
    }
    
    if !export_rec.is_null() && !std_parms.is_null() {
        let export_rec = &mut *export_rec;
        let std_parms = &*std_parms;
        
        let export_audio_val = export_rec.exportAudio;
        let export_video_val = export_rec.exportVideo;
        let start_time_val = export_rec.startTime;
        let end_time_val = export_rec.endTime;
        log_debug(&format!("exportAudio: {}, exportVideo: {}", export_audio_val, export_video_val));
        log_debug(&format!("startTime: {}, endTime: {}", start_time_val, end_time_val));
        
        if let Some(get_basic_suite) = std_parms.getSPBasicSuite {
            let basic_suite_ptr = get_basic_suite();
            if basic_suite_ptr.is_null() {
                log_debug("Error: basic_suite_ptr is null");
            } else {
                let basic_suite = &*(basic_suite_ptr as *const SPBasicSuite);
                
                if let Some(acquire_suite) = basic_suite.AcquireSuite {
                    let mut param_suite_ptr: *const c_void = core::ptr::null();
                    let mut render_suite_ptr: *const c_void = core::ptr::null();
                    let mut audio_suite_ptr: *const c_void = core::ptr::null();
                    let mut progress_suite_ptr: *const c_void = core::ptr::null();
                    let mut info_suite_ptr: *const c_void = core::ptr::null();
                    
                    acquire_suite(kPrSDKExportParamSuite.as_ptr() as *const c_char, kPrSDKExportParamSuiteVersion as i32, &mut param_suite_ptr);
                    acquire_suite(kPrSDKSequenceRenderSuite.as_ptr() as *const c_char, kPrSDKSequenceRenderSuiteVersion as i32, &mut render_suite_ptr);
                    acquire_suite(kPrSDKSequenceAudioSuite.as_ptr() as *const c_char, kPrSDKSequenceAudioSuiteVersion as i32, &mut audio_suite_ptr);
                    acquire_suite(kPrSDKExportProgressSuite.as_ptr() as *const c_char, kPrSDKExportProgressSuiteVersion as i32, &mut progress_suite_ptr);
                    acquire_suite(kPrSDKExportInfoSuite.as_ptr() as *const c_char, kPrSDKExportInfoSuiteVersion as i32, &mut info_suite_ptr);
                    
                    log_debug(&format!("param_suite_ptr: {:?}, render_suite_ptr: {:?}, audio_suite_ptr: {:?}, progress_suite_ptr: {:?}, info_suite_ptr: {:?}", param_suite_ptr, render_suite_ptr, audio_suite_ptr, progress_suite_ptr, info_suite_ptr));
                    
                    // Query timeline width and height as fallback
                    let mut timeline_width = 1920;
                    let mut timeline_height = 1080;
                    if !info_suite_ptr.is_null() {
                        let info_suite = &*(info_suite_ptr as *const PrSDKExportInfoSuite);
                        if let Some(get_src_info) = info_suite.GetExportSourceInfo {
                            let mut info_val: PrParam = core::mem::zeroed();
                            if get_src_info(export_rec.exporterPluginID, PrExportSourceInfoSelector_kExportInfo_VideoWidth, &mut info_val) == 0 {
                                timeline_width = info_val.__bindgen_anon_1.mInt32;
                            }
                            if get_src_info(export_rec.exporterPluginID, PrExportSourceInfoSelector_kExportInfo_VideoHeight, &mut info_val) == 0 {
                                timeline_height = info_val.__bindgen_anon_1.mInt32;
                            }
                        }
                    }

                    if !param_suite_ptr.is_null() && !render_suite_ptr.is_null() {
                        let param_suite = &*(param_suite_ptr as *const PrSDKExportParamSuite);
                        let render_suite = &*(render_suite_ptr as *const PrSDKSequenceRenderSuite);
                        
                        // 1. Get FPS
                        let mut val: exParamValues = core::mem::zeroed();
                        let mut fps_query_ok = false;
                        if let Some(get_param_value) = param_suite.GetParamValue {
                            fps_query_ok = get_param_value(export_rec.exporterPluginID, 0, ADBEVideoFPS.as_ptr() as *const c_char, &mut val) == 0;
                        }
                        // Only trust the union when the query succeeded; the
                        // host may otherwise leave stale/garbage bytes.
                        let ticks_per_frame_raw = if fps_query_ok {
                            val.value.__bindgen_anon_1.timeValue
                        } else {
                            0
                        };
                        // The sequence's own frame rate is an independent
                        // source when the param is missing/garbage.
                        let mut info_ticks: i64 = 0;
                        if !info_suite_ptr.is_null() {
                            let info_suite = &*(info_suite_ptr as *const PrSDKExportInfoSuite);
                            if let Some(get_src_info) = info_suite.GetExportSourceInfo {
                                let mut info_val: PrParam = core::mem::zeroed();
                                if get_src_info(export_rec.exporterPluginID, PrExportSourceInfoSelector_kExportInfo_VideoFrameRate, &mut info_val) == 0 {
                                    info_ticks = info_val.__bindgen_anon_1.mInt64;
                                }
                            }
                        }
                        // 0 = failed query, -1 = "Custom" sentinel, and the host
                        // sometimes reports garbage. Validate the reduced
                        // rational (fits i32, plausible rate) and fall back to
                        // the sequence rate, then 30 fps. The render loop
                        // advances by this value, so it must stay positive.
                        let param_fps = fps_rational_from_ticks(ticks_per_frame_raw);
                        let info_fps = fps_rational_from_ticks(info_ticks);
                        let (fps_num, fps_den, fps_source) = match (param_fps, info_fps) {
                            (Some((n, d)), _) => (n, d, "ADBEVideoFPS"),
                            (None, Some((n, d))) => (n, d, "sequence frame rate"),
                            (None, None) => (30, 1, "default 30 fps"),
                        };
                        let ticks_per_frame = ticks_from_fps_rational(fps_num, fps_den);
                        // Release-visible: this line is the key diagnostic when
                        // an export fails with "Invalid frame rate".
                        crate::log_debug!(
                            "Frame rate: {}/{} from {} (param ticks {}, sequence ticks {}, frame duration {} ticks)",
                            fps_num, fps_den, fps_source, ticks_per_frame_raw, info_ticks, ticks_per_frame
                        );
                        if ticks_per_frame_raw > 0 && param_fps.is_none() {
                            crate::log_debug!(
                                "ADBEVideoFPS returned an implausible frame duration ({} ticks); ignored",
                                ticks_per_frame_raw
                            );
                        }
                        
                        // 2. Init Renderer (skipped for dedicated audio-only exporter)
                        let is_audio_only = export_rec.fileType == FOURCC_AUDIO;
                        let mut video_render_id: csSDK_uint32 = 0;
                        let mut video_renderer_ready = false;
                        if !is_audio_only {
                            if let Some(make_renderer) = render_suite.MakeVideoRenderer {
                                let err = make_renderer(export_rec.exporterPluginID, &mut video_render_id, ticks_per_frame);
                                log_debug(&format!("MakeVideoRenderer result: {}, render_id: {}", err, video_render_id));
                                if err == 0 {
                                    video_renderer_ready = true;
                                }
                            }
                            if !video_renderer_ready {
                                export_error = Some(PrExportReturnValue_exportReturn_InternalError as prMALError);
                            }
                        }
                        
                        // 3. Acquire File Suite & PPix Suite
                        let mut file_suite_ptr: *const c_void = core::ptr::null();
                        let mut ppix_suite_ptr: *const c_void = core::ptr::null();
                        acquire_suite(kPrSDKExportFileSuite.as_ptr() as *const c_char, kPrSDKExportFileSuiteVersion as i32, &mut file_suite_ptr);
                        acquire_suite(kPrSDKPPixSuite.as_ptr() as *const c_char, kPrSDKPPixSuiteVersion as i32, &mut ppix_suite_ptr);
                        
                        log_debug(&format!("file_suite_ptr: {:?}, ppix_suite_ptr: {:?}", file_suite_ptr, ppix_suite_ptr));
                        
                        if !file_suite_ptr.is_null() && !ppix_suite_ptr.is_null() {
                            let file_suite = &*(file_suite_ptr as *const PrSDKExportFileSuite);
                            let ppix_suite = &*(ppix_suite_ptr as *const PrSDKPPixSuite);
                            
                            // Get Parameters for FFmpeg (read via query:: helpers,
                            // each with a fresh zeroed value struct)
                            let codec_choice = if export_rec.fileType == FOURCC_AV1 {
                                0 // AV1
                            } else if export_rec.fileType == FOURCC_VP9 {
                                1 // VP9
                            } else if export_rec.fileType == FOURCC_H264 {
                                3 // H.264
                            } else if export_rec.fileType == FOURCC_HEVC {
                                4 // HEVC
                            } else if export_rec.fileType == FOURCC_GIF {
                                5 // GIF
                            } else if export_rec.fileType == FOURCC_WEBP {
                                6 // WebP
                            } else if export_rec.fileType == FOURCC_PRORES {
                                7 // ProRes
                            } else if export_rec.fileType == FOURCC_HAP {
                                8 // HAP
                            } else {
                                2 // VP8 (fallback)
                            };
                            let mut encoder_choice = 0;
                            let mut width = 1920;
                            let mut height = 1080;
                            let mut par_num = 1;
                            let mut par_den = 1;
                            let mut target_bitrate = 10.0;
                            let quality: f64; // assigned from QP/CQ params below
                            let mut sample_rate = 48000.0;
                            let mut channels = 2; // stereo
                            let mut container_choice = -1; // unknown: infer muxer from the filename extension
                            let mut multiplexer_choice = 0; // MP4
                            let mut bitrate_mode = 0; // default VBR
                            let mut max_bitrate = 12.0;
                            let mut audio_bitrate_choice = 1; // default 128 kbps
                            let mut audio_codec_choice = 0; // AAC
                            let mut gop_size = 33;
                            let mut profile = -1; // Auto (encoder derives)
                            let mut level = -1;
                            let mut tier = -1;
                            let mut colorspace = 0;
                            let mut include_alpha = false;
                            let chroma_mode: i32;
                            let hap_format: i32;
                            let split_audio_tracks: bool;
                            let mut gif_max_colors = 256;
                            let mut gif_dither = 0;
                            let mut gif_loop_count = 0;
                            let mut webp_quality = 80.0;
                            let webp_lossless: bool; // assigned from params below
                            let mut webp_loop_count = 0;
                            let mut target_file_size_mb = 25.0;
                            let mut film_grain = 0.0;
                            let mut custom_flags = String::new();
                            
                            let mut preset = 4;
                            let mut tuning = 0;
                            let mut multipass = 0;
                            let mut lookahead = true;
                            let mut spatial_aq = true;
                            let mut bframes = 2;
                            let mut bframe_ref = 0;

                            {
                                use crate::exporter::query::{get_float_param, get_int_param, get_ratio_param};
                                let pid = export_rec.exporterPluginID;
                                encoder_choice = get_int_param(param_suite, pid, 0, b"NukeAV1Encoder\0", encoder_choice);
                                width = get_int_param(param_suite, pid, 0, ADBEVideoWidth, width);
                                height = get_int_param(param_suite, pid, 0, ADBEVideoHeight, height);
                                let (ratio_num, ratio_den) = get_ratio_param(param_suite, pid, 0, ADBEVideoAspect, (par_num, par_den));
                                if ratio_num > 0 && ratio_den > 0 {
                                    par_num = ratio_num;
                                    par_den = ratio_den;
                                }
                                bitrate_mode = get_int_param(param_suite, pid, 0, ADBEVideoBitrateEncoding, bitrate_mode);

                                // The bitrate is a bitrate even when QP/CQ rate
                                // control is active; QP/CQ values are separate
                                // parameters and must not be read as Mbps.
                                target_bitrate = get_float_param(param_suite, pid, 0, ADBEVideoTargetBitrate, target_bitrate);

                                let constant_qp = get_float_param(param_suite, pid, 0, b"NukeVideoConstantQP\0", 0.0);
                                let target_quality = get_float_param(param_suite, pid, 0, b"NukeVideoTargetQuality\0", 0.0);
                                quality = if bitrate_mode == 1 {
                                    constant_qp
                                } else if bitrate_mode == 3 {
                                    target_quality
                                } else {
                                    0.0
                                };

                                max_bitrate = get_float_param(param_suite, pid, 0, ADBEVideoMaxBitrate, max_bitrate);

                                // Read OBS options
                                preset = get_int_param(param_suite, pid, 0, b"NukePreset\0", preset);
                                tuning = get_int_param(param_suite, pid, 0, b"NukeTuning\0", tuning);
                                multipass = get_int_param(param_suite, pid, 0, b"NukeMultipass\0", multipass);
                                lookahead = get_int_param(param_suite, pid, 0, b"NukeLookAhead\0", if lookahead { 1 } else { 0 }) != 0;
                                spatial_aq = get_int_param(param_suite, pid, 0, b"NukeAdaptiveQuant\0", if spatial_aq { 1 } else { 0 }) != 0;
                                bframes = get_int_param(param_suite, pid, 0, b"NukeBFrames\0", bframes);
                                bframe_ref = get_int_param(param_suite, pid, 0, b"NukeBFrameRef\0", bframe_ref);

                                sample_rate = get_float_param(param_suite, pid, 0, ADBEAudioRatePerSecond, sample_rate);
                                channels = channel_count_from_type(get_int_param(param_suite, pid, 0, ADBEAudioNumChannels, channels));
                                audio_bitrate_choice = get_int_param(param_suite, pid, 0, ADBEAudioBitrate, audio_bitrate_choice);
                                audio_codec_choice = get_int_param(param_suite, pid, 0, b"NukeAudioCodec\0", audio_codec_choice);

                                container_choice = get_int_param(param_suite, pid, 0, b"ADBEVideoContainer\0", container_choice);
                                multiplexer_choice = get_int_param(param_suite, pid, 0, b"ADBEExporterMultiplexerDropdown\0", multiplexer_choice);
                                colorspace = get_int_param(param_suite, pid, 0, b"NukeVideoColorSpace\0", colorspace);
                                include_alpha = get_int_param(param_suite, pid, 0, b"NukeIncludeAlpha\0", if include_alpha { 1 } else { 0 }) != 0;
                                chroma_mode = get_int_param(param_suite, pid, 0, b"NukeChromaSubsampling\0", 0);
                                hap_format = get_int_param(param_suite, pid, 0, b"NukeHapFormat\0", 0);
                                split_audio_tracks = get_int_param(param_suite, pid, 0, b"NukeSplitAudioTracks\0", 0) != 0;
                                gif_max_colors = get_int_param(param_suite, pid, 0, b"NukeGifMaxColors\0", gif_max_colors).clamp(2, 256);
                                gif_dither = get_int_param(param_suite, pid, 0, b"NukeGifDither\0", gif_dither).clamp(0, 3);
                                gif_loop_count = get_int_param(param_suite, pid, 0, b"NukeGifLoop\0", gif_loop_count).clamp(0, 65535);
                                webp_quality = get_float_param(param_suite, pid, 0, b"NukeWebPQuality\0", webp_quality).clamp(0.0, 100.0);
                                webp_lossless = get_int_param(param_suite, pid, 0, b"NukeWebPLossless\0", 0) != 0;
                                webp_loop_count = get_int_param(param_suite, pid, 0, b"NukeWebPLoop\0", webp_loop_count).clamp(0, 65535);
                                target_file_size_mb = get_float_param(param_suite, pid, 0, b"NukeTargetFileSizeMB\0", target_file_size_mb);

                                let mut flags_val: exParamValues = core::mem::zeroed();
                                if let Some(get_param_value) = param_suite.GetParamValue
                                    && get_param_value(pid, 0, b"NukeCustomFFmpegFlags\0".as_ptr() as *const c_char, &mut flags_val) == 0
                                {
                                    custom_flags = crate::utils::get_utf16_string(core::ptr::addr_of!(flags_val.paramString) as *const _);
                                }

                                // Codec-specific parameters
                                if codec_choice == 0 { // AV1
                                    gop_size = get_float_param(param_suite, pid, 0, b"NukeAV1KeyFrame\0", gop_size as f64) as i32;
                                    profile = get_int_param(param_suite, pid, 0, b"NukeAV1Profile\0", profile);
                                    level = get_int_param(param_suite, pid, 0, b"NukeAV1Level\0", level);
                                    tier = get_int_param(param_suite, pid, 0, b"NukeAV1Tier\0", tier);
                                    film_grain = get_float_param(param_suite, pid, 0, b"NukeVideoFilmGrain\0", film_grain);
                                } else if codec_choice == 1 { // VP9
                                    gop_size = get_float_param(param_suite, pid, 0, b"NukeVP9KeyFrame\0", gop_size as f64) as i32;
                                    profile = get_int_param(param_suite, pid, 0, b"NukeVP9Profile\0", profile);
                                } else if codec_choice == 2 { // VP8
                                    gop_size = get_float_param(param_suite, pid, 0, b"NukeVP8KeyFrame\0", gop_size as f64) as i32;
                                } else if codec_choice == 7 { // ProRes
                                    // Values match AV_PROFILE_PRORES_*; the
                                    // encoder default is 422 HQ when unset.
                                    profile = get_int_param(param_suite, pid, 0, b"NukeProResProfile\0", profile);
                                }
                            }
                            
                            let audio_bitrate = match audio_bitrate_choice {
                                0 => 96000,
                                1 => 128000,
                                2 => 160000,
                                3 => 192000,
                                4 => 256000,
                                5 => 320000,
                                _ => 128000,
                            };

                            // Target File Size mode (4): derive the video
                            // bitrate from size/duration, then encode as CBR.
                            // Effective audio bitrate: 0 when audio will not
                            // be muxed (disabled/suppressed/GIF/WebP), real PCM
                            // rate for PCM, estimated 2x dropdown for FLAC.
                            let effective_audio_bps = if export_rec.exportAudio == 0
                                || multiplexer_choice == 2
                                || codec_choice == 5
                                || codec_choice == 6
                            {
                                0.0
                            } else {
                                match audio_codec_choice {
                                    2 => sample_rate * 16.0 * channels as f64,
                                    3 => audio_bitrate as f64 * 2.0,
                                    _ => audio_bitrate as f64,
                                }
                            };
                            let encoder_bitrate_mode = if bitrate_mode == 4 {
                                let duration_sec = (export_rec.endTime - export_rec.startTime) as f64
                                    / 254_016_000_000.0;
                                target_bitrate = target_file_size_bitrate(
                                    target_file_size_mb,
                                    duration_sec,
                                    effective_audio_bps,
                                ) as f64
                                    / 1_000_000.0;
                                crate::log_debug!(
                                    "Export target file size: {} MB over {:.2}s -> video bitrate {:.3} Mbps",
                                    target_file_size_mb, duration_sec, target_bitrate
                                );
                                0
                            } else {
                                bitrate_mode
                            };
                            
                            log_debug(&format!("params: codec: {}, enc: {}, size: {}x{}, br: {}, sr: {}, ch: {}, container: {}", codec_choice, encoder_choice, width, height, target_bitrate, sample_rate, channels, container_choice));
                            
                            let lossless_crf0 = encoder_bitrate_mode == 1 && quality.round() <= 0.0;
                            let vcodec_candidates = select_vcodec_candidates(
                                codec_choice,
                                encoder_choice,
                                chroma_mode,
                                lossless_crf0,
                            );

                            // Multiplexer dropdown: 0=MP4 (container choice as-is),
                            // 1=3GPP (3gp muxer for MP4-family containers, sentinel 8),
                            // 2=None (raw video stream, audio suppressed below).
                            let effective_container = if multiplexer_choice == 1
                                && matches!(container_choice, 1..=3)
                            {
                                8
                            } else {
                                container_choice
                            };

                            // WebM only accepts Vorbis/Opus audio. The params UI
                            // now restricts the list, but a preset can still
                            // carry an incompatible value: log the override in
                            // release builds instead of silently changing it.
                            if container_choice == 7 && audio_codec_choice != 1 {
                                crate::log_debug!(
                                    "WebM container cannot carry audio codec {}; using Opus instead",
                                    audio_codec_choice
                                );
                            }
                            let audio_codec = audio_codec_name_for(audio_codec_choice, container_choice);

                            // crate::log_debug! is active in release builds
                            // (the local log_debug above is debug-only), so
                            // export failures remain diagnosable from the
                            // reporter's log.
                            crate::log_debug!(
                                "Export params: codec={}, size={}x{}, container={}, multiplexer={}, multipass={}, audio_codec={}, sample_rate={}, channels={}, audio_bitrate={}",
                                codec_choice,
                                width,
                                height,
                                container_choice,
                                multiplexer_choice,
                                multipass,
                                audio_codec,
                                sample_rate,
                                channels,
                                audio_bitrate
                            );

                            let audio_enabled = export_rec.exportAudio != 0;
                            let mut audio_render_id: csSDK_uint32 = 0;
                            let mut audio_render_initialized = false;

                            if audio_enabled && !audio_suite_ptr.is_null() {
                                let audio_suite = &*(audio_suite_ptr as *const PrSDKSequenceAudioSuite);
                                let mut channel_labels = match channels {
                                    1 => vec![PrAudioChannelLabel_kPrAudioChannelLabel_FrontCenter],
                                    2 => vec![
                                        PrAudioChannelLabel_kPrAudioChannelLabel_FrontLeft,
                                        PrAudioChannelLabel_kPrAudioChannelLabel_FrontRight,
                                    ],
                                    6 => vec![
                                        PrAudioChannelLabel_kPrAudioChannelLabel_FrontLeft,
                                        PrAudioChannelLabel_kPrAudioChannelLabel_FrontRight,
                                        PrAudioChannelLabel_kPrAudioChannelLabel_FrontCenter,
                                        PrAudioChannelLabel_kPrAudioChannelLabel_LowFrequency,
                                        PrAudioChannelLabel_kPrAudioChannelLabel_BackLeft,
                                        PrAudioChannelLabel_kPrAudioChannelLabel_BackRight,
                                    ],
                                    _ => vec![PrAudioChannelLabel_kPrAudioChannelLabel_Discrete; channels as usize],
                                };

                                if let Some(make_audio_renderer) = audio_suite.MakeAudioRenderer {
                                    let err = make_audio_renderer(
                                        export_rec.exporterPluginID,
                                        export_rec.startTime,
                                        channels as u32,
                                        channel_labels.as_mut_ptr(),
                                        PrAudioSampleType_kPrAudioSampleType_32BitFloat,
                                        sample_rate as f32,
                                        &mut audio_render_id,
                                    );
                                    log_debug(&format!("MakeAudioRenderer result: {}, audio_render_id: {}", err, audio_render_id));
                                    if err == 0 {
                                        audio_render_initialized = true;
                                    } else {
                                        // Audio was requested; exporting video-only
                                        // without telling the user is wrong.
                                        export_error = Some(PrExportReturnValue_exportReturn_ErrAudioEncoderConfiguration as prMALError);
                                    }
                                }
                            }
                            
                            // Fallback if width/height are set to -1 (Custom option in presets)
                            // In this case, we read the sequence width/height from the queried timeline info
                            if width <= 0 {
                                width = timeline_width;
                            }
                            if height <= 0 {
                                height = timeline_height;
                            }

                            // fps_num/fps_den were validated, reduced and
                            // range-checked when the frame rate was read.
                            let fps = fps_num as f64 / fps_den as f64;
                            
                            // Get Platform Path
                            let mut path_len: csSDK_int32 = 0;
                            if let Some(get_path) = file_suite.GetPlatformPath {
                                get_path(export_rec.fileObject, &mut path_len, core::ptr::null_mut());
                                log_debug(&format!("GetPlatformPath path_len: {}", path_len));
                                if path_len > 0 {
                                    let mut utf16_path: Vec<u16> = vec![0; path_len as usize];
                                    get_path(export_rec.fileObject, &mut path_len, utf16_path.as_mut_ptr());
                                    
                                    let os_string = crate::utils::get_utf16_string(utf16_path.as_ptr());
                                    if is_audio_only {
                                        let output_path = os_string;
                                        let audio_only_codec = match container_choice {
                                            11 | 12 => "opus",
                                            _ => "flac",
                                        };
                                        if !audio_render_initialized {
                                            crate::log_debug!("Audio-only export failed: audio renderer was not initialized");
                                            export_error = Some(PrExportReturnValue_exportReturn_ErrAudioEncoderConfiguration as prMALError);
                                        } else {
                                            match crate::exporter::ffmpeg::FFmpegEncoder::new_audio_only(
                                                &output_path,
                                                audio_only_codec,
                                                container_choice,
                                                sample_rate as i32,
                                                channels,
                                                audio_bitrate,
                                            ) {
                                                Ok(mut encoder) => {
                                                    let total_audio_samples = (((export_rec.endTime - export_rec.startTime).max(0) as f64
                                                        / TICKS_PER_SEC as f64)
                                                        * sample_rate)
                                                        .round() as u64;
                                                    let mut samples_done = 0u64;
                                                    let audio_suite = &*(audio_suite_ptr as *const PrSDKSequenceAudioSuite);
                                                    let progress_suite = if !progress_suite_ptr.is_null() {
                                                        Some(&*(progress_suite_ptr as *const PrSDKExportProgressSuite))
                                                    } else {
                                                        None
                                                    };
                                                    const CHUNK: u64 = 4096;
                                                    while samples_done < total_audio_samples
                                                        && export_error.is_none()
                                                        && !aborted_flag
                                                    {
                                                        let to_read = CHUNK.min(total_audio_samples - samples_done) as usize;
                                                        let mut channel_buffers = vec![vec![0.0f32; to_read]; channels as usize];
                                                        let mut channel_ptrs: Vec<*mut f32> = channel_buffers.iter_mut().map(|b| b.as_mut_ptr()).collect();
                                                        if let Some(get_audio) = audio_suite.GetAudio {
                                                            let err = get_audio(audio_render_id, to_read as csSDK_uint32, channel_ptrs.as_mut_ptr(), 0);
                                                            if err != 0 {
                                                                crate::log_debug!("Audio-only GetAudio returned {}", err);
                                                                export_error = Some(PrExportReturnValue_exportReturn_InternalError as prMALError);
                                                                break;
                                                            }
                                                        }
                                                        if let Err(e) = encoder.encode_frame(None, Some(&channel_buffers)) {
                                                            crate::log_debug!("Audio-only encode error: {}", e);
                                                            export_error = Some(PrExportReturnValue_exportReturn_ErrAudioEncoderConfiguration as prMALError);
                                                            break;
                                                        }
                                                        samples_done += to_read as u64;
                                                        if let Some(suite) = progress_suite
                                                            && let Some(update_percent) = suite.UpdateProgressPercent
                                                        {
                                                            let frac = if total_audio_samples > 0 {
                                                                (samples_done as f32 / total_audio_samples as f32).clamp(0.0, 1.0)
                                                            } else {
                                                                1.0
                                                            };
                                                            if update_percent(export_rec.exporterPluginID, frac)
                                                                == PrExportReturnValue_exportReturn_Abort as prSuiteError
                                                            {
                                                                aborted_flag = true;
                                                            }
                                                        }
                                                    }
                                                    if let Err(e) = encoder.finish() {
                                                        crate::log_debug!("Audio-only finish error: {}", e);
                                                        export_error = Some(PrExportReturnValue_exportReturn_ErrAudioEncoderConfiguration as prMALError);
                                                    }
                                                }
                                                Err(e) => {
                                                    crate::log_debug!("FFmpegEncoder::new_audio_only failed: {}", e);
                                                    export_error = Some(PrExportReturnValue_exportReturn_ErrAudioEncoderConfiguration as prMALError);
                                                }
                                            }
                                        }
                                    } else {
                                        let output_path = os_string;
                                         log_debug(&format!("output_path: {}", output_path));
                                        
                                        let mut selected_vcodec: Option<&str> = None;
                                        let mut total_passes = 1;
                                        let mut stats_in_buffer = Vec::<u8>::new();
                                        let mut pass_num = 1;
                                        let mut force_single_pass = false;

                                        while pass_num <= total_passes && export_error.is_none() {
                                            // Pass 2 without statistics cannot run
                                            // (encoders reject PASS2): fall back to a
                                            // fresh single-pass encode instead.
                                            if pass_num == 2 && stats_in_buffer.is_empty() {
                                                crate::log_debug!("Export: pass 1 produced no encoder statistics; falling back to single-pass encode");
                                                total_passes = 1;
                                                pass_num = 1;
                                                force_single_pass = true;
                                            }
                                            let current_stats_in = if pass_num == 2 { Some(stats_in_buffer.as_slice()) } else { None };
                                            let mut encoder_result: Result<crate::exporter::ffmpeg::FFmpegEncoder, String> = Err("No video encoder candidates".into());

                                            if pass_num == 1 && selected_vcodec.is_none() {
                                                for &candidate in vcodec_candidates {
                                                    let cand_is_hw = candidate.contains("nvenc") || candidate.contains("amf") || candidate.contains("qsv") || candidate.contains("videotoolbox");
                                                    let cand_passes = if multipass > 0 && !cand_is_hw && encoder_supports_two_pass(candidate) { MULTIPASS_SOFTWARE_PASSES } else { MULTIPASS_HARDWARE_PASSES };
                                                    let encoder_pass = if cand_passes > 1 { pass_num } else { 0 };
                                                    let enable_audio_this_pass = audio_render_initialized && multiplexer_choice != 2 && codec_choice != 5 && codec_choice != 6 && (pass_num == cand_passes);
                                                    log_debug(&format!("Trying video encoder: {}", candidate));
                                                    match crate::exporter::ffmpeg::FFmpegEncoder::new(
                                                        &output_path,
                                                        candidate,
                                                        width,
                                                        height,
                                                        fps_num,
                                                        fps_den,
                                                        par_num,
                                                        par_den,
                                                        (target_bitrate * 1000000.0) as i64,
                                                        quality,
                                                        enable_audio_this_pass,
                                                        audio_codec,
                                                        sample_rate as i32,
                                                        channels,
                                                        encoder_bitrate_mode,
                                                        (max_bitrate * 1000000.0) as i64,
                                                        audio_bitrate,
                                                        gop_size,
                                                        profile,
                                                        level,
                                                        tier,
                                                        colorspace,
                                                        preset,
                                                        tuning,
                                                        multipass,
                                                        lookahead,
                                                        spatial_aq,
                                                        bframes,
                                                        bframe_ref,
                                                        effective_container,
                                                        film_grain,
                                                        &custom_flags,
                                                        encoder_pass,
                                                        current_stats_in,
                                                        include_alpha,
                                                        gif_max_colors,
                                                        gif_dither,
                                                        gif_loop_count,
                                                        webp_quality,
                                                        webp_lossless,
                                                        webp_loop_count,
                                                        chroma_mode,
                                                        hap_format,
                                                    ) {
                                                        Ok(enc) => {
                                                            selected_vcodec = Some(candidate);
                                                            total_passes = cand_passes;
                                                            encoder_result = Ok(enc);
                                                            break;
                                                        }
                                                        Err(e) => {
                                                            log_debug(&format!("Encoder '{}' failed: {}", candidate, e));
                                                            crate::log_debug!(
                                                                "Encoder candidate '{}' failed (pass={}, audio={}): {}",
                                                                candidate,
                                                                encoder_pass,
                                                                enable_audio_this_pass,
                                                                e
                                                            );
                                                            encoder_result = Err(e);
                                                        }
                                                    }
                                                }
                                            } else if let Some(vcodec) = selected_vcodec {
                                                encoder_result = crate::exporter::ffmpeg::FFmpegEncoder::new(
                                                    &output_path,
                                                    vcodec,
                                                    width,
                                                    height,
                                                    fps_num,
                                                    fps_den,
                                                    par_num,
                                                    par_den,
                                                    (target_bitrate * 1000000.0) as i64,
                                                    quality,
                                                    audio_render_initialized && multiplexer_choice != 2 && codec_choice != 5 && codec_choice != 6 && pass_num == total_passes,
                                                    audio_codec,
                                                    sample_rate as i32,
                                                    channels,
                                                    encoder_bitrate_mode,
                                                    (max_bitrate * 1000000.0) as i64,
                                                    audio_bitrate,
                                                    gop_size,
                                                    profile,
                                                    level,
                                                    tier,
                                                    colorspace,
                                                    preset,
                                                    tuning,
                                                    multipass,
                                                    lookahead,
                                                    spatial_aq,
                                                    bframes,
                                                    bframe_ref,
                                                    effective_container,
                                                    film_grain,
                                                    &custom_flags,
                                                    if force_single_pass { 0 } else { pass_num },
                                                    current_stats_in,
                                                    include_alpha,
                                                    gif_max_colors,
                                                    gif_dither,
                                                    gif_loop_count,
                                                    webp_quality,
                                                    webp_lossless,
                                                    webp_loop_count,
                                                    chroma_mode,
                                                    hap_format,
                                                );
                                            }

                                            match encoder_result {
                                            Ok(mut encoder) => {
                                                log_debug("FFmpegEncoder initialized successfully");
                                                // Render Loop
                                                let mut current_time = export_rec.startTime;
                                                let wants_hdr = colorspace == 1 || colorspace == 2;
                                                let pixel_format = if wants_hdr {
                                                    PrPixelFormat_PrPixelFormat_BGRA_4444_32f
                                                } else {
                                                    PrPixelFormat_PrPixelFormat_BGRA_4444_8u
                                                };
                                                // The SDK requires the requested format array to
                                                // end with BGRA_4444_8u; the host may fall back to it.
                                                let pixel_formats = [
                                                    pixel_format,
                                                    PrPixelFormat_PrPixelFormat_BGRA_4444_8u,
                                                ];
                                                let pixel_format_count = if wants_hdr { 2 } else { 1 };
                                                let mut hdr_f32_buffer: Vec<f32> = Vec::new();
                                                let mut audio_channel_buffers: Vec<Vec<f32>> = Vec::new();
                                                let mut audio_channel_ptrs: Vec<*mut f32> = Vec::new();
                                                let mut last_file_bytes: u64 = 0;
                                                let mut frame_index = 0;
                                                let mut total_audio_samples_requested = 0;
                                                let mut export_aborted = false;

                                                let total_frames = if ticks_per_frame > 0 {
                                                    ((export_rec.endTime - export_rec.startTime) as f64 / ticks_per_frame as f64).ceil() as usize
                                                } else {
                                                    1
                                                };
                                                let mut stem_encoders: Vec<crate::exporter::ffmpeg::FFmpegEncoder> = Vec::new();
                                                if split_audio_tracks && channels >= 2 && pass_num == total_passes {
                                                    let stem_ch = if channels >= 4 && channels % 2 == 0 { 2 } else { 1 };
                                                    let stem_count = (channels / stem_ch) as usize;
                                                    for idx in 0..stem_count {
                                                        let stem_path = crate::exporter::ffmpeg::stem_track_path(&output_path, idx + 1);
                                                        if let Ok(s_enc) = crate::exporter::ffmpeg::FFmpegEncoder::new_audio_only(
                                                            &stem_path,
                                                            "flac",
                                                            10,
                                                            sample_rate as i32,
                                                            stem_ch,
                                                            audio_bitrate,
                                                        ) {
                                                            stem_encoders.push(s_enc);
                                                        }
                                                    }
                                                }
                                                let start_instant = std::time::Instant::now();
                                                log_debug(&format!("Starting render loop. total_frames: {}", total_frames));

                                                let progress_suite = if !progress_suite_ptr.is_null() {
                                                    Some(&*(progress_suite_ptr as *const PrSDKExportProgressSuite))
                                                } else {
                                                    None
                                                };

                                                // Initialize progress bar immediately at 1% to force Premiere Pro UI to update and display text
                                                if let Some(suite) = progress_suite {
                                                    let init_str = "Rem: Calculating... | Size: 0.0 MB (Est: Calculating...)";
                                                    let mut progress_utf16 = [0u16; 256];
                                                    crate::str_to_utf16(init_str, progress_utf16.as_mut_ptr(), 256);
                                                    if let Some(set_str) = suite.SetProgressString {
                                                        set_str(export_rec.exporterPluginID, progress_utf16.as_mut_ptr());
                                                    }
                                                    if let Some(update_percent) = suite.UpdateProgressPercent {
                                                        let _ = update_percent(export_rec.exporterPluginID, 0.01);
                                                    }
                                                }
                                                
                                                while current_time < export_rec.endTime
                                                    && export_error.is_none()
                                                    && !export_aborted
                                                {
                                                    let mut render_params: SequenceRender_ParamsRec = core::mem::zeroed();
                                                    render_params.inRequestedPixelFormatArray = pixel_formats.as_ptr();
                                                    render_params.inRequestedPixelFormatArrayCount = pixel_format_count;
                                                    render_params.inWidth = width;
                                                    render_params.inHeight = height;
                                                    render_params.inPixelAspectRatioNumerator = par_num;
                                                    render_params.inPixelAspectRatioDenominator = par_den;
                                                    render_params.inRenderQuality = PrRenderQuality_kPrRenderQuality_High;
                                                    render_params.inDeinterlaceQuality = PrRenderQuality_kPrRenderQuality_High;
                                                    
                                                    let mut get_frame_return: SequenceRender_GetFrameReturnRec = core::mem::zeroed();
                                                    
                                                    if let Some(render_frame) = render_suite.RenderVideoFrame {
                                                        if frame_index < 5 || frame_index % 1000 == 0 {
                                                            log_debug(&format!("Rendering frame {}...", frame_index));
                                                        }
                                                        let err = render_frame(video_render_id, current_time, &mut render_params, 0, &mut get_frame_return);
                                                        if frame_index < 5 || frame_index % 1000 == 0 {
                                                            log_debug(&format!("RenderVideoFrame returned {} for frame {}", err, frame_index));
                                                        }
                                                        
                                                        if err == 0 && !get_frame_return.outFrame.is_null() {
                                                            let mut pixel_ptr: *mut c_char = core::ptr::null_mut();
                                                            if let Some(get_pixels) = ppix_suite.GetPixels {
                                                                get_pixels(get_frame_return.outFrame, PrPPixBufferAccess_PrPPixBufferAccess_ReadOnly, &mut pixel_ptr);
                                                            }
                                                            
                                                            let mut row_bytes = 0;
                                                            if let Some(get_row_bytes) = ppix_suite.GetRowBytes {
                                                                get_row_bytes(get_frame_return.outFrame, &mut row_bytes);
                                                            }

                                                            // The host may fall back to 8u even when HDR
                                                            // was requested; check what we actually got.
                                                            let mut actual_format = pixel_format;
                                                            if let Some(get_format) = ppix_suite.GetPixelFormat {
                                                                get_format(get_frame_return.outFrame, &mut actual_format);
                                                            }
                                                            
                                                            // GetRowBytes may legally return a negative
                                                            // stride; the slice below assumes top-down
                                                            // positive rows, so reject it instead of UB.
                                                            if !pixel_ptr.is_null() && row_bytes > 0 && height > 0 {
                                                                let frame_size = (row_bytes as usize) * (height as usize);
                                                                let pixel_slice = core::slice::from_raw_parts(pixel_ptr as *const u8, frame_size);
                                                                
                                                                let mut has_audio_chunk = false;
                                                                frame_index += 1;
 
                                                                // Only pull audio on the pass that actually muxes it:
                                                                // a first analysis pass would consume the renderer and
                                                                // leave the final pass with nothing (silent export).
                                                                if encoder.has_audio() {
                                                                    let expected_total_audio_samples = ((frame_index as f64 / fps) * sample_rate).round() as u64;
                                                                    let samples_to_request = expected_total_audio_samples - total_audio_samples_requested;
 
                                                                    if samples_to_request > 0 {
                                                                        let audio_suite = &*(audio_suite_ptr as *const PrSDKSequenceAudioSuite);
                                                                        let ch_count = channels.max(0) as usize;
                                                                        let req_len = samples_to_request as usize;
                                                                        if audio_channel_buffers.len() != ch_count {
                                                                            audio_channel_buffers.resize_with(ch_count, Vec::new);
                                                                        }
                                                                        audio_channel_ptrs.clear();
                                                                        for buf in audio_channel_buffers.iter_mut() {
                                                                            buf.resize(req_len, 0.0f32);
                                                                            audio_channel_ptrs.push(buf.as_mut_ptr());
                                                                        }
 
                                                                        if let Some(get_audio) = audio_suite.GetAudio {
                                                                            let err = get_audio(audio_render_id, samples_to_request as csSDK_uint32, audio_channel_ptrs.as_mut_ptr(), 0);
                                                                            if err == 0 {
                                                                                has_audio_chunk = true;
                                                                                total_audio_samples_requested += samples_to_request;
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                let audio_samples: Option<&[Vec<f32>]> = if has_audio_chunk {
                                                                    Some(audio_channel_buffers.as_slice())
                                                                } else {
                                                                    None
                                                                };
 
                                                                // If HDR was requested but the host returned 8-bit
                                                                // BGRA, expand it to float instead of
                                                                // reinterpreting bytes as f32.
                                                                let (frame_ptr, frame_len, frame_row_bytes) = if wants_hdr
                                                                    && actual_format == PrPixelFormat_PrPixelFormat_BGRA_4444_8u
                                                                    && row_bytes as usize >= (width as usize).saturating_mul(4)
                                                                {
                                                                    const INV_255: f32 = 1.0 / 255.0;
                                                                    let row_elems = (width as usize).saturating_mul(4);
                                                                    hdr_f32_buffer.resize((height as usize).saturating_mul(row_elems), 0.0);
                                                                    for row in 0..height as usize {
                                                                        let src_start = row * row_bytes as usize;
                                                                        let src = &pixel_slice[src_start..src_start + row_elems];
                                                                        let dst = &mut hdr_f32_buffer[row * row_elems..(row + 1) * row_elems];
                                                                        for (d, &s) in dst.iter_mut().zip(src) {
                                                                            *d = s as f32 * INV_255;
                                                                        }
                                                                    }
                                                                    (
                                                                        hdr_f32_buffer.as_ptr() as *const u8,
                                                                        hdr_f32_buffer.len() * std::mem::size_of::<f32>(),
                                                                        width * 16,
                                                                    )
                                                                } else {
                                                                    (pixel_slice.as_ptr(), pixel_slice.len(), row_bytes)
                                                                };
                                                                let frame_slice = core::slice::from_raw_parts(frame_ptr, frame_len);

                                                                if let Some(samples) = audio_samples
                                                                    && !stem_encoders.is_empty()
                                                                {
                                                                    let stems = crate::exporter::ffmpeg::split_audio_into_stem_tracks(samples);
                                                                    for (s_enc, stem) in stem_encoders.iter_mut().zip(stems.iter()) {
                                                                        let _ = s_enc.encode_frame(None, Some(stem));
                                                                    }
                                                                }
                                                                if let Err(e) = encoder.encode_frame(Some((frame_slice, frame_row_bytes)), audio_samples) {
                                                                    log_debug(&format!("Error during encode_frame: {}", e));
                                                                    crate::log_debug!("Export error during encode_frame: {}", e);
                                                                    export_error = Some(PrExportReturnValue_exportReturn_ErrVideoEncoder as prMALError);
                                                                }

                                                                if let Some(suite) = progress_suite {
                                                                    let pass_fraction = (frame_index as f32 / total_frames as f32).clamp(0.0, 1.0);
                                                                    let progress_val = if total_passes == 2 {
                                                                        (((pass_num - 1) as f32 + pass_fraction) / 2.0).clamp(0.0, 1.0)
                                                                    } else {
                                                                        pass_fraction
                                                                    };
                                                                    
                                                                    // Estimate file size (stat at most every 15 frames to avoid
                                                                    // hammering the filesystem in the render hot loop).
                                                                    if frame_index == 1 || frame_index % 15 == 0 || frame_index == total_frames {
                                                                        last_file_bytes = std::fs::metadata(&output_path).map(|m| m.len()).unwrap_or(last_file_bytes);
                                                                    }
                                                                    let current_bytes = last_file_bytes;
                                                                    let est_bytes = if frame_index > 0 {
                                                                        (current_bytes as f64 / frame_index as f64) * total_frames as f64
                                                                    } else {
                                                                        0.0
                                                                    } as u64;
                                                                    
                                                                    // Calculate times
                                                                    let elapsed_secs = start_instant.elapsed().as_secs_f64();
                                                                    let remaining_secs = if frame_index > 0 {
                                                                        (elapsed_secs / frame_index as f64) * total_frames.saturating_sub(frame_index) as f64
                                                                    } else {
                                                                        0.0
                                                                    };
                                                                    
                                                                    let format_duration = |secs: f64| -> String {
                                                                        let s = secs.round() as u64;
                                                                        let h = s / 3600;
                                                                        let m = (s % 3600) / 60;
                                                                        let sec = s % 60;
                                                                        if h > 0 {
                                                                            format!("{:02}:{:02}:{:02}", h, m, sec)
                                                                        } else {
                                                                            format!("{:02}:{:02}", m, sec)
                                                                        }
                                                                    };
                                                                    
                                                                    let format_size = |bytes: u64| -> String {
                                                                        let mb = bytes as f64 / (1024.0 * 1024.0);
                                                                        let gb = mb / 1024.0;
                                                                        if gb >= 1.0 {
                                                                            format!("{:.2} GB", gb)
                                                                        } else if mb >= 1.0 {
                                                                            format!("{:.1} MB", mb)
                                                                        } else {
                                                                            format!("{:.1} KB", bytes as f64 / 1024.0)
                                                                        }
                                                                    };

                                                                    let remaining_str = format_duration(remaining_secs);
                                                                    let cur_size_str = format_size(current_bytes);
                                                                    let est_size_str = format_size(est_bytes);
                                                                    
                                                                    // Avoid \n since Premiere's progress box is single-line and clips/ignores newlines
                                                                    let progress_str = if total_passes == 2 && pass_num == 1 {
                                                                        // Analysis pass writes to the null muxer: no output file
                                                                        // exists yet, so size estimates would be misleading.
                                                                        format!("Pass 1/2 | Rem: {} | Analyzing...", remaining_str)
                                                                    } else if total_passes == 2 {
                                                                        format!(
                                                                            "Pass 2/2 | Rem: {} | Size: {} (Est: {})",
                                                                            remaining_str,
                                                                            cur_size_str,
                                                                            est_size_str
                                                                        )
                                                                    } else {
                                                                        format!(
                                                                            "Rem: {} | Size: {} (Est: {})",
                                                                            remaining_str,
                                                                            cur_size_str,
                                                                            est_size_str
                                                                        )
                                                                    };
                                                                    
                                                                    let mut progress_utf16 = [0u16; 256];
                                                                    crate::str_to_utf16(&progress_str, progress_utf16.as_mut_ptr(), 256);
                                                                    
                                                                    if let Some(set_str) = suite.SetProgressString {
                                                                        set_str(export_rec.exporterPluginID, progress_utf16.as_mut_ptr());
                                                                    }
                                                                    
                                                                    if let Some(update_percent) = suite.UpdateProgressPercent {
                                                                        let pr_err = update_percent(export_rec.exporterPluginID, progress_val);
                                                                        if pr_err != 0 {
                                                                            log_debug(&format!("Progress update returned code: {}", pr_err));
                                                                            if pr_err == PrExportReturnValue_exportReturn_Abort as prSuiteError {
                                                                                log_debug("User cancelled export.");
                                                                                export_aborted = true;
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            } else {
                                                                crate::log_debug!(
                                                                    "Export error: invalid frame geometry (pixel_ptr={:?}, row_bytes={}, height={})",
                                                                    pixel_ptr,
                                                                    row_bytes,
                                                                    height
                                                                );
                                                                export_error = Some(PrExportReturnValue_exportReturn_InternalError as prMALError);
                                                            }
                                                            
                                                            if let Some(dispose) = ppix_suite.Dispose {
                                                                dispose(get_frame_return.outFrame);
                                                            }
                                                        } else {
                                                            log_debug(&format!("RenderVideoFrame failed or outFrame is null: error {}", err));
                                                            crate::log_debug!("Export error: RenderVideoFrame failed with {}", err);
                                                            export_error = Some(PrExportReturnValue_exportReturn_InternalError as prMALError);
                                                        }
                                                    } else {
                                                        crate::log_debug!("Export error: SequenceRenderSuite has no RenderVideoFrame");
                                                        export_error = Some(PrExportReturnValue_exportReturn_InternalError as prMALError);
                                                    }
                                                    if export_aborted {
                                                        break;
                                                    }
                                                    current_time += ticks_per_frame;
                                                }
                                                log_debug(&format!("Render loop finished. Total frames: {}", frame_index));
                                                for mut s_enc in stem_encoders {
                                                    let _ = s_enc.finish();
                                                }
                                                if let Err(e) = encoder.finish() {
                                                    log_debug(&format!("Error during encoder.finish: {}", e));
                                                    crate::log_debug!("Export error during finish: {}", e);
                                                    export_error = Some(PrExportReturnValue_exportReturn_ErrVideoEncoder as prMALError);
                                                } else {
                                                    log_debug("Encoder finished and trailer written successfully");
                                                    if pass_num == 1 && total_passes == 2 {
                                                        stats_in_buffer = encoder.get_stats_out();
                                                    }
                                                }
                                                
                                                if export_aborted {
                                                    aborted_flag = true;
                                                }
                                            }
                                            Err(e) => {
                                                log_debug(&format!("FFmpegEncoder::new failed: {}", e));
                                                crate::log_debug!("FFmpegEncoder::new failed: {}", e);
                                                export_error = Some(PrExportReturnValue_exportReturn_ErrVideoEncoderCreation as prMALError);
                                                break;
                                            }
                                        }
                                        
                                        if aborted_flag || export_error.is_some() {
                                            break;
                                        }
                                        pass_num += 1;
                                    } // while pass_num
                                    
                                    }
                                }
                            }
                            
                            // Always release the audio renderer, including when the
                            // output path could not be obtained.
                            if audio_render_initialized {
                                let audio_suite = &*(audio_suite_ptr as *const PrSDKSequenceAudioSuite);
                                if let Some(release_audio) = audio_suite.ReleaseAudioRenderer {
                                    release_audio(export_rec.exporterPluginID, audio_render_id);
                                }
                            }

                            if let Some(release_suite) = basic_suite.ReleaseSuite {
                                release_suite(kPrSDKExportFileSuite.as_ptr() as *const c_char, kPrSDKExportFileSuiteVersion as i32);
                                release_suite(kPrSDKPPixSuite.as_ptr() as *const c_char, kPrSDKPPixSuiteVersion as i32);
                            }
                        }
                        
                        // 4. Release Renderer
                        if video_renderer_ready
                            && let Some(release_renderer) = render_suite.ReleaseVideoRenderer {
                                release_renderer(export_rec.exporterPluginID, video_render_id);
                        }
                    }
                    
                    if let Some(release_suite) = basic_suite.ReleaseSuite {
                        release_suite(kPrSDKExportParamSuite.as_ptr() as *const c_char, kPrSDKExportParamSuiteVersion as i32);
                        release_suite(kPrSDKSequenceRenderSuite.as_ptr() as *const c_char, kPrSDKSequenceRenderSuiteVersion as i32);
                        if !audio_suite_ptr.is_null() {
                            release_suite(kPrSDKSequenceAudioSuite.as_ptr() as *const c_char, kPrSDKSequenceAudioSuiteVersion as i32);
                        }
                        if !progress_suite_ptr.is_null() {
                            release_suite(kPrSDKExportProgressSuite.as_ptr() as *const c_char, kPrSDKExportProgressSuiteVersion as i32);
                        }
                        if !info_suite_ptr.is_null() {
                            release_suite(kPrSDKExportInfoSuite.as_ptr() as *const c_char, kPrSDKExportInfoSuiteVersion as i32);
                        }
                    }
                }
            }
        }
    }
    log_debug("--- handle_export FINISHED ---");
    if aborted_flag {
        PrExportReturnValue_exportReturn_Abort as prMALError
    } else if let Some(err) = export_error {
        err
    } else {
        malNoError as prMALError
    }
}

#[cfg(test)]
mod tests {
    use super::{audio_codec_name_for, fps_rational_from_ticks, ticks_from_fps_rational, target_file_size_bitrate, TICKS_PER_SEC};

    /// Exact PrTime frame durations as Premiere's frame-rate dropdown
    /// reports them (see params.rs `add_dropdown_item_time`).
    const STANDARD_RATES: &[(i64, (i32, i32))] = &[
        (10_594_584_000, (24000, 1001)), // 23.976
        (10_584_000_000, (24, 1)),
        (10_160_640_000, (25, 1)),
        (8_475_667_200, (30000, 1001)), // 29.97
        (8_467_200_000, (30, 1)),
        (4_237_833_600, (60000, 1001)), // 59.94
        (4_233_600_000, (60, 1)),
        (2_116_800_000, (120, 1)),
        (TICKS_PER_SEC, (1, 1)),
        (1_058_400_000, (240, 1)),
    ];

    #[test]
    fn fps_rational_standard_rates() {
        // NTSC rates must stay exact (e.g. 30000/1001), not round to 30.
        for &(ticks, expected) in STANDARD_RATES {
            assert_eq!(fps_rational_from_ticks(ticks), Some(expected), "ticks {ticks}");
        }
    }

    #[test]
    fn fps_rational_roundtrips_ticks() {
        for &(ticks, _) in STANDARD_RATES {
            let (num, den) = fps_rational_from_ticks(ticks).expect("valid rate");
            assert_eq!(ticks_from_fps_rational(num, den), ticks);
        }
    }

    #[test]
    fn fps_rational_rejects_garbage() {
        // Exact garbage from the NukeAV_debug.log (Issue #4): ticks coprime to
        // TICKS_PER_SEC reduce to 254016000000/ticks, which wraps as i32 to
        // 612929536/-123182569.
        assert_eq!(fps_rational_from_ticks(8_466_752_023), None);
        assert_eq!(fps_rational_from_ticks(4_171_784_727), None);
        assert_eq!(fps_rational_from_ticks(i64::MAX), None);
        // Non-positive values (failed query, Custom sentinel).
        assert_eq!(fps_rational_from_ticks(0), None);
        assert_eq!(fps_rational_from_ticks(-1), None);
        assert_eq!(fps_rational_from_ticks(i64::MIN), None);
        // Implausible extremes.
        assert_eq!(fps_rational_from_ticks(TICKS_PER_SEC / 100_000), None);
        // The defaults are always usable.
        assert_eq!(ticks_from_fps_rational(30, 1), TICKS_PER_SEC / 30);
        assert_eq!(ticks_from_fps_rational(0, 0), TICKS_PER_SEC / 30);
    }

    #[test]
    fn audio_codec_name_mapping() {
        assert_eq!(audio_codec_name_for(0, 1), "aac");
        assert_eq!(audio_codec_name_for(1, 1), "opus");
        assert_eq!(audio_codec_name_for(2, 0), "pcm_s16le");
        assert_eq!(audio_codec_name_for(3, 0), "flac");
        // WebM always Opus regardless of choice.
        assert_eq!(audio_codec_name_for(3, 7), "opus");
        assert_eq!(audio_codec_name_for(0, 7), "opus");
    }

    #[test]
    fn target_file_size_bitrate_math() {
        // 25 MB over 60 s with 128 kbps audio:
        // (25e6*8/60/1.05 - 128000) ~= 3.04 Mbps.
        let bps = target_file_size_bitrate(25.0, 60.0, 128_000.0);
        assert!((bps - 3_046_603).abs() < 2_000, "got {bps}");
        // Floor kicks in for absurd targets.
        assert_eq!(target_file_size_bitrate(0.001, 3600.0, 128_000.0), 300_000);
        assert_eq!(target_file_size_bitrate(25.0, 0.0, 128_000.0), 300_000);
        // Larger file -> proportionally larger bitrate.
        let big = target_file_size_bitrate(50.0, 60.0, 128_000.0);
        assert!(big > bps);
    }

    #[test]
    fn chroma_and_crf0_select_expected_encoders() {
        assert_eq!(super::select_vcodec_candidates(3, 0, 1, false), &["libx264"]);
        assert_eq!(super::select_vcodec_candidates(3, 0, 2, false), &["libx264"]);
        assert_eq!(super::select_vcodec_candidates(3, 0, 3, false), &["libx264rgb"]);
        assert_eq!(super::select_vcodec_candidates(4, 0, 1, false), &["libx265"]);
        assert_eq!(super::select_vcodec_candidates(0, 0, 1, false), &["libaom-av1"]);
        assert_eq!(super::select_vcodec_candidates(3, 2, 0, true), &["libx264"]);
        assert_eq!(super::select_vcodec_candidates(4, 2, 0, true), &["libx265"]);
        assert_eq!(super::select_vcodec_candidates(0, 2, 0, true), &["libaom-av1"]);
        assert_eq!(super::select_vcodec_candidates(8, 0, 0, false), &["hap"]);
        // Standard 4:2:0 mode preserves hardware-first priority.
        assert_eq!(super::select_vcodec_candidates(3, 0, 0, false)[0], "h264_nvenc");
        assert_eq!(super::select_vcodec_candidates(0, 0, 0, false)[0], "av1_nvenc");
    }
}
