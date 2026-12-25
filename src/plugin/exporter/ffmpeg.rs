use crate::ffmpeg_ffi::*;
use std::ffi::{c_void, CString};
use std::os::raw::{c_char, c_int};
use std::ptr;
use std::sync::Once;

static FFMPEG_LOG_ONCE: Once = Once::new();

/// Forward FFmpeg warnings/errors (level <= AV_LOG_WARNING) into the plugin
/// log. Without this, movenc/encoder warnings are discarded inside Premiere,
/// which is how the fragmented-MP4 export failures went unnoticed.
// bindgen's `va_list` alias is a pointer on Windows/MSVC and aarch64, but
// an array type on SysV x86_64 (macOS/Linux), while the actual FFmpeg
// function signatures decay it to a pointer there. Match the signature
// parameter type per platform instead of naming the alias directly.
#[cfg(any(windows, target_arch = "aarch64", ffmpeg_fallback_bindings))]
type FfmpegVaList = va_list;
#[cfg(all(
    not(windows),
    not(target_arch = "aarch64"),
    not(ffmpeg_fallback_bindings)
))]
type FfmpegVaList = *mut __va_list_tag;

unsafe extern "C" fn ffmpeg_log_callback(
    ptr: *mut c_void,
    level: c_int,
    fmt: *const c_char,
    vl: FfmpegVaList,
) {
    // Invoked from arbitrary FFmpeg threads: never let a panic escape
    // across the C boundary (would abort the host process).
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        ffmpeg_log_callback_inner(ptr, level, fmt, vl)
    }));
}

unsafe fn ffmpeg_log_callback_inner(
    ptr: *mut c_void,
    level: c_int,
    fmt: *const c_char,
    vl: FfmpegVaList,
) {
    if level > AV_LOG_WARNING as c_int {
        return;
    }
    use std::sync::atomic::{AtomicI32, Ordering};
    static PRINT_PREFIX: AtomicI32 = AtomicI32::new(1);
    let mut buf = [0u8; 2048];
    let mut print_prefix = PRINT_PREFIX.load(Ordering::Relaxed);
    let n = av_log_format_line2(
        ptr,
        level,
        fmt,
        vl,
        buf.as_mut_ptr() as *mut c_char,
        buf.len() as c_int,
        &mut print_prefix,
    );
    PRINT_PREFIX.store(print_prefix, Ordering::Relaxed);
    if n < 0 {
        return;
    }
    let msg = std::ffi::CStr::from_ptr(buf.as_ptr() as *const c_char)
        .to_string_lossy()
        .trim()
        .to_string();
    if !msg.is_empty() {
        crate::log_debug!("[ffmpeg] {}", msg);
    }
}

fn install_ffmpeg_log_callback() {
    FFMPEG_LOG_ONCE.call_once(|| unsafe {
        av_log_set_callback(Some(ffmpeg_log_callback));
    });
}

/// Free a user-allocated `stats_in` buffer (avcodec_free_context does not).
/// Safe to call on any codec context (null-checks internally).
unsafe fn free_codec_stats_in(ctx: *mut AVCodecContext) {
    if !ctx.is_null() && !(*ctx).stats_in.is_null() {
        av_free((*ctx).stats_in as *mut c_void);
        (*ctx).stats_in = ptr::null_mut();
    }
}

/// Saturating rc_buffer_size for large target bitrates.
fn rc_buffer_i32(rate: i64) -> i32 {
    i32::try_from(rate.saturating_mul(2)).unwrap_or(i32::MAX)
}

/// FFERRTAG('E','O','F',' ') — not exposed by bindgen.
const AVERROR_EOF: i32 = -541_478_725;

fn av_error_string(err: i32) -> String {
    let mut buf = [0i8; 256];
    unsafe {
        av_strerror(err, buf.as_mut_ptr(), buf.len());
        std::ffi::CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
    }
}

pub struct FFmpegEncoder {
    fmt_ctx: *mut AVFormatContext,
    codec_ctx: *mut AVCodecContext,
    stream: *mut AVStream,
    sws_ctx: *mut SwsContext,
    frame: *mut AVFrame,
    pkt: *mut AVPacket,
    video_pts: i64,
    colorspace: i32,
    temp_bgra64: Vec<u16>,

    // Audio fields
    audio_codec_ctx: *mut AVCodecContext,
    audio_stream: *mut AVStream,
    swr_ctx: *mut SwrContext,
    audio_frame: *mut AVFrame,
    audio_pts: i64,
    /// Channels accepted by the encoder (may be fewer than the host's after
    /// downmix).

    audio_out_channels: i32,
    audio_in_sample_rate: i32,
    audio_buffer: Vec<Vec<f32>>,
    audio_sample_fmt: AVSampleFormat,
    audio_frame_size: usize,
    has_audio: bool,

    // Animated GIF manual palette quantization (see gif.rs).
    is_gif: bool,
    gif_quantizer: Option<crate::exporter::gif::PaletteQuantizer>,
    gif_max_colors: usize,
    gif_dither: i32,
    /// BGRA staging buffer for GIF: sws_scale converts here, the palette
    /// quantizer consumes it, and the result is written into the PAL8/RGB8
    /// encoder frame (FFmpeg's gif encoder rejects BGRA).
    gif_staging: Vec<u8>,
}

/// Pick a pixel format FFmpeg's gif encoder accepts (it rejects BGRA with
/// EINVAL). PAL8 is preferred because the exporter always attaches the
/// median-cut palette; packed RGB8/BGR8 are the fallback.
pub(crate) fn select_gif_pix_fmt(supported: &[AVPixelFormat]) -> AVPixelFormat {
    if supported.is_empty() || supported.contains(&AV_PIX_FMT_PAL8) {
        return AV_PIX_FMT_PAL8;
    }
    for pref in [AV_PIX_FMT_RGB8, AV_PIX_FMT_BGR8] {
        if supported.contains(&pref) {
            return pref;
        }
    }
    AV_PIX_FMT_PAL8
}

/// Short name of the output format selected for `fmt_ctx` (e.g. "mp4").
unsafe fn output_format_name(fmt_ctx: *mut AVFormatContext) -> String {
    if fmt_ctx.is_null() || (*fmt_ctx).oformat.is_null() {
        return "unknown".to_string();
    }
    let name_ptr = (*(*fmt_ctx).oformat).name;
    if name_ptr.is_null() {
        "unknown".to_string()
    } else {
        std::ffi::CStr::from_ptr(name_ptr).to_string_lossy().into_owned()
    }
}

/// Reject codec/container combinations the muxer would only refuse later at
/// `avformat_write_header` with a bare `-22` (e.g. AAC in WebM, VP9 in
/// QuickTime). `avformat_query_codec` covers missing codec tags, but movenc
/// additionally bans VP8/VP9 video and Opus audio outside MP4 mode even
/// though tags exist, so those are checked explicitly.
unsafe fn check_codec_supported_in_output(
    fmt_ctx: *mut AVFormatContext,
    codec: *const AVCodec,
    codec_name: &str,
    is_audio: bool,
) -> Result<(), String> {
    let oformat_name = output_format_name(fmt_ctx);
    let codec_id = (*codec).id;
    let kind = if is_audio { "Audio" } else { "Video" };
    if oformat_name == "mov" {
        // movenc only accepts these in MP4 mode (VP8 in no movenc mode at
        // all, hence the different suggestion).
        let suggestion = if is_audio {
            if codec_id == AV_CODEC_ID_OPUS {
                Some("MP4, WebM or Matroska")
            } else {
                None
            }
        } else if codec_id == AV_CODEC_ID_VP9 || codec_id == AV_CODEC_ID_AV1 {
            Some("MP4, WebM or Matroska")
        } else if codec_id == AV_CODEC_ID_VP8 {
            Some("WebM or Matroska")
        } else {
            None
        };
        if let Some(suggestion) = suggestion {
            return Err(format!(
                "{} codec '{}' is not supported in the QuickTime (.mov) container; use {} instead",
                kind, codec_name, suggestion
            ));
        }
    }
    // 1 = supported, 0 = cannot store, <0 = information not available
    // (only reject on the definitive 0).
    if avformat_query_codec((*fmt_ctx).oformat, codec_id, FF_COMPLIANCE_EXPERIMENTAL) == 0 {
        return Err(format!(
            "{} codec '{}' is not supported in the '{}' container",
            kind, codec_name, oformat_name
        ));
    }
    Ok(())
}

/// Map the UI preset (0=fastest .. 6=slowest) to an SVT-AV1 preset (13..1).
fn svt_preset_str(ui_preset: i32) -> &'static str {
    match ui_preset {
        0 => "13",
        1 => "11",
        2 => "10",
        3 => "8",
        4 => "6",
        5 => "4",
        _ => "1",
    }
}

/// Whether a pixel format uses 4:2:0 chroma subsampling (requiring even
/// width and height).
pub(crate) fn is_420_pix_fmt(fmt: AVPixelFormat) -> bool {
    matches!(
        fmt,
        AV_PIX_FMT_YUV420P
            | AV_PIX_FMT_YUV420P10LE
            | AV_PIX_FMT_NV12
            | AV_PIX_FMT_P010LE
            | AV_PIX_FMT_YUVA420P
    )
}

/// Whether a pixel format uses 4:2:2 chroma subsampling (requiring even width).
pub(crate) fn is_422_pix_fmt(fmt: AVPixelFormat) -> bool {
    matches!(fmt, AV_PIX_FMT_YUV422P | AV_PIX_FMT_YUV422P10LE)
}

/// Derive a per-track FLAC stem output path alongside `base_path`.
pub(crate) fn stem_track_path(base_path: &str, track_1based: usize) -> String {
    let p = std::path::Path::new(base_path);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
    let parent = p.parent();
    let filename = format!("{}_track{}.flac", stem, track_1based);
    match parent {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(filename).to_string_lossy().into_owned(),
        _ => filename,
    }
}

/// Split interleaved-concept channel buffers into separate stem tracks.
/// Even channel counts >= 4 group into stereo pairs (e.g. 4ch -> 2 stereo
/// stems, 6ch -> 3 stereo stems); 2ch splits into mono L/R stems.
pub(crate) fn split_audio_into_stem_tracks(channels: &[Vec<f32>]) -> Vec<Vec<Vec<f32>>> {
    if channels.len() >= 4 && channels.len().is_multiple_of(2) {
        channels.as_chunks::<2>().0.iter().map(|pair| pair.to_vec()).collect()
    } else {
        channels.iter().map(|ch| vec![ch.clone()]).collect()
    }
}

