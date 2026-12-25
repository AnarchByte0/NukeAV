use std::ffi::c_void;
use std::os::raw::c_char;
use crate::*;

/// Read an int param with a fresh zeroed value struct; returns `default`
/// when the suite has no getter or the lookup fails, so stale union bytes
/// from a previous read can never leak into the result.
pub(crate) unsafe fn get_int_param(
    suite: &PrSDKExportParamSuite,
    id: csSDK_uint32,
    group: csSDK_int32,
    key: &[u8],
    default: i32,
) -> i32 {
    if let Some(get_param_value) = suite.GetParamValue {
        let mut val: exParamValues = core::mem::zeroed();
        if unsafe { get_param_value(id, group, key.as_ptr() as *const c_char, &mut val) } == 0 {
            return val.value.__bindgen_anon_1.intValue;
        }
    }
    default
}

/// Float counterpart of `get_int_param`.
pub(crate) unsafe fn get_float_param(
    suite: &PrSDKExportParamSuite,
    id: csSDK_uint32,
    group: csSDK_int32,
    key: &[u8],
    default: f64,
) -> f64 {
    if let Some(get_param_value) = suite.GetParamValue {
        let mut val: exParamValues = core::mem::zeroed();
        if unsafe { get_param_value(id, group, key.as_ptr() as *const c_char, &mut val) } == 0 {
            return val.value.__bindgen_anon_1.floatValue;
        }
    }
    default
}

/// Ticks/time counterpart of `get_int_param`.
pub(crate) unsafe fn get_time_param(
    suite: &PrSDKExportParamSuite,
    id: csSDK_uint32,
    group: csSDK_int32,
    key: &[u8],
    default: i64,
) -> i64 {
    if let Some(get_param_value) = suite.GetParamValue {
        let mut val: exParamValues = core::mem::zeroed();
        if unsafe { get_param_value(id, group, key.as_ptr() as *const c_char, &mut val) } == 0 {
            return val.value.__bindgen_anon_1.timeValue;
        }
    }
    default
}

/// Ratio counterpart of `get_int_param`.
pub(crate) unsafe fn get_ratio_param(
    suite: &PrSDKExportParamSuite,
    id: csSDK_uint32,
    group: csSDK_int32,
    key: &[u8],
    default: (i32, i32),
) -> (i32, i32) {
    if let Some(get_param_value) = suite.GetParamValue {
        let mut val: exParamValues = core::mem::zeroed();
        if unsafe { get_param_value(id, group, key.as_ptr() as *const c_char, &mut val) } == 0 {
            return (
                val.value.__bindgen_anon_1.ratioValue.numerator,
                val.value.__bindgen_anon_1.ratioValue.denominator,
            );
        }
    }
    default
}

