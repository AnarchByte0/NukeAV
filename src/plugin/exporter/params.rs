use std::ffi::c_void;
use crate::*;

/// Container dropdown choices (stored value, label) offered per codec.
///
/// QuickTime (.mov) choices are omitted for AV1/VP9 because movenc rejects
/// them outside MP4 mode, and VP8 in MP4/MOV is rejected by movenc entirely
/// (VP8 only offers Matroska/WebM). Values keep the historical numbering
/// (0=mkv, 1=mp4, 2=hybrid mp4, 3=fragmented mp4, 7=webm) so saved presets
/// stay interpretable; legacy values outside the offered set are coerced
/// to `default_container` in `rebuild_dropdowns`.
pub(crate) fn container_choices(file_type: u32) -> &'static [(i32, &'static str)] {
    if file_type == u32::from_be_bytes(*b"NukS") {
        // Dedicated audio-only exporter: lossless FLAC and Opus/Ogg.
        &[
            (10, "FLAC Audio (.flac)"),
            (11, "Opus Audio (.opus)"),
            (12, "Ogg Opus (.ogg)"),
        ]
    } else if file_type == u32::from_be_bytes(*b"NukP")
        || file_type == u32::from_be_bytes(*b"NukQ")
    {
        // ProRes and HAP are QuickTime codecs: MOV family only.
        &[
            (4, "QuickTime (.mov)"),
            (5, "Hybrid MOV (.mov)"),
            (6, "Fragmented MOV (.mov)"),
        ]
    } else if file_type == u32::from_be_bytes(*b"Nuk8") {
        &[
            (0, "Matroska Video (.mkv)"),
            (7, "WebM Video (.webm)"),
        ]
    } else if file_type == u32::from_be_bytes(*b"NukH")
        || file_type == u32::from_be_bytes(*b"NukV")
        || file_type == u32::from_be_bytes(*b"NukG")
        || file_type == u32::from_be_bytes(*b"NukW")
    {
        // H.264/HEVC support MOV natively; GIF/WebP muxers are forced by
        // encoder name in ffmpeg.rs regardless of this choice.
        &[
            (0, "Matroska Video (.mkv)"),
            (1, "MPEG-4 (.mp4)"),
            (2, "Hybrid MP4 (.mp4)"),
            (3, "Fragmented MP4 (.mp4)"),
            (4, "QuickTime (.mov)"),
            (5, "Hybrid MOV (.mov)"),
            (6, "Fragmented MOV (.mov)"),
            (7, "WebM Video (.webm)"),
        ]
    } else {
        &[
            (0, "Matroska Video (.mkv)"),
            (1, "MPEG-4 (.mp4)"),
            (2, "Hybrid MP4 (.mp4)"),
            (3, "Fragmented MP4 (.mp4)"),
            (7, "WebM Video (.webm)"),
        ]
    }
}

/// Audio codec choices the selected container can actually carry. WebM
/// only accepts Vorbis/Opus, so offering AAC there made the exporter
/// silently replace the user's choice with Opus (Issue #4). GIF/WebP
/// muxers carry no audio in this pipeline.
pub(crate) fn audio_codec_choices(file_type: u32, container: i32) -> &'static [(i32, &'static str)] {
    if file_type == u32::from_be_bytes(*b"NukS") {
        match container {
            10 => &[(3, "Free Lossless Audio (FLAC)")],
            11 | 12 => &[(1, "Opus")],
            _ => &[
                (3, "Free Lossless Audio (FLAC)"),
                (1, "Opus"),
            ],
        }
    } else if file_type == u32::from_be_bytes(*b"NukG") || file_type == u32::from_be_bytes(*b"NukW") {
        &[]
    } else if container == 7 {
        &[(1, "Opus")]
    } else if matches!(container, 4..=6) {
        // QuickTime: AAC and uncompressed PCM.
        &[(0, "Advanced Audio Coding (AAC)"), (2, "Uncompressed (PCM)")]
    } else if matches!(container, 1..=3) {
        &[(0, "Advanced Audio Coding (AAC)"), (1, "Opus")]
    } else {
        // Matroska carries everything the exporter can encode.
        &[
            (0, "Advanced Audio Coding (AAC)"),
            (1, "Opus"),
            (2, "Uncompressed (PCM)"),
            (3, "Free Lossless Audio (FLAC)"),
        ]
    }
}

/// Default container value per codec, matching `startup.rs`
/// `fileTypeDefaultExtension` (AV1=mp4, VP9/VP8=webm). Regular MP4
/// (faststart) is the AV1 default because post-export XMP injection by
/// Premiere corrupts purely fragmented MP4 sample offsets.
pub(crate) fn default_container(file_type: u32) -> i32 {
    if file_type == u32::from_be_bytes(*b"NukS") {
        10 // FLAC .flac
    } else if file_type == u32::from_be_bytes(*b"NukP")
        || file_type == u32::from_be_bytes(*b"NukQ")
    {
        4 // QuickTime .mov
    } else if file_type == u32::from_be_bytes(*b"Nuk8") || file_type == u32::from_be_bytes(*b"Nuk9") {
        7
    } else {
        1
    }
}