impl FFmpegEncoder {
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn new(
        output_path: &str,
        vcodec_name: &str,
        width: i32,
        height: i32,
        fps_num: i32,
        fps_den: i32,
        par_num: i32,
        par_den: i32,
        bitrate: i64,
        quality: f64,
        audio_enabled: bool,
        audio_codec_name: &str,
        sample_rate: i32,
        channels: i32,
        bitrate_mode: i32, // 0 = CBR, 1 = CQP, 2 = VBR, 3 = VBR (Target Quality)
        max_bitrate: i64,
        audio_bitrate: i32,
        gop_size: i32,
        profile: i32,
        level: i32,
        tier: i32,
        colorspace: i32,
        
        // OBS-like options
        preset: i32,
        tuning: i32,
        multipass: i32,
        lookahead: bool,
        spatial_aq: bool,
        bframes: i32,
        bframe_ref: i32,
        container_choice: i32,
        film_grain: f64,
        custom_flags: &str,
        pass: i32,
        stats_in: Option<&[u8]>,
        include_alpha: bool,
        gif_max_colors: i32,
        gif_dither: i32,
        gif_loop_count: i32,
        webp_quality: f64,
        webp_lossless: bool,
        webp_loop_count: i32,
        chroma_mode: i32,
        hap_format: i32,
    ) -> Result<Self, String> {
        let c_output_path = CString::new(output_path).map_err(|_| "Invalid path")?;
        let c_vcodec_name = CString::new(vcodec_name).map_err(|_| "Invalid codec name")?;
        if fps_num <= 0 || fps_den <= 0 {
            return Err(format!("Invalid frame rate {}/{}", fps_num, fps_den));
        }
        if !(1..=16384).contains(&width) || !(1..=16384).contains(&height) {
            return Err(format!("Invalid frame dimensions {}x{}", width, height));
        }
        // HDR temp-buffer element count, computed before any allocation so
        // an oversize frame fails cleanly instead of mid-setup.
        let hdr_elems: Option<usize> = if colorspace == 1 || colorspace == 2 {
            Some(
                (width as usize)
                    .checked_mul(height as usize)
                    .and_then(|px| px.checked_mul(4))
                    .ok_or_else(|| format!("Frame dimensions {}x{} too large for HDR buffer", width, height))?,
            )
        } else {
            None
        };

        install_ffmpeg_log_callback();

        // First pass of a two-pass encode is pure analysis (statistics
        // only): discard its packets through the null muxer instead of
        // writing a throwaway file to the final output path.
        let analyzing_pass = pass == 1;

        // The Premiere "File Extension" dropdown (container_choice) is
        // authoritative for the muxer; the filename extension is only a
        // fallback (e.g. when the container parameter could not be read).
        // Matching the muxer to the dropdown also keeps the movflags below
        // consistent with the actual container.
        let c_format_name: Option<CString> = if analyzing_pass {
            Some(CString::new("null").unwrap())
        } else if vcodec_name == "gif" {
            Some(CString::new("gif").unwrap())
        } else if vcodec_name.contains("webp") {
            Some(CString::new("webp").unwrap())
        } else {
            match container_choice {
                0 => Some(CString::new("matroska").unwrap()),
                1..=3 => Some(CString::new("mp4").unwrap()),
                4..=6 => Some(CString::new("mov").unwrap()),
                7 => Some(CString::new("webm").unwrap()),
                8 => Some(CString::new("3gp").unwrap()), // multiplexer dropdown: 3GPP
                _ => None,
            }
        };
        let mut fmt_ctx: *mut AVFormatContext = ptr::null_mut();
        let alloc = |fmt_ctx: &mut *mut AVFormatContext, format_name: *const std::os::raw::c_char| {
            avformat_alloc_output_context2(fmt_ctx, ptr::null_mut(), format_name, c_output_path.as_ptr())
        };
        let mut alloc_res = alloc(
            &mut fmt_ctx,
            c_format_name
                .as_ref()
                .map(|name| name.as_ptr())
                .unwrap_or(ptr::null()),
        );
        if (alloc_res < 0 || fmt_ctx.is_null()) && c_format_name.is_some() {
            if !fmt_ctx.is_null() {
                avformat_free_context(fmt_ctx);
                fmt_ctx = ptr::null_mut();
            }
            alloc_res = alloc(&mut fmt_ctx, ptr::null());
        }
        if alloc_res < 0 || fmt_ctx.is_null() {
            return Err("Failed to allocate output context".into());
        }

        // --- Video Stream Setup ---
        let codec = avcodec_find_encoder_by_name(c_vcodec_name.as_ptr());
        if codec.is_null() {
            avformat_free_context(fmt_ctx);
            return Err(format!("Codec '{}' not found", vcodec_name));
        }

        if !analyzing_pass
            && let Err(e) = check_codec_supported_in_output(fmt_ctx, codec, vcodec_name, false)
        {
            avformat_free_context(fmt_ctx);
            return Err(e);
        }

        let stream = avformat_new_stream(fmt_ctx, codec);
        if stream.is_null() {
            avformat_free_context(fmt_ctx);
            return Err("Failed to create video stream".into());
        }
        (*stream).id = ((*fmt_ctx).nb_streams - 1) as i32;

        let mut codec_ctx = avcodec_alloc_context3(codec);
        if codec_ctx.is_null() {
            avformat_free_context(fmt_ctx);
            return Err("Failed to allocate video codec context".into());
        }

        (*codec_ctx).width = width;
        (*codec_ctx).height = height;
        // Keep the exact rational rate (e.g. 30000/1001 for 29.97) so the
        // muxer does not drift against the audio track.
        (*codec_ctx).time_base = AVRational { num: fps_den, den: fps_num };
        (*codec_ctx).framerate = AVRational { num: fps_num, den: fps_den };
        if par_num > 0 && par_den > 0 {
            (*codec_ctx).sample_aspect_ratio = AVRational { num: par_num, den: par_den };
        }
        
        let is_gif = vcodec_name == "gif";
        let is_webp = vcodec_name.contains("webp");
        let is_prores = vcodec_name.starts_with("prores");
        let is_hap = vcodec_name == "hap";
        // GIF/WebP muxers carry no audio stream in this pipeline.
        let audio_enabled = audio_enabled && !is_gif && !is_webp;

        // Include-alpha is only wired for VP9/VP8 into WebM (Matroska
        // BlockAdditional alpha); other combinations stay opaque.
        let want_alpha = include_alpha
            && container_choice == 7
            && (vcodec_name.contains("vp9") || vcodec_name == "libvpx");
        let want_prores_alpha = is_prores && (include_alpha || colorspace == 3);
        let want_hap_alpha = is_hap && (hap_format == 1 || include_alpha || colorspace == 3);

        // Pick the best pixel format supported by this specific encoder.
        // Hardware encoders (av1_amf, av1_nvenc, av1_qsv) require p010le for 10-bit
        // and prefer nv12 for 8-bit, whereas software encoders use yuv420p10le / yuv420p.
        let preferred_fmts: &[AVPixelFormat] = if is_gif {
            // FFmpeg 9's gif encoder supports only rgb8 bgr8 rgb4_byte
            // bgr4_byte gray pal8; BGRA fails at avcodec_open2 with -22.
            &[AV_PIX_FMT_PAL8, AV_PIX_FMT_RGB8, AV_PIX_FMT_BGR8]
        } else if is_webp {
            &[AV_PIX_FMT_BGRA, AV_PIX_FMT_ARGB, AV_PIX_FMT_YUVA420P, AV_PIX_FMT_RGBA]
        } else if is_hap {
            if want_hap_alpha {
                &[AV_PIX_FMT_RGBA]
            } else {
                &[AV_PIX_FMT_RGBA, AV_PIX_FMT_RGB0]
            }
        } else if is_prores {
            // prores_ks accepts only 10-bit 4:2:2 / 4:4:4 (and yuva444p10le for
            // 4444 with alpha). 4444/XQ carry 4:4:4; the 422 family is 4:2:2.
            if want_prores_alpha {
                &[AV_PIX_FMT_YUVA444P10LE, AV_PIX_FMT_YUV444P10LE]
            } else if profile >= AV_PROFILE_PRORES_4444 as i32 {
                &[AV_PIX_FMT_YUV444P10LE, AV_PIX_FMT_YUV422P10LE]
            } else {
                &[AV_PIX_FMT_YUV422P10LE, AV_PIX_FMT_YUV444P10LE]
            }
        } else if vcodec_name == "libx264rgb" || chroma_mode == 3 {
            &[AV_PIX_FMT_BGR24, AV_PIX_FMT_RGB24, AV_PIX_FMT_GBRP]
        } else if want_alpha {
            &[AV_PIX_FMT_YUVA420P, AV_PIX_FMT_YUVA422P, AV_PIX_FMT_YUVA444P]
        } else if chroma_mode == 1 && colorspace != 3 {
            if colorspace == 1 || colorspace == 2 {
                &[AV_PIX_FMT_YUV444P10LE, AV_PIX_FMT_YUV444P, AV_PIX_FMT_YUV420P10LE, AV_PIX_FMT_YUV420P]
            } else {
                &[AV_PIX_FMT_YUV444P, AV_PIX_FMT_YUV420P]
            }
        } else if chroma_mode == 2 && colorspace != 3 {
            if colorspace == 1 || colorspace == 2 {
                &[AV_PIX_FMT_YUV422P10LE, AV_PIX_FMT_YUV422P, AV_PIX_FMT_YUV420P10LE, AV_PIX_FMT_YUV420P]
            } else {
                &[AV_PIX_FMT_YUV422P, AV_PIX_FMT_YUV420P]
            }
        } else if colorspace == 1 || colorspace == 2 {
            if vcodec_name.contains("nvenc") || vcodec_name.contains("amf") || vcodec_name.contains("qsv") {
                &[AV_PIX_FMT_P010LE, AV_PIX_FMT_YUV420P10LE, AV_PIX_FMT_NV12, AV_PIX_FMT_YUV420P]
            } else {
                &[AV_PIX_FMT_YUV420P10LE, AV_PIX_FMT_P010LE, AV_PIX_FMT_YUV420P]
            }
        } else if colorspace == 3 {
            // Keep the alpha plane when the encoder supports it (VP9 via
            // YUVA420P); otherwise fall back to opaque formats.
            &[AV_PIX_FMT_YUVA420P, AV_PIX_FMT_RGBA, AV_PIX_FMT_BGRA, AV_PIX_FMT_NV12, AV_PIX_FMT_YUV420P]
        } else if vcodec_name.contains("amf") || vcodec_name.contains("qsv") || vcodec_name.contains("nvenc") {
            &[AV_PIX_FMT_NV12, AV_PIX_FMT_YUV420P]
        } else {
            &[AV_PIX_FMT_YUV420P, AV_PIX_FMT_NV12]
        };

        let mut dst_fmt = preferred_fmts[0];
        // AVCodec is opaque in FFmpeg 9; query supported formats instead of
        // reading the (removed) pix_fmts field.
        let mut pix_fmt_list: *const c_void = ptr::null();
        let mut pix_fmt_count: i32 = 0;
        if avcodec_get_supported_config(
            ptr::null(),
            codec,
            AV_CODEC_CONFIG_PIX_FORMAT,
            0,
            &mut pix_fmt_list,
            &mut pix_fmt_count,
        ) >= 0
            && !pix_fmt_list.is_null()
        {
            let formats = pix_fmt_list as *const AVPixelFormat;
            'outer: for &pref in preferred_fmts {
                for i in 0..pix_fmt_count as usize {
                    if *formats.add(i) == pref {
                        dst_fmt = pref;
                        break 'outer;
                    }
                }
            }
        }
        if is_gif {
            // The generic preference loop above would fall back to a
            // preferred[0] the encoder may not support; restrict GIF to the
            // formats it actually accepts.
            let supported: Vec<AVPixelFormat> = if pix_fmt_list.is_null() {
                Vec::new()
            } else {
                let formats = pix_fmt_list as *const AVPixelFormat;
                (0..pix_fmt_count as usize)
                    .map(|i| *formats.add(i))
                    .collect()
            };
            dst_fmt = select_gif_pix_fmt(&supported);
        }
        // The GIF path writes paletted/packed frames; never let BGRA (which
        // the gif encoder rejects) through.
        if is_gif && !matches!(dst_fmt, AV_PIX_FMT_PAL8 | AV_PIX_FMT_RGB8 | AV_PIX_FMT_BGR8) {
            free_codec_stats_in(codec_ctx);
            avcodec_free_context(&mut codec_ctx);
            avformat_free_context(fmt_ctx);
            return Err(format!(
                "GIF encoder negotiated unsupported pixel format {} (need PAL8/RGB8/BGR8)",
                dst_fmt
            ));
        }
        // Odd resolution guard: 4:2:0 requires even W & H; 4:2:2 requires even W.
        if !is_gif && !is_webp && !is_prores && !is_hap {
            if is_420_pix_fmt(dst_fmt) && (width % 2 != 0 || height % 2 != 0) {
                free_codec_stats_in(codec_ctx);
                avcodec_free_context(&mut codec_ctx);
                avformat_free_context(fmt_ctx);
                return Err(format!(
                    "4:2:0 pixel format requires even dimensions, got {}x{}; use even width/height or select 4:4:4/RGB",
                    width, height
                ));
            }
            if is_422_pix_fmt(dst_fmt) && width % 2 != 0 {
                free_codec_stats_in(codec_ctx);
                avcodec_free_context(&mut codec_ctx);
                avformat_free_context(fmt_ctx);
                return Err(format!(
                    "4:2:2 pixel format requires even width, got {}x{}; use even width or select 4:4:4/RGB",
                    width, height
                ));
            }
        }
        (*codec_ctx).pix_fmt = dst_fmt;
        (*codec_ctx).bit_rate = bitrate;

        if colorspace == 1 { // Rec.2020 PQ
            (*codec_ctx).color_range = AVCOL_RANGE_MPEG;
            (*codec_ctx).color_primaries = AVCOL_PRI_BT2020;
            (*codec_ctx).color_trc = AVCOL_TRC_SMPTE2084;
            (*codec_ctx).colorspace = AVCOL_SPC_BT2020_NCL;
        } else if colorspace == 2 { // Rec.2020 HLG
            (*codec_ctx).color_range = AVCOL_RANGE_MPEG;
            (*codec_ctx).color_primaries = AVCOL_PRI_BT2020;
            (*codec_ctx).color_trc = AVCOL_TRC_ARIB_STD_B67;
            (*codec_ctx).colorspace = AVCOL_SPC_BT2020_NCL;
        } else { // SDR BT.709
            (*codec_ctx).color_range = AVCOL_RANGE_MPEG;
            (*codec_ctx).color_primaries = AVCOL_PRI_BT709;
            (*codec_ctx).color_trc = AVCOL_TRC_BT709;
            (*codec_ctx).colorspace = AVCOL_SPC_BT709;
        }

        // GOP / Keyframe distance (UI default is 33.0, representing frames, not seconds. If value is very small like <= 5, it might be treated as seconds)
        const DEFAULT_GOP_SIZE: i32 = 250;
        if gop_size > 0 {
            if gop_size <= 5 {
                (*codec_ctx).gop_size = ((gop_size as i64 * fps_num as i64) / fps_den as i64) as i32;
            } else {
                (*codec_ctx).gop_size = gop_size;
            }
        } else {
            (*codec_ctx).gop_size = DEFAULT_GOP_SIZE; // auto fallback
        }

        // B-Frames (only enable for encoders that support B-frames in this pipeline)
        if vcodec_name.contains("nvenc") || vcodec_name.contains("qsv") {
            (*codec_ctx).max_b_frames = bframes;
        }

        // Quality values come from the UI (Constant QP / Target Quality).
        // Clamp per family instead of hardcoding a value.
        let qp_str = format!("{}", quality.round().clamp(0.0, 51.0) as i32);
        // x264/x265 CRF range is 0..51; libvpx/libaom/SVT use 0..63.
        let crf_max = if vcodec_name.contains("libx26") { 51.0 } else { 63.0 };
        let crf_str = format!("{}", quality.round().clamp(0.0, crf_max) as i32);
        let gq_str = format!("{}", quality.round().clamp(1.0, 51.0) as i32);

        // Apply rate control to codec context
        if vcodec_name.contains("nvenc") {
            let rc_opt = CString::new("rc").unwrap();
            let rc_val = match bitrate_mode {
                0 => CString::new("cbr").unwrap(),
                1 => CString::new("constqp").unwrap(),
                2 => CString::new("vbr").unwrap(),
                3 => CString::new("vbr").unwrap(),
                _ => CString::new("cbr").unwrap(),
            };
            av_opt_set((*codec_ctx).priv_data, rc_opt.as_ptr(), rc_val.as_ptr(), 0);

            if bitrate_mode == 0 { // CBR
                (*codec_ctx).bit_rate = bitrate;
                (*codec_ctx).rc_max_rate = bitrate;
                (*codec_ctx).rc_buffer_size = rc_buffer_i32(bitrate);
            } else if bitrate_mode == 1 { // CQP: no target bitrate
                (*codec_ctx).bit_rate = 0;
                (*codec_ctx).rc_max_rate = 0;
                let qp_val = CString::new(qp_str.clone()).unwrap();
                av_opt_set((*codec_ctx).priv_data, CString::new("qp").unwrap().as_ptr(), qp_val.as_ptr(), 0);
            } else if bitrate_mode == 2 { // VBR
                (*codec_ctx).bit_rate = bitrate;
                (*codec_ctx).rc_max_rate = max_bitrate;
                (*codec_ctx).rc_buffer_size = rc_buffer_i32(max_bitrate);
            } else if bitrate_mode == 3 { // VBR with Target Quality (CQ ceiling)
                (*codec_ctx).bit_rate = bitrate;
                (*codec_ctx).rc_max_rate = max_bitrate;
                (*codec_ctx).rc_buffer_size = rc_buffer_i32(max_bitrate);
                let cq_val = CString::new(qp_str.clone()).unwrap();
                av_opt_set((*codec_ctx).priv_data, CString::new("cq").unwrap().as_ptr(), cq_val.as_ptr(), 0);
            }

            // Multipass Mode
            let mp_opt = CString::new("multipass").unwrap();
            let mp_val = match multipass {
                0 => CString::new("disabled").unwrap(),
                1 => CString::new("qres").unwrap(),
                2 => CString::new("fullres").unwrap(),
                _ => CString::new("qres").unwrap(),
            };
            av_opt_set((*codec_ctx).priv_data, mp_opt.as_ptr(), mp_val.as_ptr(), 0);

            // Look-ahead: rc-lookahead is a frame count, not a boolean.
            let la_val = if lookahead { "32" } else { "0" };
            av_opt_set((*codec_ctx).priv_data, CString::new("rc-lookahead").unwrap().as_ptr(), CString::new(la_val).unwrap().as_ptr(), 0);

            // Adaptive Quantisation (Spatial AQ)
            let aq_val = if spatial_aq { "1" } else { "0" };
            av_opt_set((*codec_ctx).priv_data, CString::new("spatial-aq").unwrap().as_ptr(), CString::new(aq_val).unwrap().as_ptr(), 0);

            // B-Frame as Reference
            let b_ref_val = match bframe_ref {
                0 => CString::new("disabled").unwrap(),
                1 => CString::new("each").unwrap(),
                2 => CString::new("middle").unwrap(),
                _ => CString::new("disabled").unwrap(),
            };
            av_opt_set((*codec_ctx).priv_data, CString::new("b_ref_mode").unwrap().as_ptr(), b_ref_val.as_ptr(), 0);

            // Configure Presets & Tuning for NVENC
            let preset_str = match preset {
                0 => Some("p1"),
                1 => Some("p2"),
                2 => Some("p3"),
                3 => Some("p4"),
                4 => Some("p5"),
                5 => Some("p6"),
                6 => Some("p7"),
                _ => Some("p4"),
            };
            if let Some(p_str) = preset_str {
                av_opt_set((*codec_ctx).priv_data, CString::new("preset").unwrap().as_ptr(), CString::new(p_str).unwrap().as_ptr(), 0);
            }

            let tune_str = match tuning {
                0 => Some("hq"),
                1 => Some("ll"),
                2 => Some("ull"),
                _ => Some("hq"),
            };
            if let Some(t_str) = tune_str {
                av_opt_set((*codec_ctx).priv_data, CString::new("tune").unwrap().as_ptr(), CString::new(t_str).unwrap().as_ptr(), 0);
            }
        } else if vcodec_name.contains("amf") {
            let rc_val = match bitrate_mode {
                0 => "cbr",
                1 | 3 => "cqp",
                _ => "vbr_peak",
            };
            av_opt_set(
                (*codec_ctx).priv_data,
                CString::new("rc").unwrap().as_ptr(),
                CString::new(rc_val).unwrap().as_ptr(),
                0,
            );

            if bitrate_mode == 0 {
                (*codec_ctx).bit_rate = bitrate;
                (*codec_ctx).rc_max_rate = bitrate;
                (*codec_ctx).rc_buffer_size = rc_buffer_i32(bitrate);
            } else if bitrate_mode == 1 || bitrate_mode == 3 {
                // AMF CQP: no target bitrate (bit_rate was preset above).
                (*codec_ctx).bit_rate = 0;
                (*codec_ctx).rc_max_rate = 0;
                let qp_val = CString::new(qp_str.clone()).unwrap();
                av_opt_set((*codec_ctx).priv_data, CString::new("qp_i").unwrap().as_ptr(), qp_val.as_ptr(), 0);
                av_opt_set((*codec_ctx).priv_data, CString::new("qp_p").unwrap().as_ptr(), qp_val.as_ptr(), 0);
            } else {
                (*codec_ctx).bit_rate = bitrate;
                (*codec_ctx).rc_max_rate = max_bitrate;
                (*codec_ctx).rc_buffer_size = rc_buffer_i32(max_bitrate);
            }

            let quality_str = match preset {
                0..=1 => "speed",
                2..=4 => "balanced",
                _ => "quality",
            };
            av_opt_set(
                (*codec_ctx).priv_data,
                CString::new("quality").unwrap().as_ptr(),
                CString::new(quality_str).unwrap().as_ptr(),
                0,
            );
        } else if vcodec_name.contains("qsv") {
            if bitrate_mode == 0 {
                (*codec_ctx).bit_rate = bitrate;
                (*codec_ctx).rc_max_rate = bitrate;
                (*codec_ctx).rc_buffer_size = rc_buffer_i32(bitrate);
            } else if bitrate_mode == 2 {
                (*codec_ctx).bit_rate = bitrate;
                (*codec_ctx).rc_max_rate = max_bitrate;
                (*codec_ctx).rc_buffer_size = rc_buffer_i32(max_bitrate);
            } else {
                // ICQ/CQP: no target bitrate (bit_rate was preset above).
                (*codec_ctx).bit_rate = 0;
                (*codec_ctx).rc_max_rate = 0;
                // global_quality is an AVCodecContext option, not a private
                // codec option (qsvenc reads avctx->global_quality).
                (*codec_ctx).global_quality = gq_str.parse::<i32>().unwrap_or(25);
            }

            let preset_str = match preset {
                0 => "veryfast",
                1 => "faster",
                2 => "fast",
                3 => "medium",
                4 => "slow",
                5 => "slower",
                _ => "veryslow",
            };
            av_opt_set(
                (*codec_ctx).priv_data,
                CString::new("preset").unwrap().as_ptr(),
                CString::new(preset_str).unwrap().as_ptr(),
                0,
            );
        } else if vcodec_name.contains("videotoolbox") {
            // VideoToolbox: bitrate-driven modes only; quality modes clear
            // the target bitrate (no CRF private option on this wrapper).
            if bitrate_mode == 0 {
                (*codec_ctx).bit_rate = bitrate;
                (*codec_ctx).rc_max_rate = bitrate;
                (*codec_ctx).rc_buffer_size = rc_buffer_i32(bitrate);
            } else if bitrate_mode == 2 || bitrate_mode == 3 {
                (*codec_ctx).bit_rate = bitrate;
                (*codec_ctx).rc_max_rate = max_bitrate;
                (*codec_ctx).rc_buffer_size = rc_buffer_i32(max_bitrate);
            } else {
                (*codec_ctx).bit_rate = 0;
                (*codec_ctx).rc_max_rate = 0;
            }
        } else {
            // Software (libaom-av1 / libvpx-vp9 / libvpx / libx264 / libx265 / libsvtav1 / gif / webp)
            // libvpx/libaom validate CRF against qmin/qmax, whose defaults are
            // 2/31 and reject the UI's 0..63 range.
            (*codec_ctx).qmin = 0;
            (*codec_ctx).qmax = 63;
            if bitrate_mode == 0 || bitrate_mode == 2 { // CBR or VBR
                (*codec_ctx).bit_rate = bitrate;
                if bitrate_mode == 0 {
                    (*codec_ctx).rc_max_rate = bitrate;
                } else {
                    (*codec_ctx).rc_max_rate = max_bitrate;
                }
            } else if bitrate_mode == 1 { // Pure Constant Quality / QP: no target bitrate
                // libvpx VP8 rejects bit_rate==0 even with crf; keep a ceiling there.
                if vcodec_name == "libvpx" {
                    (*codec_ctx).bit_rate = if max_bitrate > 0 { max_bitrate } else { bitrate };
                    (*codec_ctx).rc_max_rate = (*codec_ctx).bit_rate;
                } else {
                    (*codec_ctx).bit_rate = 0;
                    (*codec_ctx).rc_max_rate = 0;
                }
                av_opt_set((*codec_ctx).priv_data, CString::new("crf").unwrap().as_ptr(), CString::new(crf_str.clone()).unwrap().as_ptr(), 0);
                // Explicit lossless opt-in for CRF 0 (x264 handles crf=0 natively).
                if quality.round() <= 0.0 {
                    if vcodec_name.contains("libx265") {
                        av_opt_set(
                            (*codec_ctx).priv_data,
                            CString::new("x265-params").unwrap().as_ptr(),
                            CString::new("lossless=1").unwrap().as_ptr(),
                            0,
                        );
                    } else if vcodec_name.contains("libaom") {
                        av_opt_set(
                            (*codec_ctx).priv_data,
                            CString::new("lossless").unwrap().as_ptr(),
                            CString::new("1").unwrap().as_ptr(),
                            0,
                        );
                    }
                }
            } else { // Constrained Quality: CRF with bitrate ceiling
                (*codec_ctx).bit_rate = bitrate;
                (*codec_ctx).rc_max_rate = max_bitrate;
                av_opt_set((*codec_ctx).priv_data, CString::new("crf").unwrap().as_ptr(), CString::new(crf_str.clone()).unwrap().as_ptr(), 0);
            }

            // Map CPU speed presets
            let cpu_used_val = match preset {
                0 => Some("8"), // fastest
                1 => Some("7"),
                2 => Some("6"),
                3 => Some("5"),
                4 => Some("4"), // normal
                5 => Some("3"),
                6 => Some("2"), // slowest / best quality
                _ => Some("4"),
            };
            if let Some(cpu_val) = cpu_used_val
                && (vcodec_name.contains("libaom") || vcodec_name.contains("libvpx")) {
                    av_opt_set((*codec_ctx).priv_data, CString::new("cpu-used").unwrap().as_ptr(), CString::new(cpu_val).unwrap().as_ptr(), 0);
                }

            // x264/x265 preset names (UI P1 fastest .. P7 slowest).
            if vcodec_name.contains("libx264") || vcodec_name.contains("libx265") {
                let x_preset = match preset {
                    0 => "ultrafast",
                    1 => "superfast",
                    2 => "veryfast",
                    3 => "faster",
                    4 => "fast",
                    5 => "medium",
                    _ => "slow",
                };
                av_opt_set((*codec_ctx).priv_data, CString::new("preset").unwrap().as_ptr(), CString::new(x_preset).unwrap().as_ptr(), 0);
            }

            // Row-based multithreading (and AV1 tiling at >=720p) so
            // multi-core CPUs actually encode at usable speeds.
            if vcodec_name.contains("libvpx") || vcodec_name.contains("libaom") {
                av_opt_set((*codec_ctx).priv_data, CString::new("row-mt").unwrap().as_ptr(), CString::new("1").unwrap().as_ptr(), 0);
            }
            if vcodec_name.contains("libaom") && (width as i64) * (height as i64) >= 1280 * 720 {
                av_opt_set((*codec_ctx).priv_data, CString::new("tiles").unwrap().as_ptr(), CString::new("2x2").unwrap().as_ptr(), 0);
            }

            // SVT-AV1: preset 0-13 (UI 0=fastest..6=slowest); CRF is set via
            // the private "crf" option above (FFmpeg 9.1 has no ctx field).
            if vcodec_name.contains("svtav1") {
                av_opt_set((*codec_ctx).priv_data, CString::new("preset").unwrap().as_ptr(), CString::new(svt_preset_str(preset)).unwrap().as_ptr(), 0);
            }

            // WebP: quality/lossless private options.
            if vcodec_name.contains("webp") {
                let q = format!("{}", webp_quality.round().clamp(0.0, 100.0) as i32);
                av_opt_set((*codec_ctx).priv_data, CString::new("quality").unwrap().as_ptr(), CString::new(q).unwrap().as_ptr(), 0);
                av_opt_set((*codec_ctx).priv_data, CString::new("lossless").unwrap().as_ptr(), CString::new(if webp_lossless { "1" } else { "0" }).unwrap().as_ptr(), 0);
            }

            // libvpx alpha needs alt-ref frames disabled or alpha is dropped.
            if want_alpha && vcodec_name.contains("libvpx") {
                av_opt_set((*codec_ctx).priv_data, CString::new("auto-alt-ref").unwrap().as_ptr(), CString::new("0").unwrap().as_ptr(), 0);
            }
        }