pub unsafe fn handle_query_output_settings(std_parms: *mut exportStdParms, param1: *mut c_void) -> prMALError {
    let qs = param1 as *mut exQueryOutputSettingsRec;
    if !qs.is_null() && !std_parms.is_null() {
        let qs = &mut *qs;
        let std_parms = &*std_parms;
        
        if let Some(get_basic_suite) = std_parms.getSPBasicSuite {
            let basic_suite_ptr = get_basic_suite();
            if !basic_suite_ptr.is_null() {
                let basic_suite = &*(basic_suite_ptr as *const SPBasicSuite);
                if let Some(acquire_suite) = basic_suite.AcquireSuite {
                    let mut param_suite_ptr: *const c_void = core::ptr::null();
                    let err = acquire_suite(
                        kPrSDKExportParamSuite.as_ptr() as *const c_char,
                        kPrSDKExportParamSuiteVersion as i32,
                        &mut param_suite_ptr
                    );
                    
                    if err == 0 && !param_suite_ptr.is_null() {
                        let param_suite = &*(param_suite_ptr as *const PrSDKExportParamSuite);

                        if qs.inExportVideo != 0 {
                            qs.outVideoWidth = get_int_param(param_suite, qs.exporterPluginID, 0, ADBEVideoWidth, 0) as _;
                            qs.outVideoHeight = get_int_param(param_suite, qs.exporterPluginID, 0, ADBEVideoHeight, 0) as _;
                            qs.outVideoFrameRate = get_time_param(param_suite, qs.exporterPluginID, 0, ADBEVideoFPS, 0);
                            let (aspect_num, aspect_den) = get_ratio_param(param_suite, qs.exporterPluginID, 0, ADBEVideoAspect, (0, 0));
                            qs.outVideoAspectNum = aspect_num;
                            qs.outVideoAspectDen = aspect_den;
                            qs.outVideoFieldType = get_int_param(param_suite, qs.exporterPluginID, 0, ADBEVideoFieldType, 0) as _;
                        }

                        let mut target_bitrate = 10.0;
                        let mut audio_bitrate_choice = 1;

                        if qs.inExportAudio != 0 {
                            qs.outAudioSampleRate = get_float_param(param_suite, qs.exporterPluginID, 0, ADBEAudioRatePerSecond, 0.0);
                            qs.outAudioSampleType = PrAudioSampleType_kPrAudioSampleType_32BitFloat;
                            qs.outAudioChannelType = get_int_param(param_suite, qs.exporterPluginID, 0, ADBEAudioNumChannels, 0) as _;
                        }

                        // Always report the real bitrate: QP/CQ values are
                        // quality settings, not a bitrate in Mbps.
                        if qs.inExportVideo != 0 {
                            target_bitrate = get_float_param(param_suite, qs.exporterPluginID, qs.inMultiGroupIndex, ADBEVideoTargetBitrate, target_bitrate);
                        }
                        if qs.inExportAudio != 0 {
                            audio_bitrate_choice = get_int_param(param_suite, qs.exporterPluginID, qs.inMultiGroupIndex, ADBEAudioBitrate, audio_bitrate_choice);
                        }

                            let mut total_bitrate_bps = 0.0;
                            if qs.inExportVideo != 0 {
                                total_bitrate_bps += target_bitrate * 1_000_000.0;
                            }
                            if qs.inExportAudio != 0 {
                                let audio_bps = match audio_bitrate_choice {
                                    0 => 96000.0,
                                    1 => 128000.0,
                                    2 => 160000.0,
                                    3 => 192000.0,
                                    4 => 256000.0,
                                    5 => 320000.0,
                                    _ => 128000.0,
                                };
                                total_bitrate_bps += audio_bps;
                            }
                            // According to SDK: "return outBitratePerSecond in kbps (outBitratePerSecond = bitrate_bps / 1000)" or as SDK code shows: outputSettingsP->outBitratePerSecond = outputSettingsP->outBitratePerSecond * 8 / 1000 if it was calculated using bytes.
                            // If total_bitrate_bps is in bits per second, we just divide by 1000.0 to get kbps.
                            qs.outBitratePerSecond = (total_bitrate_bps / 1000.0) as u32;

                        if let Some(release_suite) = basic_suite.ReleaseSuite {
                            release_suite(kPrSDKExportParamSuite.as_ptr() as *const i8, kPrSDKExportParamSuiteVersion as i32);
                        }
                    }
                }
            }
        }
        
        qs.outUseMaximumRenderPrecision = 0;
        return malNoError as prMALError;
    }
    malNoError as prMALError
}