pub unsafe fn handle_generate_default_params(std_parms: *mut exportStdParms, param1: *mut c_void) -> prMALError {
    let param_rec = param1 as *mut exGenerateDefaultParamRec;
    if !param_rec.is_null() && !std_parms.is_null() {
        let param_rec = &mut *param_rec;
        let std_parms = &mut *std_parms;
        
        if let Some(get_suite) = std_parms.getSPBasicSuite {
            let basic_suite = get_suite();
            if !basic_suite.is_null() {
                let basic_suite = &*basic_suite;
                
                if let Some(acquire_suite) = basic_suite.AcquireSuite {
                    let mut param_suite_ptr: *const core::ffi::c_void = core::ptr::null();
                    acquire_suite(
                        kPrSDKExportParamSuite.as_ptr() as *const i8,
                        kPrSDKExportParamSuiteVersion as i32,
                        &mut param_suite_ptr,
                    );
                    
                    if !param_suite_ptr.is_null() {
                        let param_suite = &*(param_suite_ptr as *const PrSDKExportParamSuite);
                        
                        if let Some(builder) = crate::utils::UIBuilder::new(param_suite, param_rec.exporterPluginID) {
                            let default_width = crate::utils::importer::get_adobe_pref_str("recent.sequence.video.frame.width")
                                .and_then(|s| s.parse::<i32>().ok())
                                .unwrap_or(1920);

                            let default_height = crate::utils::importer::get_adobe_pref_str("recent.sequence.video.frame.height")
                                .and_then(|s| s.parse::<i32>().ok())
                                .unwrap_or(1080);

                            let default_fps = crate::utils::importer::get_adobe_pref_str("recent.sequence.video.framerate")
                                .and_then(|s| s.parse::<i64>().ok())
                                .unwrap_or(4233600000);

                            // 1. Video Settings
                            builder.add_group(ADBETopParamGroup, ADBEVideoTabGroup, "Video");
                            builder.add_group(ADBEVideoTabGroup, ADBEBasicVideoGroup, "Basic Video Settings");

                            // Version banner (read-only info line)
                            {
                                let ff_ver = crate::ffmpeg_ffi::avformat_version();
                                let banner = format!(
                                    "NukeAV v{} (FFmpeg {}.{})",
                                    env!("CARGO_PKG_VERSION"),
                                    ff_ver >> 16,
                                    (ff_ver >> 8) & 0xff
                                );
                                builder.add_readonly_info(ADBEBasicVideoGroup, b"NukeVersionBanner\0", &banner);
                            }

                            // Frame Size presets using width and height as constrained value pairs
                            builder.add_int_param(ADBEBasicVideoGroup, ADBEVideoWidth, "Frame Width", default_width, 16, 8192);
                            builder.add_dropdown_item(ADBEVideoWidth, 4096, "4K (4096)");
                            builder.add_dropdown_item(ADBEVideoWidth, 3840, "UHD (3840)");
                            builder.add_dropdown_item(ADBEVideoWidth, 2560, "Quad HD (2560)");
                            builder.add_dropdown_item(ADBEVideoWidth, 1920, "Full HD (1920)");
                            builder.add_dropdown_item(ADBEVideoWidth, 1280, "HD (1280)");
                            builder.add_dropdown_item(ADBEVideoWidth, 854, "SD NTSC Wide (854)");
                            builder.add_dropdown_item(ADBEVideoWidth, 720, "SD NTSC (720)");
                            builder.add_dropdown_item(ADBEVideoWidth, -1, "Custom");

                            builder.add_int_param(ADBEBasicVideoGroup, ADBEVideoHeight, "Frame Height", default_height, 16, 8192);
                            builder.add_dropdown_item(ADBEVideoHeight, 2160, "4K / UHD (2160)");
                            builder.add_dropdown_item(ADBEVideoHeight, 1440, "Quad HD (1440)");
                            builder.add_dropdown_item(ADBEVideoHeight, 1080, "Full HD (1080)");
                            builder.add_dropdown_item(ADBEVideoHeight, 720, "HD (720)");
                            builder.add_dropdown_item(ADBEVideoHeight, 480, "SD NTSC (480)");
                            builder.add_dropdown_item(ADBEVideoHeight, -1, "Custom");
                            
                            // Frame rate
                            builder.add_time_dropdown(ADBEBasicVideoGroup, ADBEVideoFPS, "Frame Rate", default_fps); // default sequence fps
                            builder.add_dropdown_item_time(ADBEVideoFPS, 10594584000, "23.976");
                            builder.add_dropdown_item_time(ADBEVideoFPS, 10584000000, "24");
                            builder.add_dropdown_item_time(ADBEVideoFPS, 10160640000, "25");
                            builder.add_dropdown_item_time(ADBEVideoFPS, 8475667200, "29.97");
                            builder.add_dropdown_item_time(ADBEVideoFPS, 8467200000, "30");
                            builder.add_dropdown_item_time(ADBEVideoFPS, 5080320000, "50");
                            builder.add_dropdown_item_time(ADBEVideoFPS, 4237833600, "59.94");
                            builder.add_dropdown_item_time(ADBEVideoFPS, 4233600000, "60");
                            builder.add_dropdown_item_time(ADBEVideoFPS, 2822400000, "90");
                            builder.add_dropdown_item_time(ADBEVideoFPS, 2540160000, "100");
                            builder.add_dropdown_item_time(ADBEVideoFPS, 2118916800, "119.88");
                            builder.add_dropdown_item_time(ADBEVideoFPS, 2116800000, "120");
                            builder.add_dropdown_item_time(ADBEVideoFPS, 1764000000, "144");
                            builder.add_dropdown_item_time(ADBEVideoFPS, 1058400000, "240");
                            builder.add_dropdown_item_time(ADBEVideoFPS, 846720000, "300");
                            builder.add_dropdown_item_time(ADBEVideoFPS, -1, "Custom");
                            
                            // PAR presets as ratio dropdown items
                            builder.add_ratio_param(ADBEBasicVideoGroup, ADBEVideoAspect, "Pixel Aspect Ratio", 1, 1);
                            builder.add_dropdown_item_ratio(ADBEVideoAspect, 1, 1, "Square Pixels (1.0)");
                            builder.add_dropdown_item_ratio(ADBEVideoAspect, 10, 11, "D1/DV NTSC (0.9091)");
                            builder.add_dropdown_item_ratio(ADBEVideoAspect, 40, 33, "D1/DV NTSC Widescreen 16:9 (1.2121)");
                            builder.add_dropdown_item_ratio(ADBEVideoAspect, 59, 54, "D1/DV PAL (1.0940)");
                            builder.add_dropdown_item_ratio(ADBEVideoAspect, 118, 81, "D1/DV PAL Widescreen 16:9 (1.4587)");
                            builder.add_dropdown_item_ratio(ADBEVideoAspect, 2, 1, "Anamorphic 2:1 (2.0)");
                            builder.add_dropdown_item_ratio(ADBEVideoAspect, 4, 3, "HD Anamorphic 1080 (1.333)");
                            builder.add_dropdown_item_ratio(ADBEVideoAspect, 3, 2, "DVCPRO HD (1.5)");
                            builder.add_dropdown_item_ratio(ADBEVideoAspect, -1, -1, "Custom");
                            
                            // Field type (Progressive)
                            builder.add_dropdown(ADBEBasicVideoGroup, ADBEVideoFieldType, "Field Order", 0); // progressive
                            builder.add_dropdown_item(ADBEVideoFieldType, 0, "Progressive");
                            
                            // Container Format (choices/default filtered per codec)
                            let file_type = param_rec.fileType;
                            let container_id = b"ADBEVideoContainer\0";
                            builder.add_dropdown(ADBEBasicVideoGroup, container_id, "File Extension", default_container(file_type));
                            for &(value, name) in container_choices(file_type) {
                                builder.add_dropdown_item(container_id, value, name);
                            }

                            // Color Space & Bit Depth
                            let colorspace_id = b"NukeVideoColorSpace\0";
                            builder.add_dropdown(ADBEBasicVideoGroup, colorspace_id, "Color Space & Bit Depth", 0);
                            builder.add_dropdown_item(colorspace_id, 0, "Rec.709 (SDR 8-bit)");
                            builder.add_dropdown_item(colorspace_id, 1, "Rec.2020 PQ (HDR 10-bit)");
                            builder.add_dropdown_item(colorspace_id, 2, "Rec.2020 HLG (HDR 10-bit)");
                            builder.add_dropdown_item(colorspace_id, 3, "RGBA (8-bit with Alpha)");

                            // Alpha channel (VP9/VP8 WebM only; visibility
                            // toggled in update_param_visibility)
                            builder.add_bool_param(ADBEBasicVideoGroup, b"NukeIncludeAlpha\0", "Include Alpha Channel", false);

                            // Chroma Subsampling (H.264/HEVC/AV1; visibility
                            // toggled in update_param_visibility)
                            let chroma_id = b"NukeChromaSubsampling\0";
                            builder.add_dropdown(ADBEBasicVideoGroup, chroma_id, "Chroma Subsampling", 0);
                            builder.add_dropdown_item(chroma_id, 0, "4:2:0 (Standard)");
                            builder.add_dropdown_item(chroma_id, 1, "4:4:4 (Full Chroma)");
                            builder.add_dropdown_item(chroma_id, 2, "4:2:2 (Broadcast)");
                            builder.add_dropdown_item(chroma_id, 3, "RGB (x264 Full RGB)");

                            // Custom FFmpeg flags (hidden)
                            builder.add_string_param(ADBEBasicVideoGroup, b"NukeCustomFFmpegFlags\0", "Custom FFmpeg Flags", "");

                            // 2. Audio Settings
                            builder.add_group(ADBETopParamGroup, ADBEAudioTabGroup, "Audio");
                            builder.add_group(ADBEAudioTabGroup, ADBEBasicAudioGroup, "Basic Audio Settings");
                            
                            builder.add_float_dropdown(ADBEBasicAudioGroup, ADBEAudioRatePerSecond, "Sample Rate", 48000.0); // 48000 Hz
                            builder.add_dropdown_item_float(ADBEAudioRatePerSecond, 32000.0, "32000 Hz");
                            builder.add_dropdown_item_float(ADBEAudioRatePerSecond, 44100.0, "44100 Hz");
                            builder.add_dropdown_item_float(ADBEAudioRatePerSecond, 48000.0, "48000 Hz");
                            builder.add_dropdown_item_float(ADBEAudioRatePerSecond, 88200.0, "88200 Hz");
                            builder.add_dropdown_item_float(ADBEAudioRatePerSecond, 96000.0, "96000 Hz");
                            
                            // 2 = kPrAudioChannelType_Stereo, 1 = Mono, 3 = 5.1
                            builder.add_dropdown(ADBEBasicAudioGroup, ADBEAudioNumChannels, "Channels", 2); 
                            builder.add_dropdown_item(ADBEAudioNumChannels, 1, "Mono");
                            builder.add_dropdown_item(ADBEAudioNumChannels, 2, "Stereo");
                            builder.add_dropdown_item(ADBEAudioNumChannels, 3, "5.1");
                            
                            // Audio Bitrate
                            builder.add_dropdown(ADBEBasicAudioGroup, ADBEAudioBitrate, "Audio Bitrate", 1); // default 128 kbps
                            builder.add_dropdown_item(ADBEAudioBitrate, 0, "96 kbps");
                            builder.add_dropdown_item(ADBEAudioBitrate, 1, "128 kbps");
                            builder.add_dropdown_item(ADBEAudioBitrate, 2, "160 kbps");
                            builder.add_dropdown_item(ADBEAudioBitrate, 3, "192 kbps");
                            builder.add_dropdown_item(ADBEAudioBitrate, 4, "256 kbps");
                            builder.add_dropdown_item(ADBEAudioBitrate, 5, "320 kbps");
                            
                            // Audio Codec
                            let audio_codec_id = b"NukeAudioCodec\0";
                            builder.add_dropdown(ADBEBasicAudioGroup, audio_codec_id, "Audio Codec", 0);
                            builder.add_dropdown_item(audio_codec_id, 0, "Advanced Audio Coding (AAC)");
                            builder.add_dropdown_item(audio_codec_id, 1, "Opus");
                            builder.add_dropdown_item(audio_codec_id, 2, "Uncompressed (PCM)");
                            builder.add_dropdown_item(audio_codec_id, 3, "Free Lossless Audio (FLAC)");

                            // Export multi-channel audio as separate stem files alongside output
                            builder.add_bool_param(
                                ADBEBasicAudioGroup,
                                b"NukeSplitAudioTracks\0",
                                "Export Each Audio Track as Separate File",
                                false,
                            );
                            
                            // 3. OBS-like Encoder Settings Group
                            let encoder_settings_group = b"NukeBitrateGroup\0";
                            builder.add_group(ADBEVideoTabGroup, encoder_settings_group, "Encoder Settings");
                            
                            // Rate Control
                            builder.add_dropdown(encoder_settings_group, ADBEVideoBitrateEncoding, "Rate Control", 0);
                            builder.add_dropdown_item(ADBEVideoBitrateEncoding, 0, "Constant Bitrate");
                            builder.add_dropdown_item(ADBEVideoBitrateEncoding, 1, "Constant QP");
                            builder.add_dropdown_item(ADBEVideoBitrateEncoding, 2, "Variable Bitrate");
                            builder.add_dropdown_item(ADBEVideoBitrateEncoding, 3, "Variable Bitrate with Target Quality");
                            builder.add_dropdown_item(ADBEVideoBitrateEncoding, 4, "Target File Size");

                            builder.add_float_param(encoder_settings_group, ADBEVideoTargetBitrate, "Target Bitrate [Mbps]", 10.0, 0.1, 300.0);
                            builder.add_float_param(encoder_settings_group, b"NukeVideoConstantQP\0", "Constant QP (CQ / CQP Value)", 30.0, 0.0, 63.0);
                            builder.add_float_param(encoder_settings_group, b"NukeVideoTargetQuality\0", "Target Quality (CQ Value)", 30.0, 0.0, 63.0);
                            builder.add_float_param(encoder_settings_group, ADBEVideoMaxBitrate, "Max Bitrate [Mbps]", 12.0, 0.1, 300.0);

                            // Presets
                            let nuke_preset_id = b"NukePreset\0";
                            builder.add_dropdown(encoder_settings_group, nuke_preset_id, "Preset", 4); // default P5
                            builder.add_dropdown_item(nuke_preset_id, 0, "P1: Fastest (Lowest Quality)");
                            builder.add_dropdown_item(nuke_preset_id, 1, "P2: Faster");
                            builder.add_dropdown_item(nuke_preset_id, 2, "P3: Fast");
                            builder.add_dropdown_item(nuke_preset_id, 3, "P4: Medium");
                            builder.add_dropdown_item(nuke_preset_id, 4, "P5: Slow (Good Quality)");
                            builder.add_dropdown_item(nuke_preset_id, 5, "P6: Slower");
                            builder.add_dropdown_item(nuke_preset_id, 6, "P7: Slowest (Best Quality)");

                            // Tuning
                            let nuke_tuning_id = b"NukeTuning\0";
                            builder.add_dropdown(encoder_settings_group, nuke_tuning_id, "Tuning", 0);
                            builder.add_dropdown_item(nuke_tuning_id, 0, "High Quality");
                            builder.add_dropdown_item(nuke_tuning_id, 1, "Low Latency");
                            builder.add_dropdown_item(nuke_tuning_id, 2, "Ultra Low Latency");

                            // Multipass Mode
                            let nuke_multipass_id = b"NukeMultipass\0";
                            builder.add_dropdown(encoder_settings_group, nuke_multipass_id, "Multipass Mode", 0); // default Single Pass (software 2-pass renders the timeline twice)
                            builder.add_dropdown_item(nuke_multipass_id, 0, "Single Pass");
                            builder.add_dropdown_item(nuke_multipass_id, 1, "Two Passes (Quarter Resolution)");
                            builder.add_dropdown_item(nuke_multipass_id, 2, "Two Passes (Full Resolution)");

                            // Look-ahead and AQ Checkboxes
                            let lookahead_id = b"NukeLookAhead\0";
                            builder.add_bool_param(encoder_settings_group, lookahead_id, "Look-ahead", true);
                            
                            let aq_id = b"NukeAdaptiveQuant\0";
                            builder.add_bool_param(encoder_settings_group, aq_id, "Adaptive Quantisation", true);

                            // B-Frames
                            let bframes_id = b"NukeBFrames\0";
                            builder.add_int_param(encoder_settings_group, bframes_id, "B-Frames", 2, 0, 4);

                            // B-Frame as Reference
                            let bframe_ref_id = b"NukeBFrameRef\0";
                            builder.add_dropdown(encoder_settings_group, bframe_ref_id, "B-Frame as Reference", 0);
                            builder.add_dropdown_item(bframe_ref_id, 0, "Disabled");
                            builder.add_dropdown_item(bframe_ref_id, 1, "Each B-Frame");
                            builder.add_dropdown_item(bframe_ref_id, 2, "Middle B-Frame");

                            // Target File Size (rate control mode 4)
                            builder.add_float_param(encoder_settings_group, b"NukeTargetFileSizeMB\0", "Target File Size [MB]", 25.0, 1.0, 100000.0);

                            // Animated GIF (visibility: GIF exporter only)
                            builder.add_int_param(encoder_settings_group, b"NukeGifMaxColors\0", "GIF Max Colors", 256, 32, 256);
                            builder.add_dropdown(encoder_settings_group, b"NukeGifDither\0", "GIF Dither", 0);
                            builder.add_dropdown_item(b"NukeGifDither\0", 0, "Sierra 2-4A");
                            builder.add_dropdown_item(b"NukeGifDither\0", 1, "Floyd-Steinberg");
                            builder.add_dropdown_item(b"NukeGifDither\0", 2, "Bayer");
                            builder.add_dropdown_item(b"NukeGifDither\0", 3, "None");
                            builder.add_int_param(encoder_settings_group, b"NukeGifLoop\0", "GIF Loop Count (0=infinite)", 0, 0, 65535);

                            // Animated WebP (visibility: WebP exporter only)
                            builder.add_float_param(encoder_settings_group, b"NukeWebPQuality\0", "WebP Quality", 80.0, 0.0, 100.0);
                            builder.add_bool_param(encoder_settings_group, b"NukeWebPLossless\0", "WebP Lossless", false);
                            builder.add_int_param(encoder_settings_group, b"NukeWebPLoop\0", "WebP Loop Count (0=infinite)", 0, 0, 65535);

                            // 4. Codec Specific Settings (file_type declared above)
                            let nuka = u32::from_be_bytes(*b"NukA");
                            let nuk8 = u32::from_be_bytes(*b"Nuk8");
                            let nuk9 = u32::from_be_bytes(*b"Nuk9");
                            let nukp = u32::from_be_bytes(*b"NukP");
                            
                             if file_type == nuka {
                                let codec_group = b"NukeAV1EncodingGroup\0";
                                builder.add_group(ADBEVideoTabGroup, codec_group, "Encoding Settings");

                                builder.add_dropdown(codec_group, b"NukeAV1Encoder\0", "Performance", 0);
                                builder.add_dropdown_item(b"NukeAV1Encoder\0", 0, "Auto (Recommended)");
                                builder.add_dropdown_item(b"NukeAV1Encoder\0", 1, "Software Only (CPU)");
                                builder.add_dropdown_item(b"NukeAV1Encoder\0", 2, "Hardware Encoding (NVENC)");
                                builder.add_dropdown_item(b"NukeAV1Encoder\0", 3, "Hardware Encoding (AMF)");
                                builder.add_dropdown_item(b"NukeAV1Encoder\0", 4, "Hardware Encoding (QSV)");

                                builder.add_dropdown(codec_group, b"NukeAV1Profile\0", "Profile", -1);
                                builder.add_dropdown_item(b"NukeAV1Profile\0", -1, "Auto");
                                builder.add_dropdown_item(b"NukeAV1Profile\0", 0, "Main");
                                builder.add_dropdown_item(b"NukeAV1Profile\0", 1, "High");
                                builder.add_dropdown_item(b"NukeAV1Profile\0", 2, "Professional");

                                builder.add_dropdown(codec_group, b"NukeAV1Level\0", "Level", -1);
                                builder.add_dropdown_item(b"NukeAV1Level\0", -1, "Auto");
                                builder.add_dropdown_item(b"NukeAV1Level\0", 0, "5.0");
                                builder.add_dropdown_item(b"NukeAV1Level\0", 1, "5.1");
                                builder.add_dropdown_item(b"NukeAV1Level\0", 2, "5.2");
                                builder.add_dropdown_item(b"NukeAV1Level\0", 3, "6.0");

                                builder.add_dropdown(codec_group, b"NukeAV1Tier\0", "Tier", -1);
                                builder.add_dropdown_item(b"NukeAV1Tier\0", -1, "Auto");
                                builder.add_dropdown_item(b"NukeAV1Tier\0", 0, "Main");
                                builder.add_dropdown_item(b"NukeAV1Tier\0", 1, "High");

                                let adv_group = b"NukeAdvancedGroup\0";
                                builder.add_group(ADBEVideoTabGroup, adv_group, "Advanced Settings");
                                builder.add_float_param(adv_group, b"NukeAV1KeyFrame\0", "Key Frame Distance", 33.0, 1.0, 300.0);

                                let effects_tab = b"NukeEffectsTab\0";
                                let effects_group = b"NukeEffectsGroup\0";
                                builder.add_group(ADBETopParamGroup, effects_tab, "AV1 Effects");
                                builder.add_group(effects_tab, effects_group, "Effects");
                                builder.add_float_param(effects_group, b"NukeVideoFilmGrain\0", "Film Grain Synthesis", 0.0, 0.0, 50.0);
                             } else if file_type == nuk8 {
                                let codec_group = b"NukeVP8EncodingGroup\0";
                                builder.add_group(ADBEVideoTabGroup, codec_group, "Encoding Settings");
                                
                                let adv_group = b"NukeAdvancedGroup\0";
                                builder.add_group(ADBEVideoTabGroup, adv_group, "Advanced Settings");
                                builder.add_float_param(adv_group, b"NukeVP8KeyFrame\0", "Key Frame Distance", 33.0, 1.0, 300.0);
                             } else if file_type == nuk9 {
                                let codec_group = b"NukeVP9EncodingGroup\0";
                                builder.add_group(ADBEVideoTabGroup, codec_group, "Encoding Settings");

                                builder.add_dropdown(codec_group, b"NukeVP9Profile\0", "Profile", -1);
                                builder.add_dropdown_item(b"NukeVP9Profile\0", -1, "Auto");
                                builder.add_dropdown_item(b"NukeVP9Profile\0", 0, "Profile 0 (8-bit 4:2:0)");
                                builder.add_dropdown_item(b"NukeVP9Profile\0", 1, "Profile 1 (8-bit 4:2:2/4:4:4)");
                                builder.add_dropdown_item(b"NukeVP9Profile\0", 2, "Profile 2 (10/12-bit 4:2:0)");
                                builder.add_dropdown_item(b"NukeVP9Profile\0", 3, "Profile 3 (10/12-bit 4:2:2/4:4:4)");

                                let adv_group = b"NukeAdvancedGroup\0";
                                builder.add_group(ADBEVideoTabGroup, adv_group, "Advanced Settings");
                                builder.add_float_param(adv_group, b"NukeVP9KeyFrame\0", "Key Frame Distance", 33.0, 1.0, 300.0);
                             } else if file_type == nukp {
                                // Values match AV_PROFILE_PRORES_* so they
                                // can be passed to the encoder unchanged.
                                let codec_group = b"NukeProResEncodingGroup\0";
                                builder.add_group(ADBEVideoTabGroup, codec_group, "Encoding Settings");
                                builder.add_dropdown(codec_group, b"NukeProResProfile\0", "Profile", 3);
                                builder.add_dropdown_item(b"NukeProResProfile\0", 0, "422 Proxy");
                                builder.add_dropdown_item(b"NukeProResProfile\0", 1, "422 LT");
                                builder.add_dropdown_item(b"NukeProResProfile\0", 2, "422");
                                builder.add_dropdown_item(b"NukeProResProfile\0", 3, "422 HQ");
                                builder.add_dropdown_item(b"NukeProResProfile\0", 4, "4444");
                                builder.add_dropdown_item(b"NukeProResProfile\0", 5, "4444 XQ");
                             } else if file_type == u32::from_be_bytes(*b"NukQ") {
                                let codec_group = b"NukeHapEncodingGroup\0";
                                builder.add_group(ADBEVideoTabGroup, codec_group, "Encoding Settings");
                                builder.add_dropdown(codec_group, b"NukeHapFormat\0", "HAP Format", 0);
                                builder.add_dropdown_item(b"NukeHapFormat\0", 0, "HAP (DXT1)");
                                builder.add_dropdown_item(b"NukeHapFormat\0", 1, "HAP Alpha (DXT5)");
                                builder.add_dropdown_item(b"NukeHapFormat\0", 2, "HAP Q (DXT5 YCoCg)");
                             }
                            
                            // 4. Multiplexer Settings
                            let multiplexer_tab = b"ADBEExporterMultiplexerTab\0";
                            let multiplexer_group = b"ADBEExporterMultiplexerGroup\0";
                            let multiplexer_dropdown = b"ADBEExporterMultiplexerDropdown\0";

                            builder.add_group(ADBETopParamGroup, multiplexer_tab, "Multiplexer");
                            builder.add_group(multiplexer_tab, multiplexer_group, "Basic Settings");
                            
                            builder.add_dropdown(multiplexer_group, multiplexer_dropdown, "Multiplexer", 0);
                            builder.add_dropdown_item(multiplexer_dropdown, 0, "MP4");
                            builder.add_dropdown_item(multiplexer_dropdown, 1, "3GPP");
                            builder.add_dropdown_item(multiplexer_dropdown, 2, "None");

                            builder.set_params_version(1);
                        }
                        
                        if let Some(release_suite) = basic_suite.ReleaseSuite {
                            release_suite(kPrSDKExportParamSuite.as_ptr() as *const i8, kPrSDKExportParamSuiteVersion as i32);
                        }
                    }
                }
            }
        }
    }
    malNoError as prMALError
}