        // Film grain
        if film_grain > 0.0 && vcodec_name.contains("av1") {
            let grain_str = format!("{}", film_grain as i32);
            if let (Ok(grain_opt), Ok(grain_val)) = (CString::new("film-grain"), CString::new(grain_str)) {
                av_opt_set((*codec_ctx).priv_data, grain_opt.as_ptr(), grain_val.as_ptr(), 0);
            }
        }

        // Custom FFmpeg flags (format: key=val,key2=val2 or key=val:key2=val2)
        if !custom_flags.is_empty() && !(*codec_ctx).priv_data.is_null() {
            for pair in custom_flags.split([',', ';', ':']) {
                let kv: Vec<&str> = pair.split('=').collect();
                if kv.len() == 2
                    && let (Ok(key), Ok(val)) = (CString::new(kv[0].trim()), CString::new(kv[1].trim())) {
                        av_opt_set((*codec_ctx).priv_data, key.as_ptr(), val.as_ptr(), 0);
                    }
            }
        }

        // Pass control
        if pass == 1 {
            (*codec_ctx).flags |= 1 << 9; // AV_CODEC_FLAG_PASS1
        } else if pass == 2 {
            (*codec_ctx).flags |= 1 << 10; // AV_CODEC_FLAG_PASS2
            if let Some(stats) = stats_in {
                let ptr = av_malloc(stats.len() + 1) as *mut u8;
                if !ptr.is_null() {
                    core::ptr::copy_nonoverlapping(stats.as_ptr(), ptr, stats.len());
                    *ptr.add(stats.len()) = 0;
                    (*codec_ctx).stats_in = ptr as *mut std::os::raw::c_char;
                }
            }
        }

        if is_gif {
            // The palette may change per frame (built from each frame), so
            // index-based transdiff would compare indices across different
            // palettes. Offsetting keeps the encode correct; transparency
            // still comes from the palette alpha.
            let opt = CString::new("gifflags").unwrap();
            let val = CString::new("offsetting").unwrap();
            av_opt_set((*codec_ctx).priv_data, opt.as_ptr(), val.as_ptr(), 0);
        }

        if is_prores {
            // prores_ks reads its own private `profile` option (offset in
            // ProresContext), not avctx->profile. Values match
            // AV_PROFILE_PRORES_* (0 proxy .. 5 XQ); default 422 HQ.
            let prores_profile = if want_prores_alpha {
                profile.max(AV_PROFILE_PRORES_4444 as i32)
            } else if profile >= 0 {
                profile
            } else {
                AV_PROFILE_PRORES_HQ as i32
            };
            let opt = CString::new("profile").unwrap();
            av_opt_set_int(
                (*codec_ctx).priv_data,
                opt.as_ptr(),
                prores_profile as i64,
                0,
            );
            if want_prores_alpha {
                let alpha_opt = CString::new("alpha_bits").unwrap();
                av_opt_set_int((*codec_ctx).priv_data, alpha_opt.as_ptr(), 16, 0);
            }
        }

        if is_hap {
            let hap_fmt_str = if want_hap_alpha {
                "hap_alpha"
            } else if hap_format == 2 {
                "hap_q"
            } else {
                "hap"
            };
            let opt = CString::new("format").unwrap();
            let val = CString::new(hap_fmt_str).unwrap();
            av_opt_set((*codec_ctx).priv_data, opt.as_ptr(), val.as_ptr(), 0);
        }

        // Configure profile if it's not default (0 or greater)
        if profile >= 0 {
            // libvpx/libaom/nvenc all read AVCodecContext.profile; there is no
            // private "profile" AVOption to set.
            let ten_bit = colorspace == 1 || colorspace == 2;
            if vcodec_name.contains("vp9") {
                // VP9 profiles 0/1 are 8-bit only; 2/3 are 10/12-bit. Forcing
                // a conflicting profile makes libvpx reject the encode, so
                // leave it unknown and let the encoder derive it from pix_fmt.
                let high_bitdepth_profile = profile >= 2;
                // Profiles 1/3 need 4:2:2/4:4:4 formats; this pipeline feeds
                // 4:2:0, so forcing them would make libvpx reject the encode.
                let desc = av_pix_fmt_desc_get(dst_fmt);
                let subsampled_420 = desc.is_null() || (*desc).log2_chroma_w > 0;
                let chroma_ok = !(matches!(profile, 1 | 3) && subsampled_420);
                if ten_bit == high_bitdepth_profile && chroma_ok {
                    (*codec_ctx).profile = profile;
                } else {
                    crate::log_debug!(
                        "Ignoring VP9 profile {} (10-bit={}); letting libvpx derive it",
                        profile,
                        ten_bit
                    );
                }
            } else {
                (*codec_ctx).profile = profile;
            }
        }

        // Configure level (libaom does not expose a level option)
        if level >= 0 && vcodec_name.contains("av1") && !vcodec_name.starts_with("lib") {
            let level_str = match level {
                0 => Some("5.0"),
                1 => Some("5.1"),
                2 => Some("5.2"),
                3 => Some("6.0"),
                _ => None,
            };
            if let Some(l_str) = level_str {
                let l_opt = CString::new("level").unwrap();
                let l_val = CString::new(l_str).unwrap();
                av_opt_set((*codec_ctx).priv_data, l_opt.as_ptr(), l_val.as_ptr(), 0);
            }
        }

        // Configure tier (av1_amf and libaom do not expose a `tier` option)
        if tier >= 0 && vcodec_name.contains("av1") && !vcodec_name.contains("amf") && !vcodec_name.starts_with("lib") {
            let tier_str = match tier {
                0 => Some("main"),
                1 => Some("high"),
                _ => None,
            };
            if let Some(t_str) = tier_str {
                let t_opt = CString::new("tier").unwrap();
                let t_val = CString::new(t_str).unwrap();
                av_opt_set((*codec_ctx).priv_data, t_opt.as_ptr(), t_val.as_ptr(), 0);
            }
        }

        if ((*(*fmt_ctx).oformat).flags as u32 & AVFMT_GLOBALHEADER) != 0 {
            (*codec_ctx).flags |= AV_CODEC_FLAG_GLOBAL_HEADER as i32;
        }

        (*codec_ctx).thread_count = 0;

        let err = avcodec_open2(codec_ctx, codec, ptr::null_mut());
        if err < 0 {
            let mut errbuf = [0i8; 256];
            av_strerror(err, errbuf.as_mut_ptr(), errbuf.len());
            let err_str = unsafe { std::ffi::CStr::from_ptr(errbuf.as_ptr()) }.to_string_lossy().into_owned();
            { free_codec_stats_in(codec_ctx); avcodec_free_context(&mut codec_ctx as *mut _); }
            avformat_free_context(fmt_ctx);
            return Err(format!("Failed to open video codec: {} ({})", err_str, err));
        }
        crate::log_debug!(
            "Video encoder '{}' opened: {}x{} pix_fmt={} time_base={}/{} fps={}/{} bitrate={} mode={} gop={} threads={}",
            vcodec_name,
            width,
            height,
            (*codec_ctx).pix_fmt,
            (*codec_ctx).time_base.num,
            (*codec_ctx).time_base.den,
            fps_num,
            fps_den,
            (*codec_ctx).bit_rate,
            bitrate_mode,
            (*codec_ctx).gop_size,
            (*codec_ctx).thread_count
        );

        if avcodec_parameters_from_context((*stream).codecpar, codec_ctx) < 0 {
            { free_codec_stats_in(codec_ctx); avcodec_free_context(&mut codec_ctx as *mut _); }
            avformat_free_context(fmt_ctx);
            return Err("Failed to copy video codec parameters".into());
        }

        // --- Audio Stream Setup ---
        let mut audio_codec_ctx: *mut AVCodecContext = ptr::null_mut();
        let mut audio_stream: *mut AVStream = ptr::null_mut();
        let mut swr_ctx: *mut SwrContext = ptr::null_mut();
        let mut audio_frame: *mut AVFrame = ptr::null_mut();
        let mut audio_buffer = Vec::new();
        let mut audio_sample_fmt = AV_SAMPLE_FMT_FLTP;
        let mut audio_frame_size: usize = 1024;
        let mut audio_out_channels = channels;