pub unsafe fn handle_query_param_summary(std_parms: *mut exportStdParms, param1: *mut c_void) -> prMALError {
    let summary_rec = param1 as *mut exParamSummaryRec;
    if summary_rec.is_null() || std_parms.is_null() {
        return malNoError as prMALError;
    }
    
    let sr = &mut *summary_rec;
    let std_p = &*std_parms;
    
    let mut width = 1920;
    let mut height = 1080;
    let mut fps_ticks: i64 = 4233600000;
    let mut sample_rate = 48000.0;
    let mut channels = 2;
    
    if let Some(get_basic_suite) = std_p.getSPBasicSuite {
        let basic_suite_ptr = get_basic_suite();
        if !basic_suite_ptr.is_null() {
            let basic_suite = &*(basic_suite_ptr as *const SPBasicSuite);
            if let Some(acquire_suite) = basic_suite.AcquireSuite {
                let mut param_suite_ptr: *const c_void = core::ptr::null();
                acquire_suite(kPrSDKExportParamSuite.as_ptr() as *const c_char, kPrSDKExportParamSuiteVersion as i32, &mut param_suite_ptr);
                if !param_suite_ptr.is_null() {
                    let param_suite = &*(param_suite_ptr as *const PrSDKExportParamSuite);
                    width = get_int_param(param_suite, sr.exporterPluginID, 0, ADBEVideoWidth, width);
                    height = get_int_param(param_suite, sr.exporterPluginID, 0, ADBEVideoHeight, height);
                    fps_ticks = get_time_param(param_suite, sr.exporterPluginID, 0, ADBEVideoFPS, fps_ticks);
                    sample_rate = get_float_param(param_suite, sr.exporterPluginID, 0, ADBEAudioRatePerSecond, sample_rate);
                    channels = get_int_param(param_suite, sr.exporterPluginID, 0, ADBEAudioNumChannels, channels) as _;
                    if let Some(release_suite) = basic_suite.ReleaseSuite {
                        release_suite(kPrSDKExportParamSuite.as_ptr() as *const i8, kPrSDKExportParamSuiteVersion as i32);
                    }
                }
            }
        }
    }
    
    // The host can report a garbage PrTime here too; never show a wrapped rate.
    let fps = match crate::exporter::export::fps_rational_from_ticks(fps_ticks) {
        Some((num, den)) => num as f64 / den as f64,
        None => 30.0,
    };
    
    if sr.exportVideo != 0 {
        let file_type = sr.privateData as usize as u32;
        let codec_name = if file_type == u32::from_be_bytes(*b"Nuk9") {
            "VP9"
        } else if file_type == u32::from_be_bytes(*b"Nuk8") {
            "VP8"
        } else if file_type == u32::from_be_bytes(*b"NukP") {
            "ProRes"
        } else if file_type == u32::from_be_bytes(*b"NukQ") {
            "HAP"
        } else if file_type == u32::from_be_bytes(*b"NukH") {
            "H.264"
        } else if file_type == u32::from_be_bytes(*b"NukV") {
            "HEVC"
        } else if file_type == u32::from_be_bytes(*b"NukS") {
            "Audio Only"
        } else {
            "AV1"
        };
        let video_str = format!("Video: {}, {}x{}, {:.2} fps", codec_name, width, height, fps);
        crate::str_to_utf16(&video_str, core::ptr::addr_of_mut!(sr.videoSummary) as *mut _, 256);
    }
    
    if sr.exportAudio != 0 {
        let ch_str = if channels == 1 { "Mono" } else if channels == 3 { "5.1" } else { "Stereo" };
        let audio_str = format!("Audio: {:.0} Hz, {}", sample_rate, ch_str);
        crate::str_to_utf16(&audio_str, core::ptr::addr_of_mut!(sr.audioSummary) as *mut _, 256);
    }
    
    malNoError as prMALError
}