pub unsafe fn handle_post_process_params(std_parms: *mut exportStdParms, param1: *mut c_void) -> prMALError {
    use std::os::raw::c_char;
    let rec = param1 as *mut exPostProcessParamsRec;
    if !rec.is_null() && !std_parms.is_null() {
        let rec = &mut *rec;
        let std_parms = &*std_parms;
        
        if let Some(get_suite) = std_parms.getSPBasicSuite {
            let basic_suite = get_suite();
            if !basic_suite.is_null() {
                let basic_suite = &*basic_suite;
                if let Some(acquire_suite) = basic_suite.AcquireSuite {
                    let mut param_suite_ptr: *const core::ffi::c_void = core::ptr::null();
                    acquire_suite(
                        kPrSDKExportParamSuite.as_ptr() as *const i8,
                        kPrSDKExportParamSuiteVersion as i32,
                        &mut param_suite_ptr,
                    );
                    
                    if !param_suite_ptr.is_null() {
                        let param_suite = &*(param_suite_ptr as *const PrSDKExportParamSuite);
                        
                        let file_type = rec.fileType;
                        rebuild_dropdowns(rec.exporterPluginID, file_type, param_suite);

                        let set_name = |param_id: &[u8], name: &str| {
                            if let Some(set_param_name) = param_suite.SetParamName {
                                set_param_name(
                                    rec.exporterPluginID,
                                    0, // multiGroupIndex
                                    param_id.as_ptr() as *const c_char,
                                    crate::leak_utf16(name)
                                );
                            }
                        };
                        
                        // Set names for groups and parameters
                        set_name(ADBETopParamGroup, "Video");
                        set_name(ADBEVideoTabGroup, "Video");
                        set_name(ADBEBasicVideoGroup, "Basic Video Settings");
                        set_name(ADBEVideoWidth, "Frame Width");
                        set_name(ADBEVideoHeight, "Frame Height");
                        set_name(ADBEVideoFPS, "Frame Rate");
                        set_name(ADBEVideoAspect, "Pixel Aspect Ratio");
                        set_name(ADBEVideoFieldType, "Field Order");
                        set_name(b"ADBEVideoContainer\0", "File Extension");
                        set_name(b"NukeVideoColorSpace\0", "Color Space & Bit Depth");
                        set_name(b"NukeIncludeAlpha\0", "Include Alpha Channel");
                        set_name(b"NukeChromaSubsampling\0", "Chroma Subsampling");
                        set_name(b"NukeCustomFFmpegFlags\0", "Custom FFmpeg Flags");
                        
                        set_name(ADBEAudioTabGroup, "Audio");
                        set_name(ADBEBasicAudioGroup, "Basic Audio Settings");
                        set_name(ADBEAudioRatePerSecond, "Sample Rate");
                        set_name(ADBEAudioNumChannels, "Channels");
                        set_name(ADBEAudioBitrate, "Audio Bitrate");
                        set_name(b"NukeAudioCodec\0", "Audio Codec");
                        set_name(b"NukeSplitAudioTracks\0", "Export Each Audio Track as Separate File");
                        
                        set_name(b"NukeBitrateGroup\0", "Encoder Settings");
                        set_name(ADBEVideoBitrateEncoding, "Rate Control");
                        
                        set_name(b"ADBEExporterMultiplexerTab\0", "Multiplexer");
                        set_name(b"ADBEExporterMultiplexerGroup\0", "Basic Settings");
                        set_name(b"ADBEExporterMultiplexerDropdown\0", "Multiplexer");

                        update_param_visibility(rec.exporterPluginID, rec.fileType, param_suite);

                        set_name(b"NukePreset\0", "Preset");
                        set_name(b"NukeTuning\0", "Tuning");
                        set_name(b"NukeMultipass\0", "Multipass Mode");
                        set_name(b"NukeLookAhead\0", "Look-ahead");
                        set_name(b"NukeAdaptiveQuant\0", "Adaptive Quantisation");
                        set_name(b"NukeBFrames\0", "B-Frames");
                        set_name(b"NukeBFrameRef\0", "B-Frame as Reference");
                        
                        let nuka = u32::from_be_bytes(*b"NukA");
                        let nuk8 = u32::from_be_bytes(*b"Nuk8");
                        let nuk9 = u32::from_be_bytes(*b"Nuk9");
                        
                        if file_type == nuka {
                            set_name(b"NukeAV1EncodingGroup\0", "Encoding Settings");
                            set_name(b"NukeAV1Encoder\0", "Performance");
                            set_name(b"NukeAV1Profile\0", "Profile");
                            set_name(b"NukeAV1Level\0", "Level");
                            set_name(b"NukeAV1Tier\0", "Tier");
                            
                            set_name(b"NukeAdvancedGroup\0", "Advanced Settings");
                            set_name(b"NukeAV1KeyFrame\0", "Key Frame Distance");
                            
                            set_name(b"NukeEffectsTab\0", "AV1 Effects");
                            set_name(b"NukeEffectsGroup\0", "Effects");
                            set_name(b"NukeVideoFilmGrain\0", "Film Grain Synthesis");
                        } else if file_type == nuk8 {
                            set_name(b"NukeVP8EncodingGroup\0", "Encoding Settings");
                            set_name(b"NukeAdvancedGroup\0", "Advanced Settings");
                            set_name(b"NukeVP8KeyFrame\0", "Key Frame Distance");
                        } else if file_type == nuk9 {
                            set_name(b"NukeVP9EncodingGroup\0", "Encoding Settings");
                            set_name(b"NukeVP9Profile\0", "Profile");
                            set_name(b"NukeAdvancedGroup\0", "Advanced Settings");
                            set_name(b"NukeVP9KeyFrame\0", "Key Frame Distance");
                        } else if file_type == u32::from_be_bytes(*b"NukP") {
                            set_name(b"NukeProResEncodingGroup\0", "Encoding Settings");
                            set_name(b"NukeProResProfile\0", "Profile");
                        } else if file_type == u32::from_be_bytes(*b"NukQ") {
                            set_name(b"NukeHapEncodingGroup\0", "Encoding Settings");
                            set_name(b"NukeHapFormat\0", "HAP Format");
                        }
                        
                        if let Some(release_suite) = basic_suite.ReleaseSuite {
                            release_suite(kPrSDKExportParamSuite.as_ptr() as *const i8, kPrSDKExportParamSuiteVersion as i32);
                        }
                    }
                }
            }
        }
    }
    malNoError as prMALError
}