        if audio_enabled {
            let c_audio_codec_name = match CString::new(audio_codec_name) {
                Ok(c) => c,
                Err(_) => {
                    { free_codec_stats_in(codec_ctx); avcodec_free_context(&mut codec_ctx as *mut _); }
                    avformat_free_context(fmt_ctx);
                    return Err("Invalid audio codec name".into());
                }
            };
            let audio_codec = avcodec_find_encoder_by_name(c_audio_codec_name.as_ptr());
            if audio_codec.is_null() {
                { free_codec_stats_in(codec_ctx); avcodec_free_context(&mut codec_ctx as *mut _); }
                avformat_free_context(fmt_ctx);
                return Err(format!("Audio codec '{}' not found", audio_codec_name));
            }

            if !analyzing_pass
                && let Err(e) =
                    check_codec_supported_in_output(fmt_ctx, audio_codec, audio_codec_name, true)
            {
                { free_codec_stats_in(codec_ctx); avcodec_free_context(&mut codec_ctx as *mut _); }
                avformat_free_context(fmt_ctx);
                return Err(e);
            }

            audio_stream = avformat_new_stream(fmt_ctx, audio_codec);
            if audio_stream.is_null() {
                { free_codec_stats_in(codec_ctx); avcodec_free_context(&mut codec_ctx as *mut _); }
                avformat_free_context(fmt_ctx);
                return Err("Failed to create audio stream".into());
            }
            (*audio_stream).id = ((*fmt_ctx).nb_streams - 1) as i32;

            audio_codec_ctx = avcodec_alloc_context3(audio_codec);
            if audio_codec_ctx.is_null() {
                { free_codec_stats_in(codec_ctx); avcodec_free_context(&mut codec_ctx as *mut _); }
                avformat_free_context(fmt_ctx);
                return Err("Failed to allocate audio codec context".into());
            }

            // Select best supported sample format and sample rate
            let mut sample_fmt = AV_SAMPLE_FMT_FLTP;
            let mut sample_fmt_list: *const c_void = ptr::null();
            let mut sample_fmt_count: i32 = 0;
            if avcodec_get_supported_config(
                ptr::null(),
                audio_codec,
                AV_CODEC_CONFIG_SAMPLE_FORMAT,
                0,
                &mut sample_fmt_list,
                &mut sample_fmt_count,
            ) >= 0
                && !sample_fmt_list.is_null()
                && sample_fmt_count > 0
            {
                let formats = sample_fmt_list as *const AVSampleFormat;
                let mut found_fltp = false;
                for i in 0..sample_fmt_count as usize {
                    if *formats.add(i) == AV_SAMPLE_FMT_FLTP {
                        found_fltp = true;
                        break;
                    }
                }
                sample_fmt = if found_fltp { AV_SAMPLE_FMT_FLTP } else { *formats };
            }
            audio_sample_fmt = sample_fmt;

            let mut target_sample_rate = sample_rate;
            let mut rate_list: *const c_void = ptr::null();
            let mut rate_count: i32 = 0;
            if avcodec_get_supported_config(
                ptr::null(),
                audio_codec,
                AV_CODEC_CONFIG_SAMPLE_RATE,
                0,
                &mut rate_list,
                &mut rate_count,
            ) >= 0
                && !rate_list.is_null()
                && rate_count > 0
            {
                let rates = rate_list as *const i32;
                let mut best_rate = 0;
                for i in 0..rate_count as usize {
                    let rate = *rates.add(i);
                    if rate == sample_rate {
                        best_rate = rate;
                        break;
                    }
                    if best_rate == 0 || rate == 48000 {
                        best_rate = rate;
                    }
                }
                if best_rate != 0 {
                    target_sample_rate = best_rate;
                }
            }

            (*audio_codec_ctx).sample_fmt = sample_fmt;
            (*audio_codec_ctx).sample_rate = target_sample_rate;
            (*audio_codec_ctx).time_base = AVRational { num: 1, den: target_sample_rate };

            // Negotiate the channel layout: encoders such as Opus only accept
            // mono/stereo, so 5.1 must be downmixed by swr instead of making
            // avcodec_open2 fail.
            let mut requested_layout: AVChannelLayout = core::mem::zeroed();
            av_channel_layout_default(&mut requested_layout, channels);
            let mut layout_list: *const c_void = ptr::null();
            let mut layout_count: i32 = 0;
            let mut chosen_layout: AVChannelLayout = core::mem::zeroed();
            if avcodec_get_supported_config(
                ptr::null(),
                audio_codec,
                AV_CODEC_CONFIG_CHANNEL_LAYOUT,
                0,
                &mut layout_list,
                &mut layout_count,
            ) >= 0
                && !layout_list.is_null()
                && layout_count > 0
            {
                let layouts = layout_list as *const AVChannelLayout;
                let mut exact = false;
                for i in 0..layout_count as usize {
                    if av_channel_layout_compare(&requested_layout, layouts.add(i)) == 0 {
                        av_channel_layout_copy(&mut chosen_layout, layouts.add(i));
                        exact = true;
                        break;
                    }
                }
                if !exact {
                    // Prefer the largest supported layout that fits within the
                    // requested one (downmix); otherwise the smallest.
                    let mut best: *const AVChannelLayout = ptr::null();
                    for i in 0..layout_count as usize {
                        let candidate = layouts.add(i);
                        let nb = (*candidate).nb_channels;
                        if nb <= channels && (best.is_null() || nb > (*best).nb_channels) {
                            best = candidate;
                        }
                    }
                    if best.is_null() {
                        best = layouts;
                        for i in 1..layout_count as usize {
                            if (*layouts.add(i)).nb_channels < (*best).nb_channels {
                                best = layouts.add(i);
                            }
                        }
                    }
                    av_channel_layout_copy(&mut chosen_layout, best);
                }
            } else {
                av_channel_layout_copy(&mut chosen_layout, &requested_layout);
            }
            av_channel_layout_uninit(&mut requested_layout);

            av_channel_layout_uninit(&mut (*audio_codec_ctx).ch_layout);
            (*audio_codec_ctx).ch_layout = chosen_layout;
            audio_out_channels = (*audio_codec_ctx).ch_layout.nb_channels;
            (*audio_codec_ctx).bit_rate = audio_bitrate as i64;

            if audio_out_channels <= 0
                || av_channel_layout_check(&(*audio_codec_ctx).ch_layout) == 0
            {
                avcodec_free_context(&mut audio_codec_ctx as *mut _);
                { free_codec_stats_in(codec_ctx); avcodec_free_context(&mut codec_ctx as *mut _); }
                avformat_free_context(fmt_ctx);
                return Err(format!(
                    "Failed to negotiate audio channel layout for codec '{}' ({} input channels)",
                    audio_codec_name, channels
                ));
            }

            if ((*(*fmt_ctx).oformat).flags as u32 & AVFMT_GLOBALHEADER) != 0 {
                (*audio_codec_ctx).flags |= AV_CODEC_FLAG_GLOBAL_HEADER as i32;
            }

            // Opt in to experimental codecs *before* the first open. The
            // native Opus encoder is flagged experimental; retrying after a
            // failed open does not work because FFmpeg's failure path
            // uninitializes the channel layout (nb_channels becomes 0), so
            // the second open fails with EINVAL regardless of the other
            // (preserved) fields.
            if ((*audio_codec).capabilities as u32 & AV_CODEC_CAP_EXPERIMENTAL) != 0 {
                (*audio_codec_ctx).strict_std_compliance = FF_COMPLIANCE_EXPERIMENTAL;
            }

            crate::log_debug!(
                "Audio encoder '{}' into '{}': {}ch/{}Hz -> {}ch/{}Hz sample_fmt={} bitrate={}",
                audio_codec_name,
                output_format_name(fmt_ctx),
                channels,
                sample_rate,
                audio_out_channels,
                target_sample_rate,
                sample_fmt,
                audio_bitrate
            );

            let err = avcodec_open2(audio_codec_ctx, audio_codec, ptr::null_mut());
            if err < 0 {
                let mut errbuf = [0i8; 256];
                av_strerror(err, errbuf.as_mut_ptr(), errbuf.len());
                let err_str = unsafe { std::ffi::CStr::from_ptr(errbuf.as_ptr()) }.to_string_lossy().into_owned();
                avcodec_free_context(&mut audio_codec_ctx as *mut _);
                { free_codec_stats_in(codec_ctx); avcodec_free_context(&mut codec_ctx as *mut _); }
                avformat_free_context(fmt_ctx);
                return Err(format!(
                    "Failed to open audio codec '{}': {} ({})",
                    audio_codec_name, err_str, err
                ));
            }
            crate::log_debug!(
                "Audio encoder '{}' opened: {}ch/{}Hz sample_fmt={} frame_size={} bitrate={}",
                audio_codec_name,
                audio_out_channels,
                (*audio_codec_ctx).sample_rate,
                (*audio_codec_ctx).sample_fmt,
                (*audio_codec_ctx).frame_size,
                (*audio_codec_ctx).bit_rate
            );

            if avcodec_parameters_from_context((*audio_stream).codecpar, audio_codec_ctx) < 0 {
                avcodec_free_context(&mut audio_codec_ctx as *mut _);
                { free_codec_stats_in(codec_ctx); avcodec_free_context(&mut codec_ctx as *mut _); }
                avformat_free_context(fmt_ctx);
                return Err("Failed to copy audio codec parameters".into());
            }

            // Resampler setup
            let mut in_ch_layout: AVChannelLayout = core::mem::zeroed();
            av_channel_layout_default(&mut in_ch_layout, channels);

            let mut out_ch_layout: AVChannelLayout = core::mem::zeroed();
            av_channel_layout_copy(&mut out_ch_layout, &(*audio_codec_ctx).ch_layout);

            let err = swr_alloc_set_opts2(
                &mut swr_ctx,
                &out_ch_layout,
                sample_fmt,
                target_sample_rate,
                &in_ch_layout,
                AV_SAMPLE_FMT_FLTP,
                sample_rate,
                0,
                ptr::null_mut()
            );

            av_channel_layout_uninit(&mut in_ch_layout);
            av_channel_layout_uninit(&mut out_ch_layout);

            if err < 0 || swr_ctx.is_null() || swr_init(swr_ctx) < 0 {
                if !swr_ctx.is_null() {
                    swr_free(&mut swr_ctx);
                }
                avcodec_free_context(&mut audio_codec_ctx as *mut _);
                { free_codec_stats_in(codec_ctx); avcodec_free_context(&mut codec_ctx as *mut _); }
                avformat_free_context(fmt_ctx);
                return Err("Failed to initialize audio resampler".into());
            }

            // PCM encoders report frame_size == 0; a zero frame size would
            // make the encode loop spin forever (len >= 0 is always true).
            audio_frame_size = if (*audio_codec_ctx).frame_size > 0 {
                (*audio_codec_ctx).frame_size as usize
            } else {
                1024
            };

            audio_frame = av_frame_alloc();
            (*audio_frame).format = sample_fmt;
            (*audio_frame).nb_samples = audio_frame_size as i32;
            av_channel_layout_copy(&mut (*audio_frame).ch_layout, &(*audio_codec_ctx).ch_layout);

            if av_frame_get_buffer(audio_frame, 0) < 0 {
                av_frame_free(&mut audio_frame as *mut _);
                swr_free(&mut swr_ctx);
                avcodec_free_context(&mut audio_codec_ctx as *mut _);
                { free_codec_stats_in(codec_ctx); avcodec_free_context(&mut codec_ctx as *mut _); }
                avformat_free_context(fmt_ctx);
                return Err("Failed to allocate audio frame buffer".into());
            }

            audio_buffer = vec![vec![0.0f32; 0]; audio_out_channels as usize];
        }

        // --- File I/O Setup ---
        if ((*(*fmt_ctx).oformat).flags as u32 & AVFMT_NOFILE) == 0
            && avio_open(&mut (*fmt_ctx).pb, c_output_path.as_ptr(), AVIO_FLAG_WRITE as i32) < 0 {
                if audio_enabled {
                    av_frame_free(&mut audio_frame as *mut _);
                    if !swr_ctx.is_null() {
                        swr_free(&mut swr_ctx);
                    }
                    avcodec_free_context(&mut audio_codec_ctx as *mut _);
                }
                { free_codec_stats_in(codec_ctx); avcodec_free_context(&mut codec_ctx as *mut _); }
                avformat_free_context(fmt_ctx);
                return Err("Failed to open output file".into());
            }

        let mut muxer_opts: *mut AVDictionary = ptr::null_mut();
        
        // Match Filtered Container Choices supporting AV1/VP9:
        // 0 -> Matroska Video (.mkv)
        // 1 -> MPEG-4 (.mp4) (Regular, faststart)
        // 2 -> Hybrid MP4 (.mp4) (Fragmented empty_moov)
        // 3 -> Fragmented MP4 (.mp4)
        // 4 -> QuickTime (.mov) (Regular, faststart)
        // 5 -> Hybrid MOV (.mov) (Fragmented empty_moov)
        // 6 -> Fragmented MOV (.mov)
        // Fragmented choices get delay_moov: with empty_moov alone movenc
        // freezes the moov (av1C/vpcc + edit list) at header time, before
        // software encoders have produced any extradata; delay_moov writes
        // it at the first fragment flush instead. Choice 2/5 ("Hybrid")
        // additionally sets hybrid_fragmented, which rewrites a complete
        // moov (with sample tables) at trailer time and hides the fragments
        // inside mdat, so non-fragment-aware players can open the file.
        let movflags: Option<&str> = if analyzing_pass {
            None
        } else {
            match container_choice {
                2 | 5 => Some("hybrid_fragmented+empty_moov+default_base_moof+frag_keyframe+delay_moov"),
                3 | 6 => Some("hybrid_fragmented+empty_moov+default_base_moof+frag_keyframe+delay_moov"),
                1 | 4 => Some("faststart"),
                _ => None,
            }
        };
        if let Some(flags) = movflags {
            let opt_key = CString::new("movflags").unwrap();
            let opt_val = CString::new(flags).unwrap();
            av_dict_set(&mut muxer_opts, opt_key.as_ptr(), opt_val.as_ptr(), 0);
        }
        // Animation loop count (0 = infinite) for GIF/WebP muxers.
        let loop_count = if is_gif {
            Some(gif_loop_count)
        } else if is_webp {
            Some(webp_loop_count)
        } else {
            None
        };
        if let Some(loop_n) = loop_count {
            let opt_key = CString::new("loop").unwrap();
            let opt_val = CString::new(format!("{}", loop_n.clamp(0, 65535))).unwrap();
            av_dict_set(&mut muxer_opts, opt_key.as_ptr(), opt_val.as_ptr(), 0);
        }

        (*stream).time_base = (*codec_ctx).time_base;
        (*stream).sample_aspect_ratio = (*codec_ctx).sample_aspect_ratio;
        if audio_enabled && !audio_stream.is_null() && !audio_codec_ctx.is_null() {
            (*audio_stream).time_base = (*audio_codec_ctx).time_base;
        }
        let write_header_res = avformat_write_header(fmt_ctx, &mut muxer_opts);
        av_dict_free(&mut muxer_opts);

        if write_header_res < 0 {
            let oformat_name = output_format_name(fmt_ctx);
            if audio_enabled {
                av_frame_free(&mut audio_frame as *mut _);
                if !swr_ctx.is_null() {
                    swr_free(&mut swr_ctx);
                }
                avcodec_free_context(&mut audio_codec_ctx as *mut _);
            }
            { free_codec_stats_in(codec_ctx); avcodec_free_context(&mut codec_ctx as *mut _); }
            if ((*(*fmt_ctx).oformat).flags as u32 & AVFMT_NOFILE) == 0 {
                avio_closep(&mut (*fmt_ctx).pb);
            }
            avformat_free_context(fmt_ctx);
            let mut errbuf = [0i8; 256];
            av_strerror(write_header_res, errbuf.as_mut_ptr(), errbuf.len());
            let err_str = unsafe { std::ffi::CStr::from_ptr(errbuf.as_ptr()) }.to_string_lossy().into_owned();
            return Err(format!(
                "Failed to write header of '{}' container: {} ({})",
                oformat_name,
                err_str,
                write_header_res
            ));
        }
        crate::log_debug!(
            "Output '{}' header written: container '{}', movflags '{}'",
            output_path,
            output_format_name(fmt_ctx),
            movflags.unwrap_or("(none)")
        );

        let src_fmt = if colorspace == 1 || colorspace == 2 {
            AV_PIX_FMT_BGRA64LE
        } else {
            AV_PIX_FMT_BGRA
        };

        // Use higher quality scaler for HDR (colorspace 1=Rec.2020 PQ, 2=Rec.2020 HLG)
        let sws_flag = if colorspace == 1 || colorspace == 2 {
            SWS_BICUBIC as i32
        } else {
            SWS_BILINEAR as i32
        };

        // swscale cannot write PAL8; for GIF it converts to a BGRA staging
        // buffer that is then quantized into the encoder's paletted frame.
        let sws_dst_fmt = if is_gif { AV_PIX_FMT_BGRA } else { dst_fmt };
        let sws_ctx = sws_getContext(
            width, height, src_fmt,
            width, height, sws_dst_fmt,
            sws_flag, ptr::null_mut(), ptr::null_mut(), ptr::null()
        );
        if sws_ctx.is_null() {
            if !codec_ctx.is_null() {
                { free_codec_stats_in(codec_ctx); avcodec_free_context(&mut codec_ctx); }
            }
            if !audio_codec_ctx.is_null() {
                avcodec_free_context(&mut audio_codec_ctx);
            }
            if !swr_ctx.is_null() {
                swr_free(&mut swr_ctx);
            }
            if !audio_frame.is_null() {
                av_frame_free(&mut audio_frame);
            }
            if !fmt_ctx.is_null() {
                if ((*(*fmt_ctx).oformat).flags as u32 & AVFMT_NOFILE) == 0 {
                    avio_closep(&mut (*fmt_ctx).pb);
                }
                avformat_free_context(fmt_ctx);
            }
            return Err(format!("sws_getContext failed: unsupported conversion {} -> {}", src_fmt, dst_fmt));
        }

        // swscale defaults to BT.601 coefficients even though we tag the stream
        // as BT.709 (SDR) or BT.2020 (HDR). Match the conversion to the tags.
        let color_space = if colorspace == 1 || colorspace == 2 {
            SWS_CS_BT2020
        } else {
            SWS_CS_ITU709
        };
        let coeffs = sws_getCoefficients(color_space as i32);
        if !coeffs.is_null() {
            sws_setColorspaceDetails(sws_ctx, coeffs, 0, coeffs, 0, 0, 1 << 16, 1 << 16);
        }