pub unsafe fn handle_query_export_file_extension(std_parms: *mut exportStdParms, param1: *mut c_void) -> prMALError {
    let rec = param1 as *mut exQueryExportFileExtensionRec;
    if !rec.is_null() && !std_parms.is_null() {
        let rec = &mut *rec;
        let std_p = &*std_parms;
        
        // Fallback matches the codec's default container (see
        // params::default_container) when the param cannot be read.
        let mut container_val = if rec.fileType == u32::from_be_bytes(*b"Nuk8")
            || rec.fileType == u32::from_be_bytes(*b"Nuk9")
        {
            7 // webm
        } else if rec.fileType == u32::from_be_bytes(*b"NukP")
            || rec.fileType == u32::from_be_bytes(*b"NukQ")
        {
            4 // mov
        } else if rec.fileType == u32::from_be_bytes(*b"NukS") {
            10 // flac
        } else {
            1 // mp4
        };
        
        if let Some(get_basic_suite) = std_p.getSPBasicSuite {
            let basic_suite_ptr = get_basic_suite();
            if !basic_suite_ptr.is_null() {
                let basic_suite = &*(basic_suite_ptr as *const SPBasicSuite);
                if let Some(acquire_suite) = basic_suite.AcquireSuite {
                    let mut param_suite_ptr: *const c_void = core::ptr::null();
                    acquire_suite(kPrSDKExportParamSuite.as_ptr() as *const c_char, kPrSDKExportParamSuiteVersion as i32, &mut param_suite_ptr);
                    if !param_suite_ptr.is_null() {
                        let param_suite = &*(param_suite_ptr as *const PrSDKExportParamSuite);
                        container_val = get_int_param(param_suite, rec.exporterPluginID, 0, b"ADBEVideoContainer\0", container_val);
                        if let Some(release_suite) = basic_suite.ReleaseSuite {
                            release_suite(kPrSDKExportParamSuite.as_ptr() as *const i8, kPrSDKExportParamSuiteVersion as i32);
                        }
                    }
                }
            }
        }
        
        let file_type = rec.fileType;
        let nuka = u32::from_be_bytes(*b"NukA");
        let nuk8 = u32::from_be_bytes(*b"Nuk8");
        let nuk9 = u32::from_be_bytes(*b"Nuk9");
        
        // Match Filtered Container Choices supporting AV1/VP9:
        // 0 -> Matroska Video (.mkv)
        // 1 -> MPEG-4 (.mp4) (Regular, faststart)
        // 2 -> Hybrid MP4 (.mp4) (Fragmented empty_moov)
        // 3 -> Fragmented MP4 (.mp4)
        // 4 -> QuickTime (.mov) (Regular, faststart)
        // 5 -> Hybrid MOV (.mov) (Fragmented empty_moov)
        // 6 -> Fragmented MOV (.mov)
        let ext = match container_val {
            0 => "mkv",
            1..=3 => "mp4",
            4..=6 => "mov",
            7 => "webm",
            10 => "flac",
            11 => "opus",
            12 => "ogg",
            _ => if file_type == nuka {
                "mp4"
            } else if file_type == nuk8 || file_type == nuk9 {
                "webm"
            } else {
                "mp4"
            }
        };
        // GIF/WebP exporters always produce their own container regardless
        // of the (video-codec oriented) container dropdown value.
        let ext = if file_type == u32::from_be_bytes(*b"NukG") {
            "gif"
        } else if file_type == u32::from_be_bytes(*b"NukW") {
            "webp"
        } else {
            ext
        };
        
        crate::str_to_utf16(ext, core::ptr::addr_of_mut!(rec.outFileExtension) as *mut _, 256);
    }
    malNoError as prMALError
}