unsafe fn update_param_visibility(ex_id: csSDK_uint32, file_type: csSDK_uint32, param_suite: &PrSDKExportParamSuite) {
    use std::os::raw::c_char;
    let mut rc_val: exParamValues = core::mem::zeroed();
    if let Some(get_param_value) = param_suite.GetParamValue {
        get_param_value(ex_id, 0, ADBEVideoBitrateEncoding.as_ptr() as *const c_char, &mut rc_val);
    }
    let rate_control = rc_val.value.__bindgen_anon_1.intValue;

    let set_hidden = |param_id: &[u8], hidden: bool| {
        let mut val: exParamValues = core::mem::zeroed();
        if let Some(get_param_value) = param_suite.GetParamValue
            && get_param_value(ex_id, 0, param_id.as_ptr() as *const c_char, &mut val) == 0 {
                let is_hidden = val.hidden != 0;
                if is_hidden != hidden {
                    val.hidden = if hidden { 1 } else { 0 };
                    if let Some(change_param) = param_suite.ChangeParam {
                        change_param(ex_id, 0, param_id.as_ptr() as *const c_char, &val);
                    }
                }
            }
    };
    
    set_hidden(b"NukeCustomFFmpegFlags\0", true); // Always hidden in UI
    
    // rate_control: 0=CBR, 1=CQP, 2=VBR, 3=VBR-Q, 4=Target File Size
    set_hidden(ADBEVideoTargetBitrate, rate_control == 1 || rate_control == 3 || rate_control == 4);
    set_hidden(ADBEVideoMaxBitrate, rate_control == 0 || rate_control == 1 || rate_control == 4);
    set_hidden(b"NukeVideoTargetQuality\0", rate_control != 3);
    set_hidden(b"NukeVideoConstantQP\0", rate_control != 1);
    set_hidden(b"NukeTargetFileSizeMB\0", rate_control != 4);

    // GIF/WebP params only apply to their own exporters.
    let is_gif = file_type == u32::from_be_bytes(*b"NukG");
    let is_webp = file_type == u32::from_be_bytes(*b"NukW");
    set_hidden(b"NukeGifMaxColors\0", !is_gif);
    set_hidden(b"NukeGifDither\0", !is_gif);
    set_hidden(b"NukeGifLoop\0", !is_gif);
    set_hidden(b"NukeWebPQuality\0", !is_webp);
    set_hidden(b"NukeWebPLossless\0", !is_webp);
    set_hidden(b"NukeWebPLoop\0", !is_webp);
    // GIF/WebP muxers carry no audio in this pipeline.
    set_hidden(b"NukeAudioCodec\0", is_gif || is_webp);
    set_hidden(b"NukeSplitAudioTracks\0", is_gif || is_webp);

    // Alpha checkbox: VP9/VP8 WebM, ProRes 4444, and HAP Alpha.
    let container = crate::exporter::query::get_int_param(
        param_suite,
        ex_id,
        0,
        b"ADBEVideoContainer\0",
        default_container(file_type),
    );
    let is_vp8_or_vp9 = file_type == u32::from_be_bytes(*b"Nuk8")
        || file_type == u32::from_be_bytes(*b"Nuk9");
    let is_prores = file_type == u32::from_be_bytes(*b"NukP");
    let is_hap = file_type == u32::from_be_bytes(*b"NukQ");
    set_hidden(
        b"NukeIncludeAlpha\0",
        !((is_vp8_or_vp9 && container == 7) || is_prores || is_hap),
    );

    // ProRes/HAP are intra-only constant quality: no 2-pass statistics.
    set_hidden(b"NukeMultipass\0", is_prores || is_hap);

    // Chroma subsampling (4:2:0 / 4:4:4): H.264, HEVC, and AV1 only.
    let supports_chroma = file_type == u32::from_be_bytes(*b"NukH")
        || file_type == u32::from_be_bytes(*b"NukV")
        || file_type == u32::from_be_bytes(*b"NukA");
    let is_audio_only = file_type == u32::from_be_bytes(*b"NukS");
    set_hidden(b"NukeChromaSubsampling\0", !supports_chroma || is_audio_only);

    // Dedicated audio-only exporter: hide video/encoder/muxer controls while
    // keeping File Extension (ADBEVideoContainer) and Audio Codec visible.
    if is_audio_only {
        set_hidden(ADBEVideoWidth, true);
        set_hidden(ADBEVideoHeight, true);
        set_hidden(ADBEVideoFPS, true);
        set_hidden(ADBEVideoAspect, true);
        set_hidden(ADBEVideoFieldType, true);
        set_hidden(b"NukeVideoColorSpace\0", true);
        set_hidden(b"NukeIncludeAlpha\0", true);
        set_hidden(ADBEVideoBitrateEncoding, true);
        set_hidden(ADBEVideoTargetBitrate, true);
        set_hidden(ADBEVideoMaxBitrate, true);
        set_hidden(b"NukeVideoConstantQP\0", true);
        set_hidden(b"NukeVideoTargetQuality\0", true);
        set_hidden(b"NukeTargetFileSizeMB\0", true);
        set_hidden(b"NukePreset\0", true);
        set_hidden(b"NukeTuning\0", true);
        set_hidden(b"NukeMultipass\0", true);
        set_hidden(b"NukeLookAhead\0", true);
        set_hidden(b"NukeAdaptiveQuant\0", true);
        set_hidden(b"NukeBFrames\0", true);
        set_hidden(b"NukeBFrameRef\0", true);
        set_hidden(b"ADBEExporterMultiplexerDropdown\0", true);
        set_hidden(b"NukeAudioCodec\0", false);
    }
}