        // Declared before the macro: macro_rules hygiene resolves locals
        // captured by the macro body at its definition site.
        #[allow(unused_assignments)]
        let mut frame: *mut AVFrame = ptr::null_mut();
        #[allow(unused_assignments)]
        let mut pkt: *mut AVPacket = ptr::null_mut();

        // One cleanup path for every failure in this tail section.
        macro_rules! bail_cleanup {
            ($msg:expr) => {{
                if !pkt.is_null() {
                    av_packet_free(&mut pkt);
                }
                if !frame.is_null() {
                    av_frame_free(&mut frame);
                }
                if !sws_ctx.is_null() {
                    sws_freeContext(sws_ctx);
                }
                if !audio_frame.is_null() {
                    av_frame_free(&mut audio_frame);
                }
                if !swr_ctx.is_null() {
                    swr_free(&mut swr_ctx);
                }
                if !audio_codec_ctx.is_null() {
                    avcodec_free_context(&mut audio_codec_ctx);
                }
                if !codec_ctx.is_null() {
                    free_codec_stats_in(codec_ctx);
                    avcodec_free_context(&mut codec_ctx);
                }
                if !fmt_ctx.is_null() {
                    if ((*(*fmt_ctx).oformat).flags as u32 & AVFMT_NOFILE) == 0 {
                        avio_closep(&mut (*fmt_ctx).pb);
                    }
                    avformat_free_context(fmt_ctx);
                }
                return Err($msg);
            }};
        }

        frame = av_frame_alloc();
        if frame.is_null() {
            bail_cleanup!("Failed to allocate video frame".to_string());
        }
        (*frame).format = dst_fmt;
        (*frame).width = width;
        (*frame).height = height;
        if av_frame_get_buffer(frame, 32) < 0 {
            bail_cleanup!("Failed to allocate video frame buffer".to_string());
        }

        pkt = av_packet_alloc();
        if pkt.is_null() {
            bail_cleanup!("Failed to allocate video packet".to_string());
        }

        let temp_bgra64 = if let Some(elems) = hdr_elems {
            let mut v: Vec<u16> = Vec::new();
            if v.try_reserve_exact(elems).is_err() {
                bail_cleanup!(format!("Failed to allocate HDR temp buffer for {}x{}", width, height));
            }
            v.resize(elems, 0);
            v
        } else {
            Vec::new()
        };

        let gif_staging = if is_gif {
            let elems = (width as usize).saturating_mul(height as usize).saturating_mul(4);
            let mut v: Vec<u8> = Vec::new();
            if v.try_reserve_exact(elems).is_err() {
                bail_cleanup!(format!("Failed to allocate GIF staging buffer for {}x{}", width, height));
            }
            v.resize(elems, 0);
            v
        } else {
            Vec::new()
        };

