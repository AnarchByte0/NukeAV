use std::ffi::{c_void, CString};
use std::ptr;
use crate::*;
use crate::ffmpeg_ffi::*;
use crate::utils::get_utf16_string;

use std::sync::{Mutex, OnceLock};
use std::collections::HashMap;

#[derive(Clone)]
pub struct CachedMetadata {
    pub width: i32,
    pub height: i32,
    pub bit_depth: u8,
    pub has_video: bool,
    pub has_alpha: bool,
    pub stream_name: String,
    pub has_audio: bool,
    pub audio_channels: i32,
    pub audio_sample_rate: f32,
    pub frame_rate: i64,
    pub vid_scale: i32,
    pub vid_sample_size: i32,
    pub vid_duration: i32,
    pub vid_duration_frames: i64,
    pub aud_duration: i64,
}

/// (path, mtime_ms, file size, stream index)
type MetadataKey = (String, u64, u64, i32, bool);
static METADATA_CACHE: OnceLock<Mutex<HashMap<MetadataKey, CachedMetadata>>> = OnceLock::new();

/// Pixel formats carrying a real alpha plane.
pub(crate) fn pix_fmt_has_alpha(fmt: AVPixelFormat) -> bool {
    matches!(
        fmt,
        AV_PIX_FMT_YUVA420P
            | AV_PIX_FMT_YUVA420P9LE
            | AV_PIX_FMT_YUVA420P10LE
            | AV_PIX_FMT_YUVA420P16LE
            | AV_PIX_FMT_YUVA422P
            | AV_PIX_FMT_YUVA422P10LE
            | AV_PIX_FMT_YUVA422P16LE
            | AV_PIX_FMT_YUVA444P
            | AV_PIX_FMT_YUVA444P10LE
            | AV_PIX_FMT_GBRAP
            | AV_PIX_FMT_GBRAP12LE
            | AV_PIX_FMT_GBRAP14LE
            | AV_PIX_FMT_GBRAP16LE
            | AV_PIX_FMT_RGBA
            | AV_PIX_FMT_BGRA
            | AV_PIX_FMT_ARGB
            | AV_PIX_FMT_ABGR
            | AV_PIX_FMT_RGBA64LE
            | AV_PIX_FMT_BGRA64LE
    )
}

/// Matroska/WebM signals VP9/VP8 alpha via stream metadata `alpha_mode=1`
/// (alpha lives in BlockAdditional; the native decoders drop it).
pub(crate) fn alpha_mode_is_one(value: Option<&str>) -> bool {
    value == Some("1")
}

/// Display name for an enumerated audio track: stream title/language from
/// container metadata plus codec name, falling back to "Audio Track N".
pub(crate) fn format_audio_track_name(
    title: Option<&str>,
    language: Option<&str>,
    codec: &str,
    ordinal: usize,
) -> String {
    let base = title
        .filter(|s| !s.trim().is_empty())
        .or_else(|| language.filter(|s| !s.trim().is_empty()));
    match base {
        Some(b) if !codec.is_empty() => format!("{} [{}]", b.trim(), codec),
        Some(b) => b.trim().to_string(),
        None => fallback_stream_name(true, ordinal),
    }
}

pub(crate) fn fallback_stream_name(is_audio: bool, index_in_type: usize) -> String {
    if is_audio {
        format!("Audio Track {}", index_in_type + 1)
    } else {
        "Video".to_string()
    }
}

pub(crate) unsafe fn stream_metadata_value(stream: *mut AVStream, key: &str) -> Option<String> {
    if stream.is_null() || (*stream).metadata.is_null() {
        return None;
    }
    let Ok(key_c) = CString::new(key) else { return None };
    let entry = av_dict_get((*stream).metadata, key_c.as_ptr(), ptr::null(), 0);
    if entry.is_null() || (*entry).value.is_null() {
        return None;
    }
    Some(std::ffi::CStr::from_ptr((*entry).value).to_string_lossy().into_owned())
}