/// Keep the stored audio codec when the container can carry it, otherwise
/// fall back to the container's first supported codec.
fn coerce_audio_codec(choices: &[(i32, &str)], current: i32) -> i32 {
    if choices.iter().any(|&(v, _)| v == current) {
        current
    } else {
        choices.first().map(|&(v, _)| v).unwrap_or(current)
    }
}

unsafe fn rebuild_audio_codec_dropdown(
    ex_id: csSDK_uint32,
    file_type: csSDK_uint32,
    param_suite: &PrSDKExportParamSuite,
) {
    use std::os::raw::c_char;

    let audio_codec_id = b"NukeAudioCodec\0";
    let audio_container = crate::exporter::query::get_int_param(
        param_suite,
        ex_id,
        0,
        b"ADBEVideoContainer\0",
        default_container(file_type),
    );
    let audio_choices = audio_codec_choices(file_type, audio_container);

    let clear_constrained = |param_id: &[u8]| {
        if let Some(clear_values) = param_suite.ClearConstrainedValues {
            clear_values(ex_id, 0, param_id.as_ptr() as *const c_char);
        }
    };
    let add_val = |param_id: &[u8], value: i32, name: &str| {
        if let Some(add_pair) = param_suite.AddConstrainedValuePair {
            let mut val_rec: exOneParamValueRec = core::mem::zeroed();
            val_rec.__bindgen_anon_1.intValue = value;
            add_pair(
                ex_id,
                0,
                param_id.as_ptr() as *const c_char,
                &val_rec,
                crate::leak_utf16(name),
            );
        }
    };

    let choices: &[(i32, &str)] = if audio_choices.is_empty() {
        &[
            (0, "Advanced Audio Coding (AAC)"),
            (1, "Opus"),
            (2, "Uncompressed (PCM)"),
            (3, "Free Lossless Audio (FLAC)"),
        ]
    } else {
        audio_choices
    };

    // Preserve current value across rebuild.
    let mut val: exParamValues = core::mem::zeroed();
    let mut got_val = false;
    if let Some(get_param_value) = param_suite.GetParamValue
        && unsafe { get_param_value(ex_id, 0, audio_codec_id.as_ptr() as *const c_char, &mut val) } == 0
    {
        got_val = true;
    }
    clear_constrained(audio_codec_id);
    for &(v, name) in choices {
        add_val(audio_codec_id, v, name);
    }

    if !audio_choices.is_empty() {
        let current = if got_val { unsafe { val.value.__bindgen_anon_1.intValue } } else { audio_choices[0].0 };
        let coerced = coerce_audio_codec(audio_choices, current);
        let valid = coerced == current;
        if got_val {
            val.value.__bindgen_anon_1.intValue = coerced;
            if let Some(change_param) = param_suite.ChangeParam {
                unsafe { change_param(ex_id, 0, audio_codec_id.as_ptr() as *const c_char, &val) };
            }
        } else if !valid {
            let mut new_val: exParamValues = core::mem::zeroed();
            new_val.value.__bindgen_anon_1.intValue = coerced;
            if let Some(change_param) = param_suite.ChangeParam {
                unsafe { change_param(ex_id, 0, audio_codec_id.as_ptr() as *const c_char, &new_val) };
            }
        }
        if !valid {
            crate::log_debug!(
                "Coerced NukeAudioCodec {} -> {} for file_type=0x{:08x} container={}",
                current,
                coerced,
                file_type,
                audio_container
            );
        }
    } else if got_val {
        // GIF/WebP: keep stored value as-is.
        if let Some(change_param) = param_suite.ChangeParam {
            unsafe { change_param(ex_id, 0, audio_codec_id.as_ptr() as *const c_char, &val) };
        }
    }
}