        Ok(Self {
            fmt_ctx,
            codec_ctx,
            stream,
            sws_ctx,
            frame,
            pkt,
            video_pts: 0,
            colorspace,
            temp_bgra64,

            audio_codec_ctx,
            audio_stream,
            swr_ctx,
            audio_frame,
            audio_pts: 0,
            audio_out_channels,
            audio_in_sample_rate: sample_rate,
            audio_buffer,
            audio_sample_fmt,
            audio_frame_size,
            has_audio: audio_enabled,
            is_gif,
            gif_quantizer: None,
            // Slot 0 of the PAL8 palette is reserved for transparency.
            gif_max_colors: gif_max_colors.clamp(2, 255) as usize,
            gif_dither,
            gif_staging,
        })
    }

    /// Open a dedicated audio-only encoder/muxer (FLAC, Opus, or Ogg Opus).
    pub unsafe fn new_audio_only(
        output_path: &str,
        audio_codec_name: &str,
        container_choice: i32,
        sample_rate: i32,
        channels: i32,
        audio_bitrate: i32,
    ) -> Result<Self, String> {
        let c_output_path = CString::new(output_path).map_err(|_| "Invalid path")?;
        let c_audio_codec_name =
            CString::new(audio_codec_name).map_err(|_| "Invalid audio codec name")?;
        if sample_rate <= 0 || channels <= 0 {
            return Err(format!(
                "Invalid audio parameters: {} Hz, {} ch",
                sample_rate, channels
            ));
        }

        install_ffmpeg_log_callback();

        let c_format_name: Option<CString> = match container_choice {
            10 => Some(CString::new("flac").unwrap()),
            11 => Some(CString::new("opus").unwrap()),
            12 => Some(CString::new("ogg").unwrap()),
            _ => None,
        };

        let mut fmt_ctx: *mut AVFormatContext = ptr::null_mut();
        let alloc_res = avformat_alloc_output_context2(
            &mut fmt_ctx,
            ptr::null_mut(),
            c_format_name
                .as_ref()
                .map(|s| s.as_ptr())
                .unwrap_or(ptr::null()),
            c_output_path.as_ptr(),
        );
        if alloc_res < 0 || fmt_ctx.is_null() {
            return Err("Failed to allocate audio output context".into());
        }

        let audio_codec = avcodec_find_encoder_by_name(c_audio_codec_name.as_ptr());
        if audio_codec.is_null() {
            avformat_free_context(fmt_ctx);
            return Err(format!("Audio codec '{}' not found", audio_codec_name));
        }

        if let Err(e) =
            check_codec_supported_in_output(fmt_ctx, audio_codec, audio_codec_name, true)
        {
            avformat_free_context(fmt_ctx);
            return Err(e);
        }

        let audio_stream = avformat_new_stream(fmt_ctx, audio_codec);
        if audio_stream.is_null() {
            avformat_free_context(fmt_ctx);
            return Err("Failed to create audio stream".into());
        }
        (*audio_stream).id = ((*fmt_ctx).nb_streams - 1) as i32;

        let mut audio_codec_ctx = avcodec_alloc_context3(audio_codec);
        if audio_codec_ctx.is_null() {
            avformat_free_context(fmt_ctx);
            return Err("Failed to allocate audio codec context".into());
        }

        let mut sample_fmt = AV_SAMPLE_FMT_FLTP;
        let mut sample_fmt_list: *const c_void = ptr::null();
        let mut sample_fmt_count: i32 = 0;
        if avcodec_get_supported_config(
            ptr::null(),
            audio_codec,
            AV_CODEC_CONFIG_SAMPLE_FORMAT,
            0,
            &mut sample_fmt_list,
            &mut sample_fmt_count,
        ) >= 0
            && !sample_fmt_list.is_null()
            && sample_fmt_count > 0
        {
            let formats = sample_fmt_list as *const AVSampleFormat;
            let mut found_fltp = false;
            for i in 0..sample_fmt_count as usize {
                if *formats.add(i) == AV_SAMPLE_FMT_FLTP {
                    found_fltp = true;
                    break;
                }
            }
            sample_fmt = if found_fltp { AV_SAMPLE_FMT_FLTP } else { *formats };
        }

        let mut target_sample_rate = sample_rate;
        let mut rate_list: *const c_void = ptr::null();
        let mut rate_count: i32 = 0;
        if avcodec_get_supported_config(
            ptr::null(),
            audio_codec,
            AV_CODEC_CONFIG_SAMPLE_RATE,
            0,
            &mut rate_list,
            &mut rate_count,
        ) >= 0
            && !rate_list.is_null()
            && rate_count > 0
        {
            let rates = rate_list as *const i32;
            let mut best_rate = 0;
            for i in 0..rate_count as usize {
                let rate = *rates.add(i);
                if rate == sample_rate {
                    best_rate = rate;
                    break;
                }
                if best_rate == 0 || rate == 48000 {
                    best_rate = rate;
                }
            }
            if best_rate != 0 {
                target_sample_rate = best_rate;
            }
        }

        (*audio_codec_ctx).sample_fmt = sample_fmt;
        (*audio_codec_ctx).sample_rate = target_sample_rate;
        (*audio_codec_ctx).time_base = AVRational {
            num: 1,
            den: target_sample_rate,
        };

        let mut requested_layout: AVChannelLayout = core::mem::zeroed();
        av_channel_layout_default(&mut requested_layout, channels);
        let mut layout_list: *const c_void = ptr::null();
        let mut layout_count: i32 = 0;
        let mut chosen_layout: AVChannelLayout = core::mem::zeroed();
        if avcodec_get_supported_config(
            ptr::null(),
            audio_codec,
            AV_CODEC_CONFIG_CHANNEL_LAYOUT,
            0,
            &mut layout_list,
            &mut layout_count,
        ) >= 0
            && !layout_list.is_null()
            && layout_count > 0
        {
            let layouts = layout_list as *const AVChannelLayout;
            let mut exact = false;
            for i in 0..layout_count as usize {
                if av_channel_layout_compare(&requested_layout, layouts.add(i)) == 0 {
                    av_channel_layout_copy(&mut chosen_layout, layouts.add(i));
                    exact = true;
                    break;
                }
            }
            if !exact {
                let mut best: *const AVChannelLayout = ptr::null();
                for i in 0..layout_count as usize {
                    let candidate = layouts.add(i);
                    let nb = (*candidate).nb_channels;
                    if nb <= channels && (best.is_null() || nb > (*best).nb_channels) {
                        best = candidate;
                    }
                }
                if best.is_null() {
                    best = layouts;
                    for i in 1..layout_count as usize {
                        if (*layouts.add(i)).nb_channels < (*best).nb_channels {
                            best = layouts.add(i);
                        }
                    }
                }
                av_channel_layout_copy(&mut chosen_layout, best);
            }
        } else {
            av_channel_layout_copy(&mut chosen_layout, &requested_layout);
        }
        av_channel_layout_uninit(&mut requested_layout);

        av_channel_layout_uninit(&mut (*audio_codec_ctx).ch_layout);
        (*audio_codec_ctx).ch_layout = chosen_layout;
        let audio_out_channels = (*audio_codec_ctx).ch_layout.nb_channels;
        (*audio_codec_ctx).bit_rate = audio_bitrate as i64;

        if audio_out_channels <= 0
            || av_channel_layout_check(&(*audio_codec_ctx).ch_layout) == 0
        {
            avcodec_free_context(&mut audio_codec_ctx);
            avformat_free_context(fmt_ctx);
            return Err(format!(
                "Failed to negotiate audio channel layout for '{}' ({} input channels)",
                audio_codec_name, channels
            ));
        }

        if ((*(*fmt_ctx).oformat).flags as u32 & AVFMT_GLOBALHEADER) != 0 {
            (*audio_codec_ctx).flags |= AV_CODEC_FLAG_GLOBAL_HEADER as i32;
        }
        if ((*audio_codec).capabilities as u32 & AV_CODEC_CAP_EXPERIMENTAL) != 0 {
            (*audio_codec_ctx).strict_std_compliance = FF_COMPLIANCE_EXPERIMENTAL;
        }

        let err = avcodec_open2(audio_codec_ctx, audio_codec, ptr::null_mut());
        if err < 0 {
            let msg = format!(
                "Failed to open audio codec '{}': {} ({})",
                audio_codec_name,
                av_error_string(err),
                err
            );
            avcodec_free_context(&mut audio_codec_ctx);
            avformat_free_context(fmt_ctx);
            return Err(msg);
        }

        if avcodec_parameters_from_context((*audio_stream).codecpar, audio_codec_ctx) < 0 {
            avcodec_free_context(&mut audio_codec_ctx);
            avformat_free_context(fmt_ctx);
            return Err("Failed to copy audio codec parameters".into());
        }

        let mut swr_ctx: *mut SwrContext = ptr::null_mut();
        let mut in_ch_layout: AVChannelLayout = core::mem::zeroed();
        av_channel_layout_default(&mut in_ch_layout, channels);
        let mut out_ch_layout: AVChannelLayout = core::mem::zeroed();
        av_channel_layout_copy(&mut out_ch_layout, &(*audio_codec_ctx).ch_layout);
        let swr_err = swr_alloc_set_opts2(
            &mut swr_ctx,
            &out_ch_layout,
            sample_fmt,
            target_sample_rate,
            &in_ch_layout,
            AV_SAMPLE_FMT_FLTP,
            sample_rate,
            0,
            ptr::null_mut(),
        );
        av_channel_layout_uninit(&mut in_ch_layout);
        av_channel_layout_uninit(&mut out_ch_layout);
        if swr_err < 0 || swr_ctx.is_null() || swr_init(swr_ctx) < 0 {
            if !swr_ctx.is_null() {
                swr_free(&mut swr_ctx);
            }
            avcodec_free_context(&mut audio_codec_ctx);
            avformat_free_context(fmt_ctx);
            return Err("Failed to initialize audio resampler".into());
        }

        let audio_frame_size = if (*audio_codec_ctx).frame_size > 0 {
            (*audio_codec_ctx).frame_size as usize
        } else {
            1024
        };

        let mut audio_frame = av_frame_alloc();
        if audio_frame.is_null() {
            swr_free(&mut swr_ctx);
            avcodec_free_context(&mut audio_codec_ctx);
            avformat_free_context(fmt_ctx);
            return Err("Failed to allocate audio frame".into());
        }
        (*audio_frame).format = sample_fmt;
        (*audio_frame).nb_samples = audio_frame_size as i32;
        av_channel_layout_copy(&mut (*audio_frame).ch_layout, &(*audio_codec_ctx).ch_layout);
        if av_frame_get_buffer(audio_frame, 0) < 0 {
            av_frame_free(&mut audio_frame);
            swr_free(&mut swr_ctx);
            avcodec_free_context(&mut audio_codec_ctx);
            avformat_free_context(fmt_ctx);
            return Err("Failed to allocate audio frame buffer".into());
        }

        let mut pkt = av_packet_alloc();
        if pkt.is_null() {
            av_frame_free(&mut audio_frame);
            swr_free(&mut swr_ctx);
            avcodec_free_context(&mut audio_codec_ctx);
            avformat_free_context(fmt_ctx);
            return Err("Failed to allocate audio packet".into());
        }

        if ((*(*fmt_ctx).oformat).flags as u32 & AVFMT_NOFILE) == 0
            && avio_open(&mut (*fmt_ctx).pb, c_output_path.as_ptr(), AVIO_FLAG_WRITE as i32) < 0
        {
            av_packet_free(&mut pkt);
            av_frame_free(&mut audio_frame);
            swr_free(&mut swr_ctx);
            avcodec_free_context(&mut audio_codec_ctx);
            avformat_free_context(fmt_ctx);
            return Err("Failed to open output audio file".into());
        }

        (*audio_stream).time_base = (*audio_codec_ctx).time_base;
        let write_header_res = avformat_write_header(fmt_ctx, ptr::null_mut());
        if write_header_res < 0 {
            let oformat_name = output_format_name(fmt_ctx);
            av_packet_free(&mut pkt);
            av_frame_free(&mut audio_frame);
            swr_free(&mut swr_ctx);
            avcodec_free_context(&mut audio_codec_ctx);
            if ((*(*fmt_ctx).oformat).flags as u32 & AVFMT_NOFILE) == 0 {
                avio_closep(&mut (*fmt_ctx).pb);
            }
            avformat_free_context(fmt_ctx);
            return Err(format!(
                "Failed to write header of '{}' container: {} ({})",
                oformat_name,
                av_error_string(write_header_res),
                write_header_res
            ));
        }

        crate::log_debug!(
            "Audio-only encoder '{}' opened into '{}': {}ch/{}Hz -> {}ch/{}Hz bitrate={}",
            audio_codec_name,
            output_format_name(fmt_ctx),
            channels,
            sample_rate,
            audio_out_channels,
            target_sample_rate,
            audio_bitrate
        );

        Ok(Self {
            fmt_ctx,
            codec_ctx: ptr::null_mut(),
            stream: ptr::null_mut(),
            sws_ctx: ptr::null_mut(),
            frame: ptr::null_mut(),
            pkt,
            video_pts: 0,
            colorspace: 0,
            temp_bgra64: Vec::new(),

            audio_codec_ctx,
            audio_stream,
            swr_ctx,
            audio_frame,
            audio_pts: 0,
            audio_out_channels,
            audio_in_sample_rate: sample_rate,
            audio_buffer: vec![Vec::new(); audio_out_channels as usize],
            audio_sample_fmt: sample_fmt,
            audio_frame_size,
            has_audio: true,
            is_gif: false,
            gif_quantizer: None,
            gif_max_colors: 255,
            gif_dither: 0,
            gif_staging: Vec::new(),
        })
    }

    /// Drain all currently available packets from `codec_ctx` to the muxer.
    /// EAGAIN/EOF are success; any other receive error is reported.
    unsafe fn drain_packets(
        &mut self,
        codec_ctx: *mut AVCodecContext,
        stream: *mut AVStream,
        is_audio: bool,
    ) -> Result<(), String> {
        loop {
            let ret = avcodec_receive_packet(codec_ctx, self.pkt);
            if ret == 0 {
                if (*self.pkt).duration <= 0 {
                    (*self.pkt).duration = if is_audio {
                        self.audio_frame_size as i64
                    } else {
                        1
                    };
                }
                av_packet_rescale_ts(self.pkt, (*codec_ctx).time_base, (*stream).time_base);
                (*self.pkt).stream_index = (*stream).index;
                if av_interleaved_write_frame(self.fmt_ctx, self.pkt) < 0 {
                    av_packet_unref(self.pkt);
                    return Err("Failed to write packet".into());
                }
                av_packet_unref(self.pkt);
                continue;
            }
            if ret == AVERROR_EOF || ret == -libc::EAGAIN {
                return Ok(());
            }
            return Err(format!(
                "avcodec_receive_packet failed: {} ({})",
                av_error_string(ret),
                ret
            ));
        }
    }

    /// Send a frame, draining packets and retrying on EAGAIN (encoders with
    /// B-frames/lookahead have bounded internal queues).
    unsafe fn send_and_drain(
        &mut self,
        codec_ctx: *mut AVCodecContext,
        stream: *mut AVStream,
        frame: *mut AVFrame,
        is_audio: bool,
    ) -> Result<(), String> {
        loop {
            let ret = avcodec_send_frame(codec_ctx, frame);
            if ret == 0 {
                break;
            }
            if ret == -libc::EAGAIN {
                self.drain_packets(codec_ctx, stream, is_audio)?;
                continue;
            }
            return Err(format!(
                "avcodec_send_frame failed: {} ({})",
                av_error_string(ret),
                ret
            ));
        }
        self.drain_packets(codec_ctx, stream, is_audio)
    }

    pub unsafe fn encode_frame(
        &mut self,
        video_data: Option<(&[u8], i32)>,
        audio_data: Option<&[Vec<f32>]>,
    ) -> Result<(), String> {
        if let Some((bgra_data, row_bytes)) = video_data {
            let mut src_data: [*const u8; 4] = [ptr::null(); 4];
            let mut src_linesize: [i32; 4] = [0; 4];
            
            let height = (*self.codec_ctx).height;
            if row_bytes <= 0 || height <= 0 {
                return Err("Invalid video frame geometry".into());
            }
            if self.colorspace == 1 || self.colorspace == 2 {
                let width = (*self.codec_ctx).width;
                let row_bytes = row_bytes.max(0) as usize;
                if row_bytes == 0 {
                    return Err("Invalid row bytes for HDR frame".into());
                }
                // The PPix row stride can be larger than width * 4 * sizeof(f32);
                // convert row by row instead of treating the buffer as packed.
                let row_f32 = (row_bytes / std::mem::size_of::<f32>())
                    .min((width as usize).saturating_mul(4));
                for row in 0..height as usize {
                    let src = core::slice::from_raw_parts(
                        bgra_data.as_ptr().add(row * row_bytes) as *const f32,
                        row_f32,
                    );
                    let dst_start = row * (width as usize) * 4;
                    let dst = &mut self.temp_bgra64[dst_start..dst_start + (width as usize) * 4];
                    crate::plugin::shared::f32_to_bgra64(src, dst);
                    if row_f32 < (width as usize) * 4 {
                        dst[row_f32..].fill(0);
                    }
                }

                // Flip vertically for HDR: point to start of last row and use negative stride
                let stride = width.saturating_mul(8);
                src_data[0] = self.temp_bgra64.as_ptr().add(((height - 1) as usize).saturating_mul(width as usize).saturating_mul(4)) as *const u8;
                src_linesize[0] = -stride;
            } else {
                // Flip vertically for SDR: point to start of last row and use negative stride
                src_data[0] = bgra_data
                    .as_ptr()
                    .add((height as usize - 1) * row_bytes as usize);
                src_linesize[0] = -row_bytes;
            }

            // The encoder may still hold a reference to the previous frame's
            // buffer; never overwrite it in place.
            if av_frame_make_writable(self.frame) < 0 {
                return Err("Failed to make video frame writable".into());
            }

            let scale_res = if self.is_gif {
                // swscale cannot write PAL8: convert to the BGRA staging
                // buffer, quantize, then fill the encoder's paletted frame.
                let width = (*self.codec_ctx).width.max(1) as usize;
                let mut dst_data: [*mut u8; 4] =
                    [self.gif_staging.as_mut_ptr(), ptr::null_mut(), ptr::null_mut(), ptr::null_mut()];
                let mut dst_linesize: [i32; 4] = [(width * 4) as i32, 0, 0, 0];
                sws_scale(
                    self.sws_ctx,
                    src_data.as_ptr(),
                    src_linesize.as_ptr(),
                    0,
                    height,
                    dst_data.as_mut_ptr(),
                    dst_linesize.as_mut_ptr(),
                )
            } else {
                sws_scale(
                    self.sws_ctx,
                    src_data.as_ptr(),
                    src_linesize.as_ptr(),
                    0,
                    height,
                    (*self.frame).data.as_mut_ptr(),
                    (*self.frame).linesize.as_mut_ptr(),
                )
            };
            if scale_res < 0 {
                return Err(format!(
                    "sws_scale failed: {} ({})",
                    av_error_string(scale_res),
                    scale_res
                ));
            }

            // GIF: quantize the staged BGRA frame onto a fixed palette built
            // from the first frame (median cut + configured dithering), then
            // write it in a format the gif encoder accepts.
            if self.is_gif {
                let gw = (*self.frame).width as usize;
                let gh = (*self.frame).height as usize;
                let stride = gw.saturating_mul(4);
                if gw == 0 || gh == 0 || self.gif_staging.len() < stride.saturating_mul(gh) {
                    return Err("GIF staging buffer too small".into());
                }
                let staging = self.gif_staging.as_mut_ptr();
                // Rebuild the palette from every frame: a single palette taken
                // from frame 0 (often a fade/title card) makes the whole GIF
                // look washed out or gray. Frames whose palette differs from
                // the first get a local palette from the gif encoder.
                let step_x = (gw / 64).max(1);
                let step_y = (gh / 64).max(1);
                let mut samples: Vec<[u8; 3]> = Vec::new();
                for y in (0..gh).step_by(step_y) {
                    for x in (0..gw).step_by(step_x) {
                        let px = staging.add(y * stride + x * 4);
                        if *px.add(3) >= 128 {
                            samples.push([*px.add(2), *px.add(1), *px]);
                        }
                    }
                }
                let palette = crate::exporter::gif::median_cut_palette(&samples, self.gif_max_colors);
                if let Some(q) = self.gif_quantizer.as_mut() {
                    if q.palette() != palette.as_slice() {
                        q.set_palette(palette);
                    }
                } else {
                    self.gif_quantizer = Some(crate::exporter::gif::PaletteQuantizer::new(
                        palette,
                        self.gif_dither,
                    ));
                }
                if let Some(q) = self.gif_quantizer.as_mut() {
                    q.process_frame(staging, gw, gh, stride);
                    match (*self.codec_ctx).pix_fmt {
                        AV_PIX_FMT_PAL8 => {
                            let indices = (*self.frame).data[0];
                            let palette = (*self.frame).data[1] as *mut u32;
                            let out_stride = (*self.frame).linesize[0].max(0) as usize;
                            if indices.is_null() || palette.is_null() || out_stride < gw {
                                return Err("GIF PAL8 frame buffers are invalid".into());
                            }
                            q.write_pal8(staging, gw, gh, stride, indices, out_stride, palette);
                        }
                        AV_PIX_FMT_RGB8 | AV_PIX_FMT_BGR8 => {
                            let out = (*self.frame).data[0];
                            let out_stride = (*self.frame).linesize[0].max(0) as usize;
                            if out.is_null() || out_stride < gw {
                                return Err("GIF packed frame buffers are invalid".into());
                            }
                            q.write_packed8(
                                staging,
                                gw,
                                gh,
                                stride,
                                out,
                                out_stride,
                                (*self.codec_ctx).pix_fmt == AV_PIX_FMT_BGR8,
                            );
                        }
                        fmt => return Err(format!("Unsupported GIF pixel format {}", fmt)),
                    }
                }
            }

            (*self.frame).pts = self.video_pts;
            // Duration in codec time_base units (1 tick = 1 frame at 1/fps).
            // Required by libwebp_anim/gif encoders to compute per-frame delays.
            (*self.frame).duration = 1;
            self.video_pts += 1;

            self.send_and_drain(self.codec_ctx, self.stream, self.frame, false)?;
        }

        if let Some(audio_samples) = audio_data
            && self.has_audio && !self.audio_codec_ctx.is_null() && !self.swr_ctx.is_null() {
                self.resample_and_buffer_audio(audio_samples)?;

                let frame_size = self.audio_frame_size;
                while !self.audio_buffer.is_empty() && self.audio_buffer[0].len() >= frame_size {
                    if av_frame_make_writable(self.audio_frame) < 0 {
                        return Err("Failed to make audio frame writable".into());
                    }
                    self.fill_audio_frame(frame_size)?;

                    (*self.audio_frame).pts = self.audio_pts;
                    self.audio_pts += frame_size as i64;

                    self.send_and_drain(self.audio_codec_ctx, self.audio_stream, self.audio_frame, true)?;

                    for ch in 0..self.audio_out_channels as usize {
                        self.audio_buffer[ch].drain(0..frame_size);
                    }
                }
            }

        Ok(())
    }

    unsafe fn resample_and_buffer_audio(&mut self, audio_samples: &[Vec<f32>]) -> Result<(), String> {
        let nb_samples = audio_samples[0].len();
        if nb_samples == 0 {
            return Ok(());
        }

        let mut in_ptrs: Vec<*const u8> = audio_samples.iter().map(|ch| ch.as_ptr() as *const u8).collect();
        let max_out_samples = swr_get_out_samples(self.swr_ctx, nb_samples as i32);
        if max_out_samples <= 0 {
            return Ok(());
        }

        let channels = self.audio_out_channels as usize;
        let planar = av_sample_fmt_is_planar(self.audio_sample_fmt) != 0;

        if planar {
            // swr writes raw samples in the encoder's planar format; decode
            // per format instead of reinterpreting bytes as f32 (FLAC is
            // S16P/S32P planar and would otherwise become garbage audio).
            let bytes_per_sample = av_get_bytes_per_sample(self.audio_sample_fmt) as usize;
            let mut out_buffers: Vec<Vec<u8>> =
                vec![vec![0u8; max_out_samples as usize * bytes_per_sample]; channels];
            let mut out_ptrs: Vec<*mut u8> = out_buffers.iter_mut().map(|ch| ch.as_mut_ptr()).collect();

            let converted = swr_convert(
                self.swr_ctx,
                out_ptrs.as_mut_ptr(),
                max_out_samples,
                in_ptrs.as_mut_ptr(),
                nb_samples as i32,
            );
            if converted < 0 {
                return Err(format!("Audio resampling failed: {}", converted));
            }
            let n = converted as usize;
            for ch in 0..channels {
                match self.audio_sample_fmt {
                    AV_SAMPLE_FMT_FLTP => {
                        let data = out_buffers[ch].as_ptr() as *const f32;
                        let slice = core::slice::from_raw_parts(data, n);
                        self.buffer_audio_samples(ch, slice);
                    }
                    AV_SAMPLE_FMT_S16P => {
                        let data = out_buffers[ch].as_ptr() as *const i16;
                        let floats: Vec<f32> =
                            (0..n).map(|i| unsafe { *data.add(i) } as f32 / 32768.0).collect();
                        self.buffer_audio_samples(ch, &floats);
                    }
                    AV_SAMPLE_FMT_S32P => {
                        let data = out_buffers[ch].as_ptr() as *const i32;
                        let floats: Vec<f32> =
                            (0..n).map(|i| unsafe { *data.add(i) } as f32 / 2147483648.0).collect();
                        self.buffer_audio_samples(ch, &floats);
                    }
                    fmt => {
                        return Err(format!("Unsupported planar audio sample format: {}", fmt));
                    }
                }
            }
        } else {
            // Packed output: swr writes interleaved samples into out[0].
            let bytes_per_sample = av_get_bytes_per_sample(self.audio_sample_fmt) as usize;
            let mut interleaved = vec![0u8; max_out_samples as usize * channels * bytes_per_sample];
            let mut out_ptrs: Vec<*mut u8> = vec![ptr::null_mut(); channels];
            out_ptrs[0] = interleaved.as_mut_ptr();

            let converted = swr_convert(
                self.swr_ctx,
                out_ptrs.as_mut_ptr(),
                max_out_samples,
                in_ptrs.as_mut_ptr(),
                nb_samples as i32,
            );
            if converted < 0 {
                return Err(format!("Audio resampling failed: {}", converted));
            }

            let n = converted as usize;
            let mut converted_channels: Vec<Vec<f32>> = vec![Vec::with_capacity(n); channels];
            match self.audio_sample_fmt {
                AV_SAMPLE_FMT_FLT => {
                    let data = interleaved.as_ptr() as *const f32;
                    for i in 0..n {
                        for ch in 0..channels {
                            converted_channels[ch].push(*data.add(i * channels + ch));
                        }
                    }
                }
                AV_SAMPLE_FMT_S16 => {
                    let data = interleaved.as_ptr() as *const i16;
                    for i in 0..n {
                        for ch in 0..channels {
                            converted_channels[ch].push(*data.add(i * channels + ch) as f32 / 32768.0);
                        }
                    }
                }
                AV_SAMPLE_FMT_S32 => {
                    let data = interleaved.as_ptr() as *const i32;
                    for i in 0..n {
                        for ch in 0..channels {
                            converted_channels[ch].push(*data.add(i * channels + ch) as f32 / 2147483648.0);
                        }
                    }
                }
                fmt => return Err(format!("Unsupported packed audio sample format: {}", fmt)),
            }
            for ch in 0..channels {
                self.buffer_audio_samples(ch, &converted_channels[ch]);
            }
        }

        Ok(())
    }

    fn buffer_audio_samples(&mut self, channel: usize, samples: &[f32]) {
        // Prevent unbounded audio buffer growth: cap at 2 seconds of audio (96000 samples at 48kHz)
        const MAX_BUFFER_SAMPLES: usize = 96000;
        let new_len = self.audio_buffer[channel].len() + samples.len();
        if new_len > MAX_BUFFER_SAMPLES {
            // Clamp: drop_count can exceed the current length if a single
            // chunk is larger than the cap.
            let drop_count = (new_len - MAX_BUFFER_SAMPLES).min(self.audio_buffer[channel].len());
            self.audio_buffer[channel].drain(0..drop_count);
            // Dropped samples shift the timeline: advance PTS to stay in sync.
            self.audio_pts += drop_count as i64;
            crate::log_debug!(
                "audio buffer cap: dropped {} samples on channel {} (PTS realigned)",
                drop_count,
                channel
            );
        }
        self.audio_buffer[channel].extend_from_slice(samples);
    }

    unsafe fn fill_audio_frame(&mut self, samples: usize) -> Result<(), String> {
        let channels = self.audio_out_channels as usize;
        // Planar planes live in extended_data for >8 channels; data[] only
        // holds the first 8 pointers. Fall back to data[ch] when extended_data
        // is absent and the channel index is in range.
        let plane_ptr = |ch: usize| -> *mut u8 {
            let frame = self.audio_frame;
            if !(*frame).extended_data.is_null() {
                *(*frame).extended_data.add(ch)
            } else if ch < 8 {
                (*frame).data[ch]
            } else {
                ptr::null_mut()
            }
        };
        match self.audio_sample_fmt {
            AV_SAMPLE_FMT_FLTP => {
                for ch in 0..channels {
                    let dest = plane_ptr(ch) as *mut f32;
                    if dest.is_null() {
                        return Err(format!("Audio frame plane {} is null (FLTP)", ch));
                    }
                    ptr::copy_nonoverlapping(self.audio_buffer[ch].as_ptr(), dest, samples);
                }
            }
            AV_SAMPLE_FMT_FLT => {
                let dest = (*self.audio_frame).data[0] as *mut f32;
                for i in 0..samples {
                    for ch in 0..channels {
                        *dest.add(i * channels + ch) = self.audio_buffer[ch][i];
                    }
                }
            }
            AV_SAMPLE_FMT_S16 => {
                let dest = (*self.audio_frame).data[0] as *mut i16;
                for i in 0..samples {
                    for ch in 0..channels {
                        *dest.add(i * channels + ch) =
                            (self.audio_buffer[ch][i].clamp(-1.0, 1.0) * 32767.0) as i16;
                    }
                }
            }
            AV_SAMPLE_FMT_S16P => {
                for ch in 0..channels {
                    let dest = plane_ptr(ch) as *mut i16;
                    if dest.is_null() {
                        return Err(format!("Audio frame plane {} is null (S16P)", ch));
                    }
                    for i in 0..samples {
                        *dest.add(i) =
                            (self.audio_buffer[ch][i].clamp(-1.0, 1.0) * 32767.0) as i16;
                    }
                }
            }
            AV_SAMPLE_FMT_S32P => {
                for ch in 0..channels {
                    let dest = plane_ptr(ch) as *mut i32;
                    if dest.is_null() {
                        return Err(format!("Audio frame plane {} is null (S32P)", ch));
                    }
                    for i in 0..samples {
                        *dest.add(i) =
                            (self.audio_buffer[ch][i].clamp(-1.0, 1.0) * 2147483647.0) as i32;
                    }
                }
            }
            AV_SAMPLE_FMT_S32 => {
                let dest = (*self.audio_frame).data[0] as *mut i32;
                if dest.is_null() {
                    return Err("Audio frame packed plane is null (S32)".into());
                }
                for i in 0..samples {
                    for ch in 0..channels {
                        *dest.add(i * channels + ch) =
                            (self.audio_buffer[ch][i].clamp(-1.0, 1.0) * 2147483647.0) as i32;
                    }
                }
            }
            fmt => {
                return Err(format!(
                    "Unsupported audio sample format for frame fill: {}",
                    fmt
                ));
            }
        }
        Ok(())
    }

    pub unsafe fn finish(&mut self) -> Result<(), String> {
        if !self.codec_ctx.is_null() {
            self.send_and_drain(self.codec_ctx, self.stream, ptr::null_mut(), false)?;
        }

        if self.has_audio && !self.audio_codec_ctx.is_null() {
            // Flush whatever is left in the audio buffer. Fixed-size codecs
            // (AAC/Opus) need zero padding; PCM reports frame_size == 0 and
            // accepts a partial frame, so don't append silence for it.
            loop {
                let remaining = if self.audio_buffer.is_empty() { 0 } else { self.audio_buffer[0].len() };
                if remaining == 0 {
                    break;
                }
                let fixed_frame_size = (*self.audio_codec_ctx).frame_size > 0;
                let samples = if fixed_frame_size {
                    // Pad only when short; resize() would truncate a longer
                    // remainder and silently discard samples.
                    for ch in 0..self.audio_out_channels as usize {
                        if self.audio_buffer[ch].len() < self.audio_frame_size {
                            self.audio_buffer[ch].resize(self.audio_frame_size, 0.0);
                        }
                    }
                    self.audio_frame_size
                } else {
                    remaining.min(self.audio_frame_size)
                };

                if av_frame_make_writable(self.audio_frame) < 0 {
                    return Err("Failed to make audio frame writable".into());
                }
                (*self.audio_frame).nb_samples = samples as i32;
                self.fill_audio_frame(samples)?;
                (*self.audio_frame).pts = self.audio_pts;
                self.audio_pts += samples as i64;

                self.send_and_drain(self.audio_codec_ctx, self.audio_stream, self.audio_frame, true)?;

                for ch in 0..self.audio_out_channels as usize {
                    self.audio_buffer[ch].drain(0..samples);
                }
            }

            self.send_and_drain(self.audio_codec_ctx, self.audio_stream, ptr::null_mut(), true)?;
        }

        if av_write_trailer(self.fmt_ctx) < 0 {
            return Err("Failed to write trailer".into());
        }
        Ok(())
    }

    pub fn has_audio(&self) -> bool {
        self.has_audio
    }

    pub fn get_stats_out(&self) -> Vec<u8> {
        unsafe {
            if !self.codec_ctx.is_null() && !(*self.codec_ctx).stats_out.is_null() {
                let c_str = std::ffi::CStr::from_ptr((*self.codec_ctx).stats_out);
                c_str.to_bytes().to_vec()
            } else {
                Vec::new()
            }
        }
    }
}