pub unsafe fn handle_get_info8(_std_parms: *mut crate::imStdParms, param1: *mut c_void, param2: *mut c_void) -> prMALError {
    let file_access = param1 as *mut imFileAccessRec8;
    let file_info = param2 as *mut imFileInfoRec8;
    if file_access.is_null() || file_info.is_null() {
        return malUnknownError as prMALError;
    }
    let file_access = &mut *file_access;
    let file_info = &mut *file_info;

    let path_str = get_utf16_string(file_access.filepath);

    // Invalidate when the file changes or when the host asks for another stream.
    let file_meta = std::fs::metadata(&path_str).ok();
    let mtime_ms = file_meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let file_size = file_meta.map(|m| m.len()).unwrap_or(0);
    // imFileInfoRec8 is packed: copy the field instead of taking a reference.
    let stream_idx = file_info.streamIdx.max(0);
    let file_ref = file_access.fileref;
    if crate::importer::types::get_instance(file_ref).is_some() {
        file_info.privatedata = file_ref;
    }
    // Channel reporting depends on the passthrough pref, so it must be
    // part of the cache key; using the config-backed default (the same
    // source the open path uses) also avoids reading an unverified-length
    // host prefs pointer.
    let audio_passthrough = crate::utils::importer::default_importer_prefs().audio_passthrough;
    let cache_key: MetadataKey = (path_str.clone(), mtime_ms, file_size, stream_idx, audio_passthrough);

    let cache = METADATA_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&cache_key) {
            crate::log_debug!("handle_get_info8: METADATA CACHE HIT for {} stream {}", path_str, stream_idx);
            file_info.hasVideo = if cached.has_video { 1 } else { 0 };
            if cached.has_video {
                file_info.vidInfo.imageWidth = cached.width;
                file_info.vidInfo.imageHeight = cached.height;
                file_info.vidInfo.depth = if cached.bit_depth > 8 { 40 } else { 32 };
                file_info.vidInfo.frameRate = cached.frame_rate;
                file_info.vidScale = cached.vid_scale;
                file_info.vidSampleSize = cached.vid_sample_size;
                file_info.vidDuration = cached.vid_duration;
                file_info.vidDurationInFrames = cached.vid_duration_frames;
                file_info.vidInfo.supportsAsyncIO = 1;
                file_info.vidInfo.supportsGetSourceVideo = 1;
                file_info.vidInfo.alphaType =
                    if cached.has_alpha { alphaStraight as _ } else { alphaNone as _ };
            } else {
                file_info.vidInfo.supportsAsyncIO = 0;
                file_info.vidInfo.supportsGetSourceVideo = 0;
            }
            file_info.hasAudio = if cached.has_audio { 1 } else { 0 };
            if cached.has_audio {
                file_info.audInfo.numChannels = cached.audio_channels;
                file_info.audInfo.sampleRate = cached.audio_sample_rate;
                file_info.audInfo.sampleType = PrAudioSampleType_kPrAudioSampleType_32BitFloat;
                file_info.audDuration = cached.aud_duration;
            } else {
                file_info.audDuration = 0;
            }
            file_info.accessModes = kRandomAccessImport;
            file_info.streamsAsComp = 0;
            if !cached.stream_name.is_empty() {
                crate::str_to_utf16(&cached.stream_name, core::ptr::addr_of_mut!(file_info.streamName) as *mut _, 256);
            }
            return malNoError as prMALError;
        }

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
        crate::importer::types::select_streams(fmt_ctx, stream_idx);

    if video_stream_idx == -1 && audio_stream_idx == -1 {
        avformat_close_input(&mut fmt_ctx);
        return if stream_idx == 0 {
            PrImporterReturnValue_imBadFile as prMALError
        } else {
            PrImporterReturnValue_imBadStreamIndex as prMALError
        };
    }

    let mut bit_depth = 8;
    let mut has_alpha = false;
    let mut duration_sec = 0.0;

    file_info.hasVideo = 0;
    file_info.hasAudio = 0;
    file_info.vidInfo.imageWidth = 0;
    file_info.vidInfo.imageHeight = 0;
    file_info.vidInfo.depth = 0;
    file_info.vidInfo.frameRate = 0;
    file_info.vidInfo.supportsAsyncIO = 0;
    file_info.vidInfo.supportsGetSourceVideo = 0;
    file_info.vidScale = 0;
    file_info.vidSampleSize = 0;
    file_info.vidDuration = 0;
    file_info.vidDurationInFrames = 0;
    file_info.audInfo.numChannels = 0;
    file_info.audInfo.sampleRate = 0.0;
    file_info.audDuration = 0;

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

    crate::log_debug!("Importer info8 queried file: {}, codec: {} ({})", path_str, codec_name, codec_id);

    // Match by decoder name instead of numeric codec IDs: FFmpeg has renumbered
    // AVCodecID values across major versions (e.g. AV1 225 -> 222 in FFmpeg 8),
    // so compiled-in constants can reject files the runtime FFmpeg accepts.
    if !crate::utils::importer::is_supported_import_codec(&path_str, codec_name.as_str()) {
        crate::log_debug!("Importer info8 rejected file: unsupported codec {} for {}", codec_name, path_str);
        avformat_close_input(&mut fmt_ctx);
        return PrImporterReturnValue_imBadFile as prMALError;
    }

    let pix_fmt = (*video_codec_par).format;
    let desc = av_pix_fmt_desc_get(pix_fmt);
    if !desc.is_null() {
        bit_depth = (*desc).comp[0].depth;
    }
    // Alpha: explicit alpha pixel format, or Matroska/WebM alpha_mode=1
    // (VP9/VP8 alpha in BlockAdditional, dropped by the native decoders).
    has_alpha = pix_fmt_has_alpha(pix_fmt)
        || alpha_mode_is_one(stream_metadata_value(video_stream, "alpha_mode").as_deref());
    file_info.vidInfo.alphaType = if has_alpha { alphaStraight as _ } else { alphaNone as _ };

    file_info.hasVideo = 1;
    file_info.vidInfo.imageWidth = (*video_codec_par).width as i32;
    file_info.vidInfo.imageHeight = (*video_codec_par).height as i32;
    if bit_depth > 8 {
        file_info.vidInfo.depth = 40;
    } else {
        file_info.vidInfo.depth = 32;
    }

    let mut stream_rate = (*video_stream).avg_frame_rate;
    if stream_rate.num <= 0 || stream_rate.den <= 0 {
        stream_rate = (*video_stream).r_frame_rate;
    }
    let mut fps_num = stream_rate.num as i64;
    let mut fps_den = stream_rate.den as i64;

    // FFmpeg's webp demuxer (img2dec) often reports 25/1 fps and wrong/missing
    // duration for animated WebP. Parse RIFF ANMF chunks for exact timing.
    let webp_anim = webp_anim_timing_from_path(std::path::Path::new(&path_str));
    let mut used_webp_anim_timing = false;
    if let Some(anim) = webp_anim
        && anim.frame_count > 1
        && anim.total_ms > 0
    {
        let (n, d) = fps_rational_from_millis(anim.frame_count as u64, anim.total_ms as u64);
        fps_num = n as i64;
        fps_den = d as i64;
        duration_sec = anim.total_ms as f64 / 1000.0;
        used_webp_anim_timing = true;
        crate::log_debug!(
            "Animated WebP timing override: frames={}, total_ms={}, fps={}/{}",
            anim.frame_count, anim.total_ms, fps_num, fps_den
        );
    }

    if fps_den > 0 && fps_num > 0 {
        file_info.vidScale = fps_num as i32;
        file_info.vidSampleSize = fps_den as i32;
        file_info.vidInfo.frameRate = (254016000000_i64 * fps_den) / fps_num;
    } else {
        file_info.vidScale = 24;
        file_info.vidSampleSize = 1;
        file_info.vidInfo.frameRate = 254016000000_i64 / 24;
    }

    let fps = if fps_den > 0 && fps_num > 0 { fps_num as f64 / fps_den as f64 } else { 24.0 };

    let video_time_base = (*video_stream).time_base;
    let video_duration_ts = (*video_stream).duration;
    if !used_webp_anim_timing {
        duration_sec = if video_duration_ts > 0 {
            video_duration_ts as f64 * (video_time_base.num as f64 / video_time_base.den as f64)
        } else if (*fmt_ctx).duration > 0 {
            (*fmt_ctx).duration as f64 / AV_TIME_BASE as f64
        } else {
            0.0
        };
    }

    if duration_sec > 0.0 {
        let frames = (duration_sec * fps).round().max(0.0) as i64;
        let sample_size = (file_info.vidSampleSize as i64).max(1);
        // vidDuration is 32-bit and expressed in the vidScale/vidSampleSize
        // timebase, not in raw frames (AE divides by sample_size). Keep
        // vidDurationInFrames as the 64-bit frame count as well.
        file_info.vidDuration = frames.saturating_mul(sample_size).min(i32::MAX as i64) as i32;
        file_info.vidDurationInFrames = frames;
    } else {
        file_info.vidDuration = 0;
        file_info.vidDurationInFrames = 0;
    }
    } // if video_stream_idx != -1

    if audio_stream_idx != -1 {
        let audio_stream = *(*fmt_ctx).streams.add(audio_stream_idx as usize);
        let audio_codec_par = (*audio_stream).codecpar;
        
        file_info.hasAudio = 1;
        let raw_channels = (*audio_codec_par).ch_layout.nb_channels;
        file_info.audInfo.numChannels = if audio_passthrough {
            raw_channels
        } else {
            crate::utils::importer::output_channels(raw_channels) as i32
        };
        file_info.audInfo.sampleRate = (*audio_codec_par).sample_rate as f32;
        file_info.audInfo.sampleType = PrAudioSampleType_kPrAudioSampleType_32BitFloat;
        
        let audio_time_base = (*audio_stream).time_base;
        let audio_duration_ts = (*audio_stream).duration;
        let container_duration = if (*fmt_ctx).duration > 0 {
            (*fmt_ctx).duration as f64 / AV_TIME_BASE as f64
        } else {
            0.0
        };
        let aud_dur_sec = if audio_duration_ts > 0 {
            audio_duration_ts as f64 * (audio_time_base.num as f64 / audio_time_base.den as f64)
        } else if duration_sec > 0.0 {
            duration_sec
        } else {
            container_duration
        };
        file_info.audDuration = (aud_dur_sec * (*audio_codec_par).sample_rate as f64) as i64;
    } else {
        file_info.hasAudio = 0;
        file_info.audInfo.numChannels = 0;
        file_info.audInfo.sampleRate = 0.0;
        file_info.audDuration = 0;
    }

    file_info.accessModes = kRandomAccessImport;
    if video_stream_idx != -1 {
        file_info.vidInfo.supportsAsyncIO = 1;
        file_info.vidInfo.supportsGetSourceVideo = 1;
    }

    // Multi-stream naming: additional streams (and audio-only stream 0)
    // are imported as separate clips with a track label.
    file_info.streamsAsComp = 0;
    let mut stream_name = String::new();
    if (stream_idx > 0 || video_stream_idx == -1) && audio_stream_idx != -1 {
        let astream = *(*fmt_ctx).streams.add(audio_stream_idx as usize);
        let acodec_name_ptr = avcodec_get_name((*(*astream).codecpar).codec_id);
        let acodec_name = if acodec_name_ptr.is_null() {
            String::new()
        } else {
            std::ffi::CStr::from_ptr(acodec_name_ptr).to_string_lossy().into_owned()
        };
        stream_name = format_audio_track_name(
            stream_metadata_value(astream, "title").as_deref(),
            stream_metadata_value(astream, "language").as_deref(),
            &acodec_name,
            stream_idx as usize,
        );
    }
    if !stream_name.is_empty() {
        crate::str_to_utf16(&stream_name, core::ptr::addr_of_mut!(file_info.streamName) as *mut _, 256);
    }

    let metadata = CachedMetadata {
        width: file_info.vidInfo.imageWidth,
        height: file_info.vidInfo.imageHeight,
        bit_depth: bit_depth as u8,
        has_video: file_info.hasVideo != 0,
        has_alpha,
        stream_name,
        has_audio: file_info.hasAudio != 0,
        audio_channels: file_info.audInfo.numChannels,
        audio_sample_rate: file_info.audInfo.sampleRate,
        frame_rate: file_info.vidInfo.frameRate,
        vid_scale: file_info.vidScale,
        vid_sample_size: file_info.vidSampleSize,
        vid_duration: file_info.vidDuration,
        vid_duration_frames: file_info.vidDurationInFrames,
        aud_duration: file_info.audDuration,
    };
    if let Ok(mut guard) = cache.lock() {
        // Bound cache growth for long sessions with many distinct files.
        if guard.len() >= 1024 {
            guard.clear();
        }
        guard.insert(cache_key, metadata);
    }

    avformat_close_input(&mut fmt_ctx);
    malNoError as prMALError
}