unsafe fn rebuild_dropdowns(ex_id: csSDK_uint32, file_type: csSDK_uint32, param_suite: &PrSDKExportParamSuite) {
    use std::os::raw::c_char;

    let clear_constrained = |param_id: &[u8]| {
        if let Some(clear_values) = param_suite.ClearConstrainedValues {
            clear_values(ex_id, 0, param_id.as_ptr() as *const c_char);
        }
    };

    let add_val = |param_id: &[u8], value: i32, name: &str| {
        if let Some(add_pair) = param_suite.AddConstrainedValuePair {
            let mut val_rec: exOneParamValueRec = core::mem::zeroed();
            val_rec.__bindgen_anon_1.intValue = value;
            add_pair(
                ex_id,
                0,
                param_id.as_ptr() as *const c_char,
                &val_rec,
                crate::leak_utf16(name),
            );
        }
    };

    let add_val_float = |param_id: &[u8], value: f64, name: &str| {
        if let Some(add_pair) = param_suite.AddConstrainedValuePair {
            let mut val_rec: exOneParamValueRec = core::mem::zeroed();
            val_rec.__bindgen_anon_1.floatValue = value;
            add_pair(
                ex_id,
                0,
                param_id.as_ptr() as *const c_char,
                &val_rec,
                crate::leak_utf16(name),
            );
        }
    };

    let add_val_time = |param_id: &[u8], value: i64, name: &str| {
        if let Some(add_pair) = param_suite.AddConstrainedValuePair {
            let mut val_rec: exOneParamValueRec = core::mem::zeroed();
            val_rec.__bindgen_anon_1.timeValue = value;
            add_pair(
                ex_id,
                0,
                param_id.as_ptr() as *const c_char,
                &val_rec,
                crate::leak_utf16(name),
            );
        }
    };

    let add_val_ratio = |param_id: &[u8], num: i32, den: i32, name: &str| {
        if let Some(add_pair) = param_suite.AddConstrainedValuePair {
            let mut val_rec: exOneParamValueRec = core::mem::zeroed();
            val_rec.__bindgen_anon_1.ratioValue.numerator = num;
            val_rec.__bindgen_anon_1.ratioValue.denominator = den;
            add_pair(
                ex_id,
                0,
                param_id.as_ptr() as *const c_char,
                &val_rec,
                crate::leak_utf16(name),
            );
        }
    };

    let rebuild_int_dropdown = |param_id: &[u8], items: &[(i32, &str)]| {
        let mut val: exParamValues = core::mem::zeroed();
        let mut got_val = false;
        if let Some(get_param_value) = param_suite.GetParamValue {
            let res = unsafe { get_param_value(ex_id, 0, param_id.as_ptr() as *const c_char, &mut val) };
            if res == 0 {
                got_val = true;
            }
            if param_id == ADBEVideoBitrateEncoding {
                let cur_val = val.value.__bindgen_anon_1.intValue;
                crate::log_debug!("rebuild_int_dropdown: ADBEVideoBitrateEncoding current value = {}, get_res = {}", cur_val, res);
            }
        }
        clear_constrained(param_id);
        for &(v, name) in items {
            add_val(param_id, v, name);
        }
        if got_val
            && let Some(change_param) = param_suite.ChangeParam {
                if param_id == ADBEVideoBitrateEncoding {
                    let cur_val = val.value.__bindgen_anon_1.intValue;
                    crate::log_debug!("rebuild_int_dropdown: restoring ADBEVideoBitrateEncoding to {}", cur_val);
                }
                unsafe { change_param(ex_id, 0, param_id.as_ptr() as *const c_char, &val) };
            }
    };

    let rebuild_float_dropdown = |param_id: &[u8], items: &[(f64, &str)]| {
        let mut val: exParamValues = core::mem::zeroed();
        let mut got_val = false;
        if let Some(get_param_value) = param_suite.GetParamValue
            && unsafe { get_param_value(ex_id, 0, param_id.as_ptr() as *const c_char, &mut val) } == 0 {
                got_val = true;
            }
        clear_constrained(param_id);
        for &(v, name) in items {
            add_val_float(param_id, v, name);
        }
        if got_val
            && let Some(change_param) = param_suite.ChangeParam {
                unsafe { change_param(ex_id, 0, param_id.as_ptr() as *const c_char, &val) };
            }
    };

    let rebuild_time_dropdown = |param_id: &[u8], items: &[(i64, &str)]| {
        let mut val: exParamValues = core::mem::zeroed();
        let mut got_val = false;
        if let Some(get_param_value) = param_suite.GetParamValue
            && unsafe { get_param_value(ex_id, 0, param_id.as_ptr() as *const c_char, &mut val) } == 0 {
                got_val = true;
            }
        clear_constrained(param_id);
        for &(v, name) in items {
            add_val_time(param_id, v, name);
        }
        if got_val
            && let Some(change_param) = param_suite.ChangeParam {
                unsafe { change_param(ex_id, 0, param_id.as_ptr() as *const c_char, &val) };
            }
    };

    let rebuild_ratio_dropdown = |param_id: &[u8], items: &[(i32, i32, &str)]| {
        let mut val: exParamValues = core::mem::zeroed();
        let mut got_val = false;
        if let Some(get_param_value) = param_suite.GetParamValue
            && unsafe { get_param_value(ex_id, 0, param_id.as_ptr() as *const c_char, &mut val) } == 0 {
                got_val = true;
            }
        clear_constrained(param_id);
        for &(num, den, name) in items {
            add_val_ratio(param_id, num, den, name);
        }
        if got_val
            && let Some(change_param) = param_suite.ChangeParam {
                unsafe { change_param(ex_id, 0, param_id.as_ptr() as *const c_char, &val) };
            }
    };

    // Width
    rebuild_int_dropdown(ADBEVideoWidth, &[
        (4096, "4K (4096)"),
        (3840, "UHD (3840)"),
        (2560, "Quad HD (2560)"),
        (1920, "Full HD (1920)"),
        (1280, "HD (1280)"),
        (854, "SD NTSC Wide (854)"),
        (720, "SD NTSC (720)"),
        (-1, "Custom"),
    ]);

    // Height
    rebuild_int_dropdown(ADBEVideoHeight, &[
        (2160, "4K / UHD (2160)"),
        (1440, "Quad HD (1440)"),
        (1080, "Full HD (1080)"),
        (720, "HD (720)"),
        (480, "SD NTSC (480)"),
        (-1, "Custom"),
    ]);

    // Frame Rate
    rebuild_time_dropdown(ADBEVideoFPS, &[
        (10594584000, "23.976"),
        (10584000000, "24"),
        (10160640000, "25"),
        (8475667200, "29.97"),
        (8467200000, "30"),
        (5080320000, "50"),
        (4237833600, "59.94"),
        (4233600000, "60"),
        (2822400000, "90"),
        (2540160000, "100"),
        (2118916800, "119.88"),
        (2116800000, "120"),
        (1764000000, "144"),
        (1058400000, "240"),
        (846720000, "300"),
        (-1, "Custom"),
    ]);

    // Aspect
    rebuild_ratio_dropdown(ADBEVideoAspect, &[
        (1, 1, "Square Pixels (1.0)"),
        (10, 11, "D1/DV NTSC (0.9091)"),
        (40, 33, "D1/DV NTSC Widescreen 16:9 (1.2121)"),
        (59, 54, "D1/DV PAL (1.0940)"),
        (118, 81, "D1/DV PAL Widescreen 16:9 (1.4587)"),
        (2, 1, "Anamorphic 2:1 (2.0)"),
        (4, 3, "HD Anamorphic 1080 (1.333)"),
        (3, 2, "DVCPRO HD (1.5)"),
        (-1, -1, "Custom"),
    ]);

    // Field Type
    rebuild_int_dropdown(ADBEVideoFieldType, &[(0, "Progressive")]);

    // Container File Extension (filtered per codec; legacy preset values
    // outside the offered set are coerced to the codec default below)
    let container_id = b"ADBEVideoContainer\0";
    rebuild_int_dropdown(container_id, container_choices(file_type));
    if let Some(get_param_value) = param_suite.GetParamValue {
        let mut val: exParamValues = core::mem::zeroed();
        if unsafe { get_param_value(ex_id, 0, container_id.as_ptr() as *const c_char, &mut val) } == 0
            && !container_choices(file_type)
                .iter()
                .any(|&(v, _)| v == val.value.__bindgen_anon_1.intValue)
        {
            val.value.__bindgen_anon_1.intValue = default_container(file_type);
            if let Some(change_param) = param_suite.ChangeParam {
                unsafe { change_param(ex_id, 0, container_id.as_ptr() as *const c_char, &val) };
            }
        }
    }

    // Color Space
    let colorspace_id = b"NukeVideoColorSpace\0";
    rebuild_int_dropdown(colorspace_id, &[
        (0, "Rec.709 (SDR 8-bit)"),
        (1, "Rec.2020 PQ (HDR 10-bit)"),
        (2, "Rec.2020 HLG (HDR 10-bit)"),
        (3, "RGBA (8-bit with Alpha)"),
    ]);

    // Chroma Subsampling
    rebuild_int_dropdown(b"NukeChromaSubsampling\0", &[
        (0, "4:2:0 (Standard)"),
        (1, "4:4:4 (Full Chroma)"),
        (2, "4:2:2 (Broadcast)"),
        (3, "RGB (x264 Full RGB)"),
    ]);

    // Audio Rate Per Second
    rebuild_float_dropdown(ADBEAudioRatePerSecond, &[
        (32000.0, "32000 Hz"),
        (44100.0, "44100 Hz"),
        (48000.0, "48000 Hz"),
        (88200.0, "88200 Hz"),
        (96000.0, "96000 Hz"),
    ]);

    // Audio Channels
    rebuild_int_dropdown(ADBEAudioNumChannels, &[
        (1, "Mono"),
        (2, "Stereo"),
        (3, "5.1"),
    ]);

    // Audio Bitrate
    rebuild_int_dropdown(ADBEAudioBitrate, &[
        (0, "96 kbps"),
        (1, "128 kbps"),
        (2, "160 kbps"),
        (3, "192 kbps"),
        (4, "256 kbps"),
        (5, "320 kbps"),
    ]);

    rebuild_audio_codec_dropdown(ex_id, file_type, param_suite);

    // GIF Dither
    rebuild_int_dropdown(b"NukeGifDither\0", &[
        (0, "Sierra 2-4A"),
        (1, "Floyd-Steinberg"),
        (2, "Bayer"),
        (3, "None"),
    ]);

    // Rate Control
    rebuild_int_dropdown(ADBEVideoBitrateEncoding, &[
        (0, "Constant Bitrate"),
        (1, "Constant QP"),
        (2, "Variable Bitrate"),
        (3, "Variable Bitrate with Target Quality"),
        (4, "Target File Size"),
    ]);

    // Presets
    let nuke_preset_id = b"NukePreset\0";
    rebuild_int_dropdown(nuke_preset_id, &[
        (0, "P1: Fastest (Lowest Quality)"),
        (1, "P2: Faster"),
        (2, "P3: Fast"),
        (3, "P4: Medium"),
        (4, "P5: Slow (Good Quality)"),
        (5, "P6: Slower"),
        (6, "P7: Slowest (Best Quality)"),
    ]);

    // Tuning
    let nuke_tuning_id = b"NukeTuning\0";
    rebuild_int_dropdown(nuke_tuning_id, &[
        (0, "High Quality"),
        (1, "Low Latency"),
        (2, "Ultra Low Latency"),
    ]);

    // Multipass Mode
    let nuke_multipass_id = b"NukeMultipass\0";
    rebuild_int_dropdown(nuke_multipass_id, &[
        (0, "Single Pass"),
        (1, "Two Passes (Quarter Resolution)"),
        (2, "Two Passes (Full Resolution)"),
    ]);

    // B-Frame Ref
    let bframe_ref_id = b"NukeBFrameRef\0";
    rebuild_int_dropdown(bframe_ref_id, &[
        (0, "Disabled"),
        (1, "Each B-Frame"),
        (2, "Middle B-Frame"),
    ]);

    // Exporter Multiplexer
    let multiplexer_dropdown = b"ADBEExporterMultiplexerDropdown\0";
    rebuild_int_dropdown(multiplexer_dropdown, &[
        (0, "MP4"),
        (1, "3GPP"),
        (2, "None"),
    ]);

    let nuka = u32::from_be_bytes(*b"NukA");
    let nuk9 = u32::from_be_bytes(*b"Nuk9");
    let nukp = u32::from_be_bytes(*b"NukP");

    if file_type == nuka {
        let encoder_id = b"NukeAV1Encoder\0";
        rebuild_int_dropdown(encoder_id, &[
            (0, "Auto (Recommended)"),
            (1, "Software Only (CPU)"),
            (2, "Hardware Encoding (NVENC)"),
            (3, "Hardware Encoding (AMF)"),
            (4, "Hardware Encoding (QSV)"),
        ]);

        let profile_id = b"NukeAV1Profile\0";
        rebuild_int_dropdown(profile_id, &[
            (-1, "Auto"),
            (0, "Main"),
            (1, "High"),
            (2, "Professional"),
        ]);

        let level_id = b"NukeAV1Level\0";
        rebuild_int_dropdown(level_id, &[
            (-1, "Auto"),
            (0, "5.0"),
            (1, "5.1"),
            (2, "5.2"),
            (3, "6.0"),
        ]);

        let tier_id = b"NukeAV1Tier\0";
        rebuild_int_dropdown(tier_id, &[
            (-1, "Auto"),
            (0, "Main"),
            (1, "High"),
        ]);
    } else if file_type == nuk9 {
        let profile_id = b"NukeVP9Profile\0";
        rebuild_int_dropdown(profile_id, &[
            (-1, "Auto"),
            (0, "Profile 0 (8-bit 4:2:0)"),
            (1, "Profile 1 (8-bit 4:2:2/4:4:4)"),
            (2, "Profile 2 (10/12-bit 4:2:0)"),
            (3, "Profile 3 (10/12-bit 4:2:2/4:4:4)"),
        ]);
    } else if file_type == nukp {
        rebuild_int_dropdown(b"NukeProResProfile\0", &[
            (0, "422 Proxy"),
            (1, "422 LT"),
            (2, "422"),
            (3, "422 HQ"),
            (4, "4444"),
            (5, "4444 XQ"),
        ]);
    } else if file_type == u32::from_be_bytes(*b"NukQ") {
        rebuild_int_dropdown(b"NukeHapFormat\0", &[
            (0, "HAP (DXT1)"),
            (1, "HAP Alpha (DXT5)"),
            (2, "HAP Q (DXT5 YCoCg)"),
        ]);
    }
}