pub unsafe fn handle_query_export_color_space(std_parms: *mut exportStdParms, param1: *mut c_void) -> prMALError {
    let rec = param1 as *mut exQueryExportColorSpaceRec;
    if !rec.is_null() && !std_parms.is_null() {
        let rec = &mut *rec;
        let std_p = &*std_parms;
        
        let mut colorspace_choice = 0; // default Rec.709 8-bit
        
        if let Some(get_basic_suite) = std_p.getSPBasicSuite {
            let basic_suite_ptr = get_basic_suite();
            if !basic_suite_ptr.is_null() {
                let basic_suite = &*(basic_suite_ptr as *const SPBasicSuite);
                if let Some(acquire_suite) = basic_suite.AcquireSuite {
                    let mut param_suite_ptr: *const c_void = core::ptr::null();
                    acquire_suite(kPrSDKExportParamSuite.as_ptr() as *const c_char, kPrSDKExportParamSuiteVersion as i32, &mut param_suite_ptr);
                    if !param_suite_ptr.is_null() {
                        let param_suite = &*(param_suite_ptr as *const PrSDKExportParamSuite);
                        colorspace_choice = get_int_param(param_suite, rec.exporterPluginID, 0, b"NukeVideoColorSpace\0", colorspace_choice);
                        if let Some(release_suite) = basic_suite.ReleaseSuite {
                            release_suite(kPrSDKExportParamSuite.as_ptr() as *const i8, kPrSDKExportParamSuiteVersion as i32);
                        }
                    }
                }
            }
        }
        
        rec.outExportColorSpace.outColorSpaceType = kPrSDKColorSpaceType_SEITags as PrSDKColorSpaceType;
        
        let mut primaries = 1;
        let mut transfer = 1;
        let mut matrix = 1;
        let mut bitdepth = 8;
        
        if colorspace_choice == 1 { // Rec.2020 PQ
            primaries = 9;
            transfer = 16;
            matrix = 9;
            bitdepth = 10;
        } else if colorspace_choice == 2 { // Rec.2020 HLG
            primaries = 9;
            transfer = 18;
            matrix = 9;
            bitdepth = 10;
        }
        
        rec.outExportColorSpace.outSEICodesRec.colorPrimariesCode = primaries;
        rec.outExportColorSpace.outSEICodesRec.transferCharacteristicCode = transfer;
        rec.outExportColorSpace.outSEICodesRec.matrixEquationsCode = matrix;
        rec.outExportColorSpace.outSEICodesRec.bitDepth = bitdepth;
        rec.outExportColorSpace.outSEICodesRec.isFullRange = 0;
        rec.outExportColorSpace.outSEICodesRec.isRGB = 0;
        rec.outExportColorSpace.outSEICodesRec.isSceneReferred = 0;
    }
    malNoError as prMALError
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputSettingsError {
    IncompatibleVideoCodec,
    InvalidPixelFormat,
}

/// Pure codec/container/colorspace validation for `exSelValidateOutputSettings`.
///
/// Mirrors the combinations `ffmpeg.rs` would reject at mux time (movenc
/// bans VP8 in MP4/MOV and VP9/AV1 in QuickTime outside MP4 mode), plus the
/// alpha restrictions of this pipeline: VP8 has no alpha plane here, and
/// AV1 alpha is only offered by the libaom CPU encoder (`encoder_choice==1`).
pub(crate) fn validate_codec_container(
    file_type: u32,
    container: i32,
    colorspace: i32,
    encoder_choice: i32,
) -> Option<OutputSettingsError> {
    let nuk_a = u32::from_be_bytes(*b"NukA");
    let nuk_8 = u32::from_be_bytes(*b"Nuk8");
    let nuk_9 = u32::from_be_bytes(*b"Nuk9");
    let nuk_h = u32::from_be_bytes(*b"NukH");
    let nuk_v = u32::from_be_bytes(*b"NukV");
    let nuk_p = u32::from_be_bytes(*b"NukP");
    let nuk_s = u32::from_be_bytes(*b"NukS");
    let is_mov = matches!(container, 4..=6);
    if file_type == nuk_s {
        // Dedicated audio-only exporter: FLAC / Opus / Ogg only.
        if !matches!(container, 10..=12) {
            return Some(OutputSettingsError::IncompatibleVideoCodec);
        }
    } else if file_type == nuk_8 {
        if container != 0 && container != 7 {
            return Some(OutputSettingsError::IncompatibleVideoCodec);
        }
        // VP8 pipeline here has no alpha plane and no 10-bit formats.
        if colorspace == 3 || colorspace == 1 || colorspace == 2 {
            return Some(OutputSettingsError::InvalidPixelFormat);
        }
    } else if file_type == nuk_9 {
        if is_mov {
            return Some(OutputSettingsError::IncompatibleVideoCodec);
        }
    } else if file_type == nuk_a {
        if is_mov {
            return Some(OutputSettingsError::IncompatibleVideoCodec);
        }
        if colorspace == 3 && encoder_choice != 1 {
            return Some(OutputSettingsError::InvalidPixelFormat);
        }
    } else if file_type == nuk_p {
        // ProRes is a QuickTime codec: the MOV family only.
        // 4444 alpha (colorspace 3) is supported via yuva444p10le.
        if !is_mov {
            return Some(OutputSettingsError::IncompatibleVideoCodec);
        }
    } else if file_type == u32::from_be_bytes(*b"NukQ") {
        // HAP is a QuickTime codec (MOV family only), 8-bit RGBA/RGB0.
        if !is_mov {
            return Some(OutputSettingsError::IncompatibleVideoCodec);
        }
        if colorspace == 1 || colorspace == 2 {
            return Some(OutputSettingsError::InvalidPixelFormat);
        }
    } else if file_type == u32::from_be_bytes(*b"NukG")
        || file_type == u32::from_be_bytes(*b"NukW")
    {
        // GIF/WebP are 8-bit BGRA pipelines; HDR colorspaces would clip.
        if colorspace == 1 || colorspace == 2 {
            return Some(OutputSettingsError::InvalidPixelFormat);
        }
    } else if file_type == nuk_h || file_type == nuk_v {
        // H.264/HEVC: WebM muxer carries only VP8/VP9/AV1 video here;
        // MP4/MOV/Matroska are fine. No alpha plane in this pipeline.
        if container == 7 {
            return Some(OutputSettingsError::IncompatibleVideoCodec);
        }
        if colorspace == 3 {
            return Some(OutputSettingsError::InvalidPixelFormat);
        }
    }
    // GIF/WebP exporters force their own muxer regardless of container choice.
    None
}

/// Reject odd dimensions incompatible with the selected chroma subsampling.
/// `chroma_mode`: 0=4:2:0 (even width & height), 1=4:4:4 (any), 2=4:2:2
/// (even width only), 3=RGB (any).
pub(crate) fn validate_dimensions_for_420(
    file_type: u32,
    width: i32,
    height: i32,
    chroma_mode: i32,
    colorspace: i32,
) -> Option<OutputSettingsError> {
    if colorspace == 3 || width <= 0 || height <= 0 {
        return None;
    }
    let is_yuv_video = matches!(
        &file_type.to_be_bytes(),
        b"NukA" | b"Nuk9" | b"Nuk8" | b"NukH" | b"NukV"
    );
    if !is_yuv_video {
        return None;
    }
    match chroma_mode {
        0 if width % 2 != 0 || height % 2 != 0 => Some(OutputSettingsError::InvalidPixelFormat),
        2 if width % 2 != 0 => Some(OutputSettingsError::InvalidPixelFormat),
        _ => None,
    }
}

pub unsafe fn handle_validate_output_settings(
    std_parms: *mut exportStdParms,
    param1: *mut c_void,
) -> prMALError {
    let rec = param1 as *mut exValidateOutputSettingsRec;
    if rec.is_null() || std_parms.is_null() {
        return malNoError as prMALError;
    }
    let rec = &*rec;
    let std_parms = &*std_parms;
    let file_type = rec.fileType;
    let mut container = crate::exporter::params::default_container(file_type);
    let mut colorspace = 0;
    let mut encoder_choice = 0;
    let mut width = 0;
    let mut height = 0;
    let mut chroma_mode = 0;

    if let Some(get_basic_suite) = std_parms.getSPBasicSuite {
        let basic_suite_ptr = get_basic_suite();
        if !basic_suite_ptr.is_null() {
            let basic_suite = &*(basic_suite_ptr as *const SPBasicSuite);
            if let Some(acquire_suite) = basic_suite.AcquireSuite {
                let mut param_suite_ptr: *const c_void = core::ptr::null();
                acquire_suite(
                    kPrSDKExportParamSuite.as_ptr() as *const c_char,
                    kPrSDKExportParamSuiteVersion as i32,
                    &mut param_suite_ptr,
                );
                if !param_suite_ptr.is_null() {
                    let param_suite = &*(param_suite_ptr as *const PrSDKExportParamSuite);
                    container = get_int_param(param_suite, rec.exporterPluginID, 0, b"ADBEVideoContainer\0", container);
                    colorspace = get_int_param(param_suite, rec.exporterPluginID, 0, b"NukeVideoColorSpace\0", colorspace);
                    encoder_choice = get_int_param(param_suite, rec.exporterPluginID, 0, b"NukeAV1Encoder\0", encoder_choice);
                    width = get_int_param(param_suite, rec.exporterPluginID, 0, ADBEVideoWidth, width);
                    height = get_int_param(param_suite, rec.exporterPluginID, 0, ADBEVideoHeight, height);
                    chroma_mode = get_int_param(param_suite, rec.exporterPluginID, 0, b"NukeChromaSubsampling\0", 0);
                    if let Some(release_suite) = basic_suite.ReleaseSuite {
                        release_suite(kPrSDKExportParamSuite.as_ptr() as *const i8, kPrSDKExportParamSuiteVersion as i32);
                    }
                }
            }
        }
    }

    match validate_codec_container(file_type, container, colorspace, encoder_choice)
        .or_else(|| validate_dimensions_for_420(file_type, width, height, chroma_mode, colorspace))
    {
        Some(OutputSettingsError::IncompatibleVideoCodec) => {
            PrExportReturnValue_exportReturn_IncompatibleVideoCodec as prMALError
        }
        Some(OutputSettingsError::InvalidPixelFormat) => {
            PrExportReturnValue_exportReturn_ErrInvalidPixelFormat as prMALError
        }
        None => malNoError as prMALError,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ft(s: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*s)
    }

    #[test]
    fn vp8_only_matroska_and_webm_containers() {
        assert_eq!(validate_codec_container(ft(b"Nuk8"), 0, 0, 0), None);
        assert_eq!(validate_codec_container(ft(b"Nuk8"), 7, 0, 0), None);
        assert_eq!(
            validate_codec_container(ft(b"Nuk8"), 1, 0, 0),
            Some(OutputSettingsError::IncompatibleVideoCodec)
        );
        assert_eq!(
            validate_codec_container(ft(b"Nuk8"), 4, 0, 0),
            Some(OutputSettingsError::IncompatibleVideoCodec)
        );
    }

    #[test]
    fn vp9_and_av1_reject_mov_containers() {
        for f in [ft(b"Nuk9"), ft(b"NukA")] {
            for c in [4, 5, 6] {
                assert_eq!(
                    validate_codec_container(f, c, 0, 0),
                    Some(OutputSettingsError::IncompatibleVideoCodec)
                );
            }
            for c in [0, 1, 2, 3, 7] {
                assert_eq!(validate_codec_container(f, c, 0, 0), None);
            }
        }
    }

    #[test]
    fn h264_hevc_container_rules() {
        for f in [ft(b"NukH"), ft(b"NukV")] {
            assert_eq!(
                validate_codec_container(f, 7, 0, 0),
                Some(OutputSettingsError::IncompatibleVideoCodec)
            );
            for c in [0, 1, 2, 3, 4, 5, 6] {
                assert_eq!(validate_codec_container(f, c, 0, 0), None);
            }
            assert_eq!(
                validate_codec_container(f, 1, 3, 0),
                Some(OutputSettingsError::InvalidPixelFormat)
            );
        }
        // GIF/WebP: muxer forced by encoder, container choice irrelevant.
        assert_eq!(validate_codec_container(ft(b"NukG"), 0, 0, 0), None);
        assert_eq!(validate_codec_container(ft(b"NukW"), 7, 0, 0), None);
    }

    #[test]
    fn alpha_colorspace_restrictions() {
        // VP8: no alpha plane in this pipeline.
        assert_eq!(
            validate_codec_container(ft(b"Nuk8"), 7, 3, 0),
            Some(OutputSettingsError::InvalidPixelFormat)
        );
        // AV1: alpha only via libaom CPU encoder (choice 1).
        assert_eq!(
            validate_codec_container(ft(b"NukA"), 1, 3, 0),
            Some(OutputSettingsError::InvalidPixelFormat)
        );
        assert_eq!(validate_codec_container(ft(b"NukA"), 1, 3, 1), None);
        // VP9: libvpx supports yuva420p alpha.
        assert_eq!(validate_codec_container(ft(b"Nuk9"), 7, 3, 0), None);
        // VP8 HDR (10-bit) unsupported in this pipeline.
        assert_eq!(
            validate_codec_container(ft(b"Nuk8"), 7, 1, 0),
            Some(OutputSettingsError::InvalidPixelFormat)
        );
        // GIF/WebP HDR colorspaces clip through the 8-bit BGRA path.
        assert_eq!(
            validate_codec_container(ft(b"NukG"), 1, 2, 0),
            Some(OutputSettingsError::InvalidPixelFormat)
        );
        assert_eq!(
            validate_codec_container(ft(b"NukW"), 1, 1, 0),
            Some(OutputSettingsError::InvalidPixelFormat)
        );
    }

    #[test]
    fn prores_requires_mov_family() {
        for c in [4, 5, 6] {
            assert_eq!(validate_codec_container(ft(b"NukP"), c, 0, 0), None);
            assert_eq!(validate_codec_container(ft(b"NukP"), c, 1, 0), None);
        }
        for c in [0, 1, 2, 3, 7] {
            assert_eq!(
                validate_codec_container(ft(b"NukP"), c, 0, 0),
                Some(OutputSettingsError::IncompatibleVideoCodec)
            );
        }
        // ProRes 4444 alpha (colorspace 3) is supported via yuva444p10le.
        assert_eq!(validate_codec_container(ft(b"NukP"), 4, 3, 0), None);
    }

    #[test]
    fn hap_requires_mov_and_rejects_hdr() {
        for c in [4, 5, 6] {
            assert_eq!(validate_codec_container(ft(b"NukQ"), c, 0, 0), None);
            assert_eq!(validate_codec_container(ft(b"NukQ"), c, 3, 0), None);
            assert_eq!(
                validate_codec_container(ft(b"NukQ"), c, 1, 0),
                Some(OutputSettingsError::InvalidPixelFormat)
            );
            assert_eq!(
                validate_codec_container(ft(b"NukQ"), c, 2, 0),
                Some(OutputSettingsError::InvalidPixelFormat)
            );
        }
        for c in [0, 1, 2, 3, 7] {
            assert_eq!(
                validate_codec_container(ft(b"NukQ"), c, 0, 0),
                Some(OutputSettingsError::IncompatibleVideoCodec)
            );
        }
    }

    #[test]
    fn audio_only_container_validation() {
        for c in [10, 11, 12] {
            assert_eq!(validate_codec_container(ft(b"NukS"), c, 0, 0), None);
        }
        for c in [0, 1, 4, 7] {
            assert_eq!(
                validate_codec_container(ft(b"NukS"), c, 0, 0),
                Some(OutputSettingsError::IncompatibleVideoCodec)
            );
        }
    }

    #[test]
    fn odd_resolution_guard_for_chroma_modes() {
        for f in [ft(b"NukH"), ft(b"NukV"), ft(b"NukA"), ft(b"Nuk9"), ft(b"Nuk8")] {
            assert_eq!(validate_dimensions_for_420(f, 1920, 1080, 0, 0), None);
            assert_eq!(
                validate_dimensions_for_420(f, 1921, 1080, 0, 0),
                Some(OutputSettingsError::InvalidPixelFormat)
            );
            assert_eq!(
                validate_dimensions_for_420(f, 1920, 1081, 0, 0),
                Some(OutputSettingsError::InvalidPixelFormat)
            );
            // 4:4:4 (1) and RGB (3) allow odd dimensions.
            assert_eq!(validate_dimensions_for_420(f, 1921, 1081, 1, 0), None);
            assert_eq!(validate_dimensions_for_420(f, 1921, 1081, 3, 0), None);
            // 4:2:2 (2) requires even width only.
            assert_eq!(validate_dimensions_for_420(f, 1920, 1081, 2, 0), None);
            assert_eq!(
                validate_dimensions_for_420(f, 1921, 1080, 2, 0),
                Some(OutputSettingsError::InvalidPixelFormat)
            );
        }
        // GIF, WebP, ProRes, HAP, and Audio-Only are exempt.
        for f in [ft(b"NukG"), ft(b"NukW"), ft(b"NukP"), ft(b"NukQ"), ft(b"NukS")] {
            assert_eq!(validate_dimensions_for_420(f, 1921, 1081, 0, 0), None);
        }
    }
}