pub unsafe fn handle_get_info9(std_parms: *mut crate::imStdParms, param1: *mut c_void, param2: *mut c_void) -> prMALError {
    let file_info9 = param2 as *mut imFileInfoRec9;
    if file_info9.is_null() {
        return malUnknownError as prMALError;
    }
    let file_info8 = std::ptr::addr_of_mut!((*file_info9).info);
    handle_get_info8(std_parms, param1, file_info8 as *mut c_void)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WebpAnimTiming {
    frame_count: u32,
    total_ms: u32,
}

fn read_u24_le(bytes: &[u8]) -> u32 {
    (bytes[0] as u32) | ((bytes[1] as u32) << 8) | ((bytes[2] as u32) << 16)
}

fn read_u32_le(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// Parse animated WebP RIFF container and sum ANMF frame durations (ms).
/// ANMF payload: frame_x(3) frame_y(3) width-1(3) height-1(3) duration(3) flags(1) + data.
fn parse_webp_anim_timing(bytes: &[u8]) -> Option<WebpAnimTiming> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return None;
    }
    let mut pos = 12usize;
    let mut frame_count: u32 = 0;
    let mut total_ms: u64 = 0;
    let mut saw_anim = false;
    while pos + 8 <= bytes.len() {
        let fourcc = &bytes[pos..pos + 4];
        let chunk_size = read_u32_le(&bytes[pos + 4..pos + 8]) as usize;
        let data_start = pos + 8;
        let data_end = data_start.saturating_add(chunk_size).min(bytes.len());
        if fourcc == b"ANIM" {
            saw_anim = true;
        } else if fourcc == b"ANMF" && data_end.saturating_sub(data_start) >= 16 {
            let dur = read_u24_le(&bytes[data_start + 12..data_start + 15]);
            frame_count = frame_count.saturating_add(1);
            total_ms = total_ms.saturating_add(dur as u64);
        }
        let padded = chunk_size + (chunk_size & 1);
        let next = data_start.saturating_add(padded);
        if next <= pos || next > bytes.len() {
            if data_end >= bytes.len() { break; }
            pos = data_end;
        } else {
            pos = next;
        }
    }
    if !saw_anim || frame_count == 0 {
        return None;
    }
    Some(WebpAnimTiming { frame_count, total_ms: total_ms.min(u32::MAX as u64) as u32 })
}