impl Drop for FFmpegEncoder {
    fn drop(&mut self) {
        unsafe {
            if !self.codec_ctx.is_null() {
                // avcodec_free_context does not free stats_in (it is owned by
                // the caller), so release the 2-pass stats buffer we allocated.
                if !(*self.codec_ctx).stats_in.is_null() {
                    av_free((*self.codec_ctx).stats_in as *mut c_void);
                    (*self.codec_ctx).stats_in = ptr::null_mut();
                }
                avcodec_free_context(&mut self.codec_ctx);
            }
            if !self.audio_codec_ctx.is_null() {
                avcodec_free_context(&mut self.audio_codec_ctx);
            }
            if !self.fmt_ctx.is_null() {
                if ((*(*self.fmt_ctx).oformat).flags as u32 & AVFMT_NOFILE) == 0 {
                    avio_closep(&mut (*self.fmt_ctx).pb);
                }
                avformat_free_context(self.fmt_ctx);
            }
            if !self.sws_ctx.is_null() {
                sws_freeContext(self.sws_ctx);
            }
            if !self.swr_ctx.is_null() {
                swr_free(&mut self.swr_ctx);
            }
            if !self.frame.is_null() {
                av_frame_free(&mut self.frame);
            }
            if !self.audio_frame.is_null() {
                av_frame_free(&mut self.audio_frame);
            }
            if !self.pkt.is_null() {
                av_packet_free(&mut self.pkt);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svt_preset_mapping_covers_range_monotonically() {
        let mapped: Vec<i32> = (0..=6).map(|p| svt_preset_str(p).parse().unwrap()).collect();
        assert_eq!(mapped, vec![13, 11, 10, 8, 6, 4, 1]);
        assert!(mapped.iter().all(|v| (0..=13).contains(v)));
        assert_eq!(svt_preset_str(99), "1");
        assert_eq!(svt_preset_str(-1), "1");
    }

    /// End-to-end ProRes encode with the real FFmpeg libraries. Ignored by
    /// default because `SKIP_FFMPEG_BUILD=1` links stubs (CI); run locally
    /// with `cargo test --release -- --ignored prores_export`.
    #[test]
    #[ignore = "requires a real FFmpeg build (no SKIP_FFMPEG_BUILD)"]
    fn prores_export_roundtrip_with_real_ffmpeg() {
        unsafe {
            let out = std::env::temp_dir().join(format!("nukeav_prores_{}.mov", std::process::id()));
            let path = out.to_str().expect("temp path is UTF-8");
            let mut enc = FFmpegEncoder::new(
                path,
                "prores_ks",
                320,
                240,
                30000,
                1001,
                1,
                1,
                10_000_000,
                0.0,
                false,
                "aac",
                48000,
                2,
                0,
                0,
                128_000,
                33,
                3, // 422 HQ
                -1,
                -1,
                0,
                4,
                0,
                0,
                true,
                true,
                2,
                0,
                4, // QuickTime .mov
                0.0,
                "",
                0,
                None,
                false,
                256,
                0,
                0,
                80.0,
                false,
                0,
                0,
                0,
            )
            .expect("ProRes encoder should open");

            let frame: Vec<u8> = (0..320 * 240)
                .flat_map(|i| {
                    let v = (i % 251) as u8;
                    [v, v.wrapping_mul(3), v.wrapping_mul(7), 255]
                })
                .collect();
            for _ in 0..2 {
                enc.encode_frame(Some((&frame, 320 * 4)), None)
                    .expect("encode frame");
            }
            enc.finish().expect("finish");

            let size = std::fs::metadata(&out).expect("output file exists").len();
            assert!(size > 1000, "output too small: {size}");

            let c_path = std::ffi::CString::new(path).unwrap();
            let mut fmt_ctx: *mut AVFormatContext = ptr::null_mut();
            assert_eq!(avformat_open_input(&mut fmt_ctx, c_path.as_ptr(), ptr::null_mut(), ptr::null_mut()), 0);
            assert!(!fmt_ctx.is_null());
            assert!(avformat_find_stream_info(fmt_ctx, ptr::null_mut()) >= 0);
            assert!((*fmt_ctx).nb_streams >= 1);
            let stream = *(*fmt_ctx).streams;
            assert_eq!((*(*stream).codecpar).codec_id, AV_CODEC_ID_PRORES);
            avformat_close_input(&mut fmt_ctx);
            let _ = std::fs::remove_file(&out);
        }
    }

    /// End-to-end GIF encode with the real FFmpeg libraries (PAL8 path).
    /// Run locally with `cargo test --release -- --ignored gif_export`.
    #[test]
    #[ignore = "requires a real FFmpeg build (no SKIP_FFMPEG_BUILD)"]
    fn gif_export_pal8_with_real_ffmpeg() {
        unsafe {
            let out = std::env::temp_dir().join(format!("nukeav_gif_{}.gif", std::process::id()));
            let path = out.to_str().expect("temp path is UTF-8");
            let mut enc = FFmpegEncoder::new(
                path,
                "gif",
                64,
                48,
                25,
                1,
                1,
                1,
                0,
                0.0,
                false,
                "aac",
                48000,
                2,
                0,
                0,
                128_000,
                33,
                -1,
                -1,
                -1,
                0,
                4,
                0,
                0,
                true,
                true,
                2,
                0,
                1,
                0.0,
                "",
                0,
                None,
                false,
                16,
                0,
                0,
                80.0,
                false,
                0,
                0,
                0,
            )
            .expect("GIF encoder should open");

            let frame: Vec<u8> = (0..64 * 48)
                .flat_map(|i| {
                    let v = (i % 200) as u8;
                    [v, v.wrapping_mul(2), v.wrapping_mul(5), if i % 7 == 0 { 0 } else { 255 }]
                })
                .collect();
            for _ in 0..2 {
                enc.encode_frame(Some((&frame, 64 * 4)), None)
                    .expect("encode GIF frame");
            }
            enc.finish().expect("finish GIF");

            let bytes = std::fs::read(&out).expect("GIF output exists");
            assert!(bytes.len() > 100, "GIF output too small: {}", bytes.len());
            assert!(
                bytes.starts_with(b"GIF89a") || bytes.starts_with(b"GIF87a"),
                "not a GIF file: {:?}",
                &bytes[..6.min(bytes.len())]
            );
            let _ = std::fs::remove_file(&out);
        }
    }

    /// Regression for Issue #4: the palette used to be frozen from the first
    /// frame, so a gray first frame made every later colorful frame gray.
    /// Run locally with `cargo test --release -- --ignored gif_palette`.
    #[test]
    #[ignore = "requires a real FFmpeg build (no SKIP_FFMPEG_BUILD)"]
    fn gif_palette_tracks_frame_colors_with_real_ffmpeg() {
        unsafe {
            let out = std::env::temp_dir().join(format!("nukeav_gif_palette_{}.gif", std::process::id()));
            let path = out.to_str().expect("temp path is UTF-8");
            let mut enc = FFmpegEncoder::new(
                path, "gif", 32, 32, 25, 1, 1, 1, 0, 0.0, false, "aac", 48000, 2, 0, 0,
                128_000, 33, -1, -1, -1, 0, 4, 0, 0, true, true, 2, 0, 1, 0.0, "", 0, None,
                false, 32, 0, 0, 80.0, false, 0, 0, 0,
            )
            .expect("GIF encoder should open");

            let gray: Vec<u8> = [128u8, 128, 128, 255].repeat(32 * 32);
            let red: Vec<u8> = [0u8, 0, 255, 255].repeat(32 * 32); // BGRA red
            enc.encode_frame(Some((&gray, 32 * 4)), None).expect("encode gray frame");
            enc.encode_frame(Some((&red, 32 * 4)), None).expect("encode red frame");
            enc.finish().expect("finish GIF");

            let bytes = std::fs::read(&out).expect("GIF output exists");
            let _ = std::fs::remove_file(&out);
            assert_eq!(&bytes[..6], b"GIF89a");

            // Walk the GIF blocks and inspect the second image's palette.
            let packed = bytes[10];
            let mut pos = 13;
            if packed & 0x80 != 0 {
                pos += 3 << ((packed & 7) + 1);
            }
            let mut image = 0;
            let mut second_has_local = false;
            let mut second_has_red = false;
            while pos < bytes.len() {
                match bytes[pos] {
                    // Extension: label + sub-blocks.
                    0x21 => {
                        pos += 2;
                        while pos < bytes.len() && bytes[pos] != 0 {
                            pos += 1 + bytes[pos] as usize;
                        }
                        pos += 1;
                    }
                    // Image descriptor: 9 bytes, optional local table, LZW.
                    0x2C => {
                        let img_packed = bytes[pos + 9];
                        pos += 10;
                        image += 1;
                        if img_packed & 0x80 != 0 {
                            let entries = 1usize << ((img_packed & 7) + 1);
                            if image == 2 {
                                second_has_local = true;
                            }
                            for i in 0..entries {
                                let (r, g, b) =
                                    (bytes[pos + i * 3], bytes[pos + i * 3 + 1], bytes[pos + i * 3 + 2]);
                                if image == 2 && r > 180 && g < 80 && b < 80 {
                                    second_has_red = true;
                                }
                            }
                            pos += entries * 3;
                        }
                        pos += 1; // LZW minimum code size
                        while pos < bytes.len() && bytes[pos] != 0 {
                            pos += 1 + bytes[pos] as usize;
                        }
                        pos += 1;
                    }
                    0x3B => break,
                    _ => break,
                }
            }
            assert_eq!(image, 2, "expected two image blocks");
            assert!(second_has_local, "second frame must carry a local palette");
            assert!(second_has_red, "second frame palette must contain red");
        }
    }

    #[test]
    fn gif_pix_fmt_is_never_bgra() {
        // Exact list FFmpeg 9's gif encoder reports (NukeAV_debug.log).
        let gif_supported = [
            AV_PIX_FMT_RGB8,
            AV_PIX_FMT_BGR8,
            AV_PIX_FMT_RGB4_BYTE,
            AV_PIX_FMT_BGR4_BYTE,
            AV_PIX_FMT_GRAY8,
            AV_PIX_FMT_PAL8,
        ];
        assert_eq!(select_gif_pix_fmt(&gif_supported), AV_PIX_FMT_PAL8);
        for supported in [
            gif_supported.to_vec(),
            vec![AV_PIX_FMT_RGB8, AV_PIX_FMT_GRAY8],
            vec![AV_PIX_FMT_BGR8],
            vec![],
        ] {
            let chosen = select_gif_pix_fmt(&supported);
            assert_ne!(chosen, AV_PIX_FMT_BGRA, "supported {supported:?}");
            assert!(matches!(
                chosen,
                AV_PIX_FMT_PAL8 | AV_PIX_FMT_RGB8 | AV_PIX_FMT_BGR8
            ));
        }
        // Packed fallback only when PAL8 is unavailable.
        assert_eq!(
            select_gif_pix_fmt(&[AV_PIX_FMT_GRAY8, AV_PIX_FMT_BGR8]),
            AV_PIX_FMT_BGR8
        );
    }

    /// Sum of GIF Graphic Control Extension delays, in centiseconds.
    fn gif_gce_delay_cs(bytes: &[u8]) -> u32 {
        let mut pos = 13;
        let packed = bytes[10];
        if packed & 0x80 != 0 {
            pos += 3 << ((packed & 7) + 1);
        }
        let mut total = 0u32;
        while pos + 1 < bytes.len() {
            match bytes[pos] {
                0x21 => {
                    // Extension introducer: label, then sub-blocks.
                    let label = bytes[pos + 1];
                    let mut q = pos + 2;
                    if label == 0xF9 && q < bytes.len() {
                        // GCE: block size 4, packed, delay(2 LE), transparent index.
                        let size = bytes[q] as usize;
                        if size >= 4 && q + 4 < bytes.len() {
                            total += bytes[q + 2] as u32 | ((bytes[q + 3] as u32) << 8);
                        }
                        q += 1 + size;
                    }
                    while q < bytes.len() && bytes[q] != 0 {
                        q += 1 + bytes[q] as usize;
                    }
                    pos = q + 1;
                }
                0x2C => {
                    pos += 9;
                    let img_packed = bytes[pos];
                    pos += 1;
                    if img_packed & 0x80 != 0 {
                        pos += 3 << ((img_packed & 7) + 1);
                    }
                    pos += 1;
                    while pos < bytes.len() && bytes[pos] != 0 {
                        pos += 1 + bytes[pos] as usize;
                    }
                    pos += 1;
                }
                0x3B => break,
                _ => break,
            }
        }
        total
    }

    /// Sum of WebP ANMF frame durations, in milliseconds.
    fn webp_anmf_duration_ms(bytes: &[u8]) -> u32 {
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WEBP");
        let mut pos = 12usize;
        let mut total = 0u32;
        while pos + 8 <= bytes.len() {
            let fourcc = &bytes[pos..pos + 4];
            let size = u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]) as usize;
            if fourcc == b"ANMF" && size >= 16 {
                let d = &bytes[pos + 8 + 12..pos + 8 + 15];
                total += (d[0] as u32) | ((d[1] as u32) << 8) | ((d[2] as u32) << 16);
            }
            pos += 8 + size + (size & 1);
        }
        total
    }

    /// Issue #4: 60 frames at 30 fps must produce exactly 200 cs of GIF delays
    /// (a 10 s clip must not drift to 11.1 s).
    /// Run locally with `cargo test --release -- --ignored gif_duration`.
    #[test]
    #[ignore = "requires a real FFmpeg build (no SKIP_FFMPEG_BUILD)"]
    fn gif_duration_matches_frame_rate_with_real_ffmpeg() {
        unsafe {
            let out = std::env::temp_dir().join(format!("nukeav_gif_dur_{}.gif", std::process::id()));
            let path = out.to_str().expect("temp path is UTF-8");
            let mut enc = FFmpegEncoder::new(
                path, "gif", 32, 32, 30, 1, 1, 1, 0, 0.0, false, "aac", 48000, 2, 0, 0,
                128_000, 33, -1, -1, -1, 0, 4, 0, 0, true, true, 2, 0, 5, 0.0, "", 0, None,
                false, 32, 0, 0, 80.0, false, 0, 0, 0,
            )
            .expect("GIF encoder should open");

            let frame: Vec<u8> = (0..32 * 32)
                .flat_map(|i| {
                    let v = (i % 200) as u8;
                    [v, v.wrapping_mul(2), v.wrapping_mul(5), 255]
                })
                .collect();
            for _ in 0..60 {
                enc.encode_frame(Some((&frame, 32 * 4)), None).expect("encode GIF frame");
            }
            enc.finish().expect("finish GIF");

            let bytes = std::fs::read(&out).expect("GIF output exists");
            let _ = std::fs::remove_file(&out);
            let total = gif_gce_delay_cs(&bytes);
            assert!(
                (198..=202).contains(&total),
                "GIF delays sum to {total} cs, expected 200 cs (60 frames @ 30 fps)"
            );
        }
    }

    /// Issue #4: 60 frames at 30 fps must produce a 2000 ms animated WebP.
    /// Run locally with `cargo test --release -- --ignored webp_duration`.
    #[test]
    #[ignore = "requires a real FFmpeg build (no SKIP_FFMPEG_BUILD)"]
    fn webp_duration_matches_frame_rate_with_real_ffmpeg() {
        unsafe {
            let out = std::env::temp_dir().join(format!("nukeav_webp_dur_{}.webp", std::process::id()));
            let path = out.to_str().expect("temp path is UTF-8");
            let mut enc = FFmpegEncoder::new(
                path, "libwebp_anim", 32, 32, 30, 1, 1, 1, 0, 0.0, false, "aac", 48000, 2, 0, 0,
                128_000, 33, -1, -1, -1, 0, 4, 0, 0, true, true, 2, 0, 6, 0.0, "", 0, None,
                false, 32, 0, 0, 80.0, false, 0, 0, 0,
            )
            .expect("WebP encoder should open");

            for f in 0..60u8 {
                // Distinct frames: libwebp collapses an all-identical run
                // into a static image instead of an ANMF animation.
                let frame: Vec<u8> = (0..32 * 32)
                    .flat_map(|i| {
                        let v = ((i as u8).wrapping_add(f.wrapping_mul(17))) % 200;
                        [v, v.wrapping_mul(2), v.wrapping_mul(5), 255]
                    })
                    .collect();
                enc.encode_frame(Some((&frame, 32 * 4)), None).expect("encode WebP frame");
            }
            enc.finish().expect("finish WebP");

            let bytes = std::fs::read(&out).expect("WebP output exists");
            let _ = std::fs::remove_file(&out);
            let total = webp_anmf_duration_ms(&bytes);
            assert!(
                (1966..=2034).contains(&total),
                "WebP ANMF durations sum to {total} ms, expected 2000 ms (60 frames @ 30 fps)"
            );
        }
    }

    #[test]
    fn is_420_pix_fmt_classifies_subsampling() {
        assert!(is_420_pix_fmt(AV_PIX_FMT_YUV420P));
        assert!(is_420_pix_fmt(AV_PIX_FMT_YUV420P10LE));
        assert!(is_420_pix_fmt(AV_PIX_FMT_NV12));
        assert!(is_420_pix_fmt(AV_PIX_FMT_P010LE));
        assert!(is_420_pix_fmt(AV_PIX_FMT_YUVA420P));
        assert!(!is_420_pix_fmt(AV_PIX_FMT_YUV444P));
        assert!(!is_420_pix_fmt(AV_PIX_FMT_YUV444P10LE));
        assert!(!is_420_pix_fmt(AV_PIX_FMT_PAL8));
        assert!(!is_420_pix_fmt(AV_PIX_FMT_BGRA));
    }

    #[test]
    fn is_422_pix_fmt_classifies_subsampling() {
        assert!(is_422_pix_fmt(AV_PIX_FMT_YUV422P));
        assert!(is_422_pix_fmt(AV_PIX_FMT_YUV422P10LE));
        assert!(!is_422_pix_fmt(AV_PIX_FMT_YUV420P));
        assert!(!is_422_pix_fmt(AV_PIX_FMT_YUV444P));
    }

    #[test]
    fn stem_path_and_track_splitting() {
        let expected_nested = std::path::Path::new("out")
            .join("video_track1.flac")
            .to_string_lossy()
            .into_owned();
        assert_eq!(stem_track_path("out/video.mp4", 1), expected_nested);
        assert_eq!(stem_track_path("clip.mov", 2), "clip_track2.flac");
        let ch4 = vec![vec![0.1f32; 4], vec![0.2; 4], vec![0.3; 4], vec![0.4; 4]];
        let stems4 = split_audio_into_stem_tracks(&ch4);
        assert_eq!(stems4.len(), 2);
        assert_eq!(stems4[0].len(), 2);
        let ch2 = vec![vec![0.1f32; 4], vec![0.2; 4]];
        let stems2 = split_audio_into_stem_tracks(&ch2);
        assert_eq!(stems2.len(), 2);
        assert_eq!(stems2[0].len(), 1);
    }

    #[test]
    #[ignore = "requires a real FFmpeg build (no SKIP_FFMPEG_BUILD)"]
    fn h264_444_lossless_export_with_real_ffmpeg() {
        unsafe {
            let out = std::env::temp_dir().join(format!("nukeav_h264_444_{}.mp4", std::process::id()));
            let path = out.to_str().expect("temp path is UTF-8");
            let mut enc = FFmpegEncoder::new(
                path, "libx264", 65, 49, 30, 1, 1, 1, 0, 0.0, false, "aac", 48000, 2, 1, 0,
                128_000, 33, -1, -1, -1, 0, 0, 0, 0, true, true, 0, 0, 1, 0.0, "", 0, None,
                false, 256, 0, 0, 80.0, false, 0, 1, 0,
            )
            .expect("libx264 4:4:4 lossless should open even for odd dimensions");
            let frame: Vec<u8> = (0..65 * 49)
                .flat_map(|i| {
                    let v = (i % 251) as u8;
                    [v, v.wrapping_mul(3), v.wrapping_mul(7), 255]
                })
                .collect();
            for _ in 0..4 {
                enc.encode_frame(Some((&frame, 65 * 4)), None).expect("encode 4:4:4 frame");
            }
            enc.finish().expect("finish 4:4:4 lossless MP4");
            let size = std::fs::metadata(&out).expect("output exists").len();
            let _ = std::fs::remove_file(&out);
            assert!(size > 200, "4:4:4 lossless MP4 too small: {size}");
        }
    }

    #[test]
    #[ignore = "requires a real FFmpeg build (no SKIP_FFMPEG_BUILD)"]
    fn prores_4444_alpha_export_with_real_ffmpeg() {
        unsafe {
            let out = std::env::temp_dir().join(format!("nukeav_prores_alpha_{}.mov", std::process::id()));
            let path = out.to_str().expect("temp path is UTF-8");
            let mut enc = FFmpegEncoder::new(
                path, "prores_ks", 64, 48, 30, 1, 1, 1, 0, 0.0, false, "aac", 48000, 2, 0, 0,
                128_000, 33, 4, -1, -1, 3, 4, 0, 0, true, true, 0, 0, 4, 0.0, "", 0, None,
                true, 256, 0, 0, 80.0, false, 0, 0, 0,
            )
            .expect("ProRes 4444 alpha encoder should open");
            let frame: Vec<u8> = (0..64 * 48)
                .flat_map(|i| {
                    let v = (i % 251) as u8;
                    [v, v.wrapping_mul(3), v.wrapping_mul(7), if i % 5 == 0 { 0 } else { 200 }]
                })
                .collect();
            for _ in 0..2 {
                enc.encode_frame(Some((&frame, 64 * 4)), None).expect("encode ProRes 4444 alpha frame");
            }
            enc.finish().expect("finish ProRes 4444 alpha MOV");
            let size = std::fs::metadata(&out).expect("output exists").len();
            assert!(size > 1000, "ProRes 4444 alpha output too small: {size}");
            let _ = std::fs::remove_file(&out);
        }
    }

    #[test]
    #[ignore = "requires a real FFmpeg build (no SKIP_FFMPEG_BUILD)"]
    fn hap_export_roundtrip_with_real_ffmpeg() {
        unsafe {
            for (hap_fmt, include_alpha) in [(0, false), (1, true)] {
                let out = std::env::temp_dir().join(format!(
                    "nukeav_hap_{}_{}.mov",
                    hap_fmt,
                    std::process::id()
                ));
                let path = out.to_str().expect("temp path is UTF-8");
                let mut enc = FFmpegEncoder::new(
                    path, "hap", 64, 48, 30, 1, 1, 1, 0, 0.0, false, "aac", 48000, 2, 0, 0,
                    128_000, 33, -1, -1, -1, if include_alpha { 3 } else { 0 }, 4, 0, 0, true,
                    true, 0, 0, 4, 0.0, "", 0, None, include_alpha, 256, 0, 0, 80.0, false, 0, 0,
                    hap_fmt,
                )
                .expect("HAP encoder should open");
                let frame: Vec<u8> = (0..64 * 48)
                    .flat_map(|i| {
                        let v = (i % 251) as u8;
                        [v, v.wrapping_mul(3), v.wrapping_mul(7), if i % 3 == 0 { 128 } else { 255 }]
                    })
                    .collect();
                for _ in 0..2 {
                    enc.encode_frame(Some((&frame, 64 * 4)), None).expect("encode HAP frame");
                }
                enc.finish().expect("finish HAP MOV");
                let c_path = std::ffi::CString::new(path).unwrap();
                let mut fmt_ctx: *mut AVFormatContext = ptr::null_mut();
                assert_eq!(avformat_open_input(&mut fmt_ctx, c_path.as_ptr(), ptr::null_mut(), ptr::null_mut()), 0);
                assert!(avformat_find_stream_info(fmt_ctx, ptr::null_mut()) >= 0);
                assert_eq!((*(*(*fmt_ctx).streams)).codecpar.read().codec_id, AV_CODEC_ID_HAP);
                avformat_close_input(&mut fmt_ctx);
                let _ = std::fs::remove_file(&out);
            }
        }
    }

    #[test]
    #[ignore = "requires a real FFmpeg build (no SKIP_FFMPEG_BUILD)"]
    fn h264_422_and_rgb_export_with_real_ffmpeg() {
        unsafe {
            // 4:2:2 allows odd height (49) as long as width (64) is even.
            let out422 = std::env::temp_dir().join(format!("nukeav_h264_422_{}.mp4", std::process::id()));
            let p422 = out422.to_str().expect("temp path is UTF-8");
            let mut enc422 = FFmpegEncoder::new(
                p422, "libx264", 64, 49, 30, 1, 1, 1, 1_000_000, 0.0, false, "aac", 48000, 2, 0,
                0, 128_000, 33, -1, -1, -1, 0, 0, 0, 0, true, true, 0, 0, 1, 0.0, "", 0, None,
                false, 256, 0, 0, 80.0, false, 0, 2, 0,
            )
            .expect("libx264 4:2:2 should open");
            let f422: Vec<u8> = [100u8, 150, 200, 255].repeat(64 * 49);
            for _ in 0..3 {
                enc422.encode_frame(Some((&f422, 64 * 4)), None).expect("encode 4:2:2 frame");
            }
            enc422.finish().expect("finish 4:2:2 MP4");
            assert!(std::fs::metadata(&out422).expect("422 exists").len() > 200);
            let _ = std::fs::remove_file(&out422);

            // libx264rgb encodes full RGB (odd W & H allowed).
            let out_rgb = std::env::temp_dir().join(format!("nukeav_h264_rgb_{}.mp4", std::process::id()));
            let p_rgb = out_rgb.to_str().expect("temp path is UTF-8");
            let mut enc_rgb = FFmpegEncoder::new(
                p_rgb, "libx264rgb", 65, 49, 30, 1, 1, 1, 0, 0.0, false, "aac", 48000, 2, 1,
                0, 128_000, 33, -1, -1, -1, 0, 0, 0, 0, true, true, 0, 0, 1, 0.0, "", 0, None,
                false, 256, 0, 0, 80.0, false, 0, 3, 0,
            )
            .expect("libx264rgb should open");
            let f_rgb: Vec<u8> = [40u8, 220, 80, 255].repeat(65 * 49);
            for _ in 0..3 {
                enc_rgb.encode_frame(Some((&f_rgb, 65 * 4)), None).expect("encode RGB frame");
            }
            enc_rgb.finish().expect("finish RGB MP4");
            assert!(std::fs::metadata(&out_rgb).expect("rgb exists").len() > 200);
            let _ = std::fs::remove_file(&out_rgb);
        }
    }

    #[test]
    #[ignore = "requires a real FFmpeg build (no SKIP_FFMPEG_BUILD)"]
    fn per_track_audio_stem_export_with_real_ffmpeg() {
        unsafe {
            let ch4: Vec<Vec<f32>> = (0..4)
                .map(|c| {
                    let freq = 220.0 + c as f32 * 110.0;
                    (0..12_000)
                        .map(|i| (i as f32 * freq * 2.0 * std::f32::consts::PI / 48_000.0).sin() * 0.25)
                        .collect()
                })
                .collect();
            let stems = split_audio_into_stem_tracks(&ch4);
            assert_eq!(stems.len(), 2);
            let base = std::env::temp_dir()
                .join(format!("nukeav_stem_{}.mov", std::process::id()))
                .to_string_lossy()
                .into_owned();
            for (idx, stem) in stems.iter().enumerate() {
                let p = stem_track_path(&base, idx + 1);
                let mut enc = FFmpegEncoder::new_audio_only(&p, "flac", 10, 48_000, stem.len() as i32, 192_000)
                    .expect("stem FLAC encoder should open");
                enc.encode_frame(None, Some(stem)).expect("encode stem");
                enc.finish().expect("finish stem");
                let bytes = std::fs::read(&p).expect("stem output exists");
                let _ = std::fs::remove_file(&p);
                assert!(bytes.starts_with(b"fLaC"), "invalid stem FLAC header");
            }
        }
    }

    #[test]
    #[ignore = "requires a real FFmpeg build (no SKIP_FFMPEG_BUILD)"]
    fn audio_only_flac_and_opus_export_with_real_ffmpeg() {
        unsafe {
            let samples: Vec<Vec<f32>> = (0..2)
                .map(|_| {
                    (0..24_000)
                        .map(|i| (i as f32 * 440.0 * 2.0 * std::f32::consts::PI / 48_000.0).sin() * 0.25)
                        .collect()
                })
                .collect();

            let flac_out = std::env::temp_dir().join(format!("nukeav_audio_{}.flac", std::process::id()));
            let flac_path = flac_out.to_str().expect("temp path is UTF-8");
            let mut enc = FFmpegEncoder::new_audio_only(flac_path, "flac", 10, 48_000, 2, 192_000)
                .expect("FLAC audio-only encoder should open");
            enc.encode_frame(None, Some(&samples)).expect("encode FLAC audio");
            enc.finish().expect("finish FLAC");
            let flac_bytes = std::fs::read(&flac_out).expect("FLAC output exists");
            let _ = std::fs::remove_file(&flac_out);
            assert!(flac_bytes.starts_with(b"fLaC"), "invalid FLAC header");

            let opus_out = std::env::temp_dir().join(format!("nukeav_audio_{}.opus", std::process::id()));
            let opus_path = opus_out.to_str().expect("temp path is UTF-8");
            let mut enc = FFmpegEncoder::new_audio_only(opus_path, "opus", 11, 48_000, 2, 128_000)
                .expect("Opus audio-only encoder should open");
            enc.encode_frame(None, Some(&samples)).expect("encode Opus audio");
            enc.finish().expect("finish Opus");
            let opus_bytes = std::fs::read(&opus_out).expect("Opus output exists");
            let _ = std::fs::remove_file(&opus_out);
            assert!(opus_bytes.starts_with(b"OggS"), "invalid Opus/Ogg header");
        }
    }
}