pub unsafe fn handle_validate_param_changed(_std_parms: *mut exportStdParms, param1: *mut c_void) -> prMALError {
    let rec = param1 as *mut exParamChangedRec;
    if !rec.is_null() {
        let rec = &mut *rec;
        rec.rebuildAllParams = 1;
        
        let std_parms = _std_parms;
        if !std_parms.is_null()
            && let Some(get_basic_suite) = (*std_parms).getSPBasicSuite {
                let basic_suite_ptr = get_basic_suite();
                if !basic_suite_ptr.is_null() {
                    let basic_suite = &*(basic_suite_ptr as *const SPBasicSuite);
                    if let Some(acquire_suite) = basic_suite.AcquireSuite {
                        let mut param_suite_ptr: *const c_void = core::ptr::null();
                        let err = acquire_suite(
                            kPrSDKExportParamSuite.as_ptr() as *const i8,
                            kPrSDKExportParamSuiteVersion as i32,
                            &mut param_suite_ptr
                        );
                        
                        if err == 0 && !param_suite_ptr.is_null() {
                            let param_suite = &*(param_suite_ptr as *const PrSDKExportParamSuite);
                            // Rebuild audio codec dropdown when container changes (e.g. WebM -> MKV/MP4)
                            // so the UI immediately shows codecs valid for the selected container.
                            rebuild_audio_codec_dropdown(rec.exporterPluginID, rec.fileType, param_suite);
                            update_param_visibility(rec.exporterPluginID, rec.fileType, param_suite);
                            if let Some(release_suite) = basic_suite.ReleaseSuite {
                                release_suite(kPrSDKExportParamSuite.as_ptr() as *const i8, kPrSDKExportParamSuiteVersion as i32);
                            }
                        }
                    }
                }
            }
    }
    malNoError as prMALError
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ft(s: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*s)
    }

    #[test]
    fn container_defaults_per_codec() {
        assert_eq!(default_container(ft(b"NukA")), 1);
        assert_eq!(default_container(ft(b"Nuk9")), 7);
        assert_eq!(default_container(ft(b"Nuk8")), 7);
        // ProRes is a QuickTime codec.
        assert_eq!(default_container(ft(b"NukP")), 4);
    }

    #[test]
    fn container_choices_filtered_per_codec() {
        let vp8: Vec<i32> = container_choices(ft(b"Nuk8")).iter().map(|(v, _)| *v).collect();
        assert_eq!(vp8, vec![0, 7]);

        for f in [ft(b"NukA"), ft(b"Nuk9")] {
            let choices: Vec<i32> = container_choices(f).iter().map(|(v, _)| *v).collect();
            assert_eq!(choices, vec![0, 1, 2, 3, 7]);
            // Default must always be among the offered choices.
            assert!(choices.contains(&default_container(f)));
        }

        for f in [ft(b"NukH"), ft(b"NukV"), ft(b"NukG"), ft(b"NukW")] {
            let choices: Vec<i32> = container_choices(f).iter().map(|(v, _)| *v).collect();
            assert_eq!(choices, vec![0, 1, 2, 3, 4, 5, 6, 7]);
            assert!(choices.contains(&default_container(f)));
        }
        assert!(container_choices(ft(b"Nuk8"))
            .iter()
            .any(|(v, _)| *v == default_container(ft(b"Nuk8"))));

        // ProRes offers only the MOV family.
        let prores: Vec<i32> = container_choices(ft(b"NukP")).iter().map(|(v, _)| *v).collect();
        assert_eq!(prores, vec![4, 5, 6]);
        assert!(prores.contains(&default_container(ft(b"NukP"))));
    }

    #[test]
    fn audio_codec_choices_follow_container() {
        // GIF/WebP carry no audio.
        assert!(audio_codec_choices(ft(b"NukG"), 1).is_empty());
        assert!(audio_codec_choices(ft(b"NukW"), 7).is_empty());
        // WebM: Opus only (AAC used to be silently replaced at export).
        let webm: Vec<i32> = audio_codec_choices(ft(b"Nuk9"), 7).iter().map(|(v, _)| *v).collect();
        assert_eq!(webm, vec![1]);
        // MP4: AAC/Opus; MOV: AAC/PCM; Matroska: everything.
        let mp4: Vec<i32> = audio_codec_choices(ft(b"NukA"), 1).iter().map(|(v, _)| *v).collect();
        assert_eq!(mp4, vec![0, 1]);
        let mov: Vec<i32> = audio_codec_choices(ft(b"NukP"), 4).iter().map(|(v, _)| *v).collect();
        assert_eq!(mov, vec![0, 2]);
        let mkv: Vec<i32> = audio_codec_choices(ft(b"NukA"), 0).iter().map(|(v, _)| *v).collect();
        assert_eq!(mkv, vec![0, 1, 2, 3]);
    }

    #[test]
    fn audio_codec_switch_coerces_only_when_invalid() {
        let mkv = audio_codec_choices(ft(b"Nuk9"), 0); // AAC, Opus, PCM, FLAC
        assert_eq!(coerce_audio_codec(mkv, 1), 1, "Opus is valid in MKV");
        assert_eq!(coerce_audio_codec(mkv, 0), 0, "AAC is valid in MKV");

        let webm = audio_codec_choices(ft(b"Nuk9"), 7);
        assert_eq!(webm, &[(1, "Opus")]);
        // Switching WebM -> MKV keeps Opus (still valid)...
        assert_eq!(coerce_audio_codec(mkv, coerce_audio_codec(webm, 1)), 1);
        // ...but a value the container cannot carry falls back to its first.
        assert_eq!(coerce_audio_codec(webm, 0), 1);
        assert_eq!(coerce_audio_codec(&[], 2), 2);

        let mp4 = audio_codec_choices(ft(b"NukA"), 1);
        assert_eq!(coerce_audio_codec(mp4, 3), mp4[0].0, "FLAC is not valid in MP4");
        assert_eq!(coerce_audio_codec(mp4, 1), 1, "Opus is valid in MP4");
    }

    #[test]
    fn audio_only_container_and_codec_choices() {
        let nuk_s = ft(b"NukS");
        assert_eq!(default_container(nuk_s), 10);
        let containers: Vec<i32> = container_choices(nuk_s).iter().map(|(v, _)| *v).collect();
        assert_eq!(containers, vec![10, 11, 12]);
        assert_eq!(
            audio_codec_choices(nuk_s, 10).iter().map(|(v, _)| *v).collect::<Vec<_>>(),
            vec![3]
        );
        assert_eq!(
            audio_codec_choices(nuk_s, 11).iter().map(|(v, _)| *v).collect::<Vec<_>>(),
            vec![1]
        );
        assert_eq!(
            audio_codec_choices(nuk_s, 12).iter().map(|(v, _)| *v).collect::<Vec<_>>(),
            vec![1]
        );
    }

    #[test]
    fn hap_container_and_audio_codec_choices() {
        let nuk_q = ft(b"NukQ");
        assert_eq!(default_container(nuk_q), 4);
        let containers: Vec<i32> = container_choices(nuk_q).iter().map(|(v, _)| *v).collect();
        assert_eq!(containers, vec![4, 5, 6]);
        let mov_audio: Vec<i32> = audio_codec_choices(nuk_q, 4).iter().map(|(v, _)| *v).collect();
        assert_eq!(mov_audio, vec![0, 2]);
    }
}