fn webp_anim_timing_from_path(path: &std::path::Path) -> Option<WebpAnimTiming> {
    let bytes = std::fs::read(path).ok()?;
    parse_webp_anim_timing(&bytes)
}

fn fps_rational_from_millis(frame_count: u64, total_ms: u64) -> (i32, i32) {
    if frame_count == 0 || total_ms == 0 {
        return (30, 1);
    }
    let num = frame_count.saturating_mul(1000);
    let den = total_ms;
    let g = gcd_u64(num, den);
    let mut n = (num / g) as i64;
    let mut d = (den / g) as i64;
    if n <= 0 || d <= 0 {
        return (30, 1);
    }
    while n > i32::MAX as i64 || d > i32::MAX as i64 {
        n = (n + 1) / 2;
        d = (d + 1) / 2;
        if d == 0 { return (30, 1); }
    }
    (n as i32, d as i32)
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_pixel_formats_detected() {
        assert!(pix_fmt_has_alpha(AV_PIX_FMT_YUVA420P));
        assert!(pix_fmt_has_alpha(AV_PIX_FMT_YUVA420P10LE));
        assert!(pix_fmt_has_alpha(AV_PIX_FMT_GBRAP));
        assert!(pix_fmt_has_alpha(AV_PIX_FMT_BGRA));
        assert!(!pix_fmt_has_alpha(AV_PIX_FMT_YUV420P));
        assert!(!pix_fmt_has_alpha(AV_PIX_FMT_YUV420P10LE));
        assert!(!pix_fmt_has_alpha(AV_PIX_FMT_NV12));
        assert!(!pix_fmt_has_alpha(AV_PIX_FMT_NONE));
    }

    #[test]
    fn alpha_mode_metadata_detection() {
        assert!(alpha_mode_is_one(Some("1")));
        assert!(!alpha_mode_is_one(Some("0")));
        assert!(!alpha_mode_is_one(Some("true")));
        assert!(!alpha_mode_is_one(None));
    }

    #[test]
    fn audio_track_name_formatting() {
        assert_eq!(
            format_audio_track_name(Some("Game Audio"), None, "opus", 0),
            "Game Audio [opus]"
        );
        assert_eq!(
            format_audio_track_name(None, Some("Japanese"), "flac", 1),
            "Japanese [flac]"
        );
        assert_eq!(
            format_audio_track_name(None, None, "aac", 2),
            "Audio Track 3"
        );
        assert_eq!(
            format_audio_track_name(Some("  "), Some(""), "", 0),
            "Audio Track 1"
        );
    }

    #[test]
    fn fallback_stream_names() {
        assert_eq!(fallback_stream_name(true, 0), "Audio Track 1");
        assert_eq!(fallback_stream_name(true, 2), "Audio Track 3");
        assert_eq!(fallback_stream_name(false, 0), "Video");
    }

    #[test]
    fn webp_anmf_timing_parser() {
        // Minimal animated WebP: RIFF....WEBP + VP8X + ANIM + 2x ANMF(33ms, 34ms)
        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(b"WEBP");
        bytes.extend_from_slice(b"VP8X");
        bytes.extend_from_slice(&10u32.to_le_bytes());
        bytes.extend_from_slice(&[0u8; 10]);
        bytes.extend_from_slice(b"ANIM");
        bytes.extend_from_slice(&6u32.to_le_bytes());
        bytes.extend_from_slice(&[0u8; 6]);
        for (dur_ms, payload_extra) in [(33u32, 4usize), (34u32, 2usize)] {
            let payload_len = 16 + payload_extra;
            bytes.extend_from_slice(b"ANMF");
            bytes.extend_from_slice(&(payload_len as u32).to_le_bytes());
            bytes.extend_from_slice(&[0, 0, 0]);
            bytes.extend_from_slice(&[0, 0, 0]);
            bytes.extend_from_slice(&[9, 0, 0]);
            bytes.extend_from_slice(&[9, 0, 0]);
            let d = dur_ms.to_le_bytes();
            bytes.extend_from_slice(&[d[0], d[1], d[2]]);
            bytes.push(0);
            bytes.extend_from_slice(&vec![0u8; payload_extra]);
            if payload_len % 2 == 1 { bytes.push(0); }
        }
        let riff_size = (bytes.len() - 8) as u32;
        bytes[4..8].copy_from_slice(&riff_size.to_le_bytes());

        let timing = parse_webp_anim_timing(&bytes).expect("should parse");
        assert_eq!(timing.frame_count, 2);
        assert_eq!(timing.total_ms, 67);
        let (n, d) = fps_rational_from_millis(timing.frame_count as u64, timing.total_ms as u64);
        assert_eq!((n, d), (2000, 67));

        // 60 frames summing to exactly 2000ms (40x33ms + 20x34ms)
        let mut bytes2: Vec<u8> = Vec::new();
        bytes2.extend_from_slice(b"RIFF");
        bytes2.extend_from_slice(&0u32.to_le_bytes());
        bytes2.extend_from_slice(b"WEBP");
        bytes2.extend_from_slice(b"ANIM");
        bytes2.extend_from_slice(&6u32.to_le_bytes());
        bytes2.extend_from_slice(&[0u8; 6]);
        for i in 0..60u32 {
            let dur_ms = if i < 40 { 33u32 } else { 34u32 };
            bytes2.extend_from_slice(b"ANMF");
            bytes2.extend_from_slice(&16u32.to_le_bytes());
            bytes2.extend_from_slice(&[0, 0, 0]);
            bytes2.extend_from_slice(&[0, 0, 0]);
            bytes2.extend_from_slice(&[0, 0, 0]);
            bytes2.extend_from_slice(&[0, 0, 0]);
            let d = dur_ms.to_le_bytes();
            bytes2.extend_from_slice(&[d[0], d[1], d[2]]);
            bytes2.push(0);
        }
        let riff_size2 = (bytes2.len() - 8) as u32;
        bytes2[4..8].copy_from_slice(&riff_size2.to_le_bytes());
        let timing2 = parse_webp_anim_timing(&bytes2).expect("should parse");
        assert_eq!(timing2.frame_count, 60);
        assert_eq!(timing2.total_ms, 2000);
        let (n2, d2) = fps_rational_from_millis(timing2.frame_count as u64, timing2.total_ms as u64);
        assert_eq!((n2, d2), (30, 1));

        // Non-WebP input is rejected.
        assert!(parse_webp_anim_timing(b"RIFF\\0\\0\\0\\0WAVE").is_none());
    }
}
