use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

type FileStamp = (Option<SystemTime>, u64);

fn file_stamp(path: &std::path::Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok(), meta.len()))
}

struct CachedAdobePrefs {
    path: PathBuf,
    stamp: FileStamp,
    content: String,
}

static ADOBE_PREFS_CACHE: OnceLock<Mutex<Option<CachedAdobePrefs>>> = OnceLock::new();

fn find_adobe_prefs_file() -> Option<PathBuf> {
    let base_dir = if cfg!(target_os = "windows") {
        std::env::var("USERPROFILE").ok()
    } else {
        std::env::var("HOME").ok()
    }?;

    let path = PathBuf::from(base_dir)
        .join("Documents")
        .join("Adobe")
        .join("Premiere Pro");

    if !path.exists() {
        return None;
    }

    let mut versions = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&path) {
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let name_str = file_name.to_string_lossy();
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false)
                && name_str.chars().all(|c| c.is_ascii_digit() || c == '.')
            {
                versions.push(name_str.into_owned());
            }
        }
    }

    // Sort versions to get the highest (latest version of Premiere Pro)
    versions.sort_by(|a, b| {
        let parse = |s: &str| -> Vec<u32> {
            s.split('.').filter_map(|x| x.parse::<u32>().ok()).collect()
        };
        parse(b).cmp(&parse(a))
    });

    for version in versions {
        let version_path = path.join(version);
        if let Ok(entries) = std::fs::read_dir(&version_path) {
            for entry in entries.flatten() {
                let file_name = entry.file_name();
                let name_str = file_name.to_string_lossy();
                if name_str.starts_with("Profile-") {
                    let prefs_file = version_path
                        .join(name_str.as_ref())
                        .join("Adobe Premiere Pro Prefs");
                    if prefs_file.exists() {
                        return Some(prefs_file);
                    }
                }
            }
        }
    }
    None
}

fn load_adobe_prefs_content() -> Option<String> {
    let cache = ADOBE_PREFS_CACHE.get_or_init(|| Mutex::new(None));
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ref cached) = *guard
        && let Some(stamp) = file_stamp(&cached.path)
        && stamp == cached.stamp
    {
        return Some(cached.content.clone());
    }
    let path = find_adobe_prefs_file()?;
    let stamp = file_stamp(&path)?;
    let content = std::fs::read_to_string(&path).ok()?;
    *guard = Some(CachedAdobePrefs {
        path,
        stamp,
        content: content.clone(),
    });
    Some(content)
}

#[derive(Clone)]
struct CachedConfigFile {
    path: PathBuf,
    stamp: FileStamp,
    enable_audio_cache: Option<bool>,
    prefs: crate::importer::types::ImporterPrefs,
    routing: ImportRoutingConfig,
}

static CONFIG_FILE_CACHE: OnceLock<Mutex<Option<CachedConfigFile>>> = OnceLock::new();

fn config_file_path() -> Option<PathBuf> {
    let appdata = if cfg!(target_os = "windows") {
        std::env::var("APPDATA").ok()
    } else {
        std::env::var("HOME")
            .ok()
            .map(|h| format!("{h}/Library/Application Support"))
    }?;
    Some(PathBuf::from(appdata).join("NukeAV").join("config.txt"))
}

fn parse_enable_audio_cache(content: &str) -> Option<bool> {
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && key.trim() == "enable_audio_cache"
        {
            return match value.trim() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            };
        }
    }
    None
}

fn load_cached_config() -> Option<CachedConfigFile> {
    let path = config_file_path()?;
    let stamp = file_stamp(&path)?;
    let cache = CONFIG_FILE_CACHE.get_or_init(|| Mutex::new(None));
    let mut guard = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ref cached) = *guard
        && cached.path == path
        && cached.stamp == stamp
    {
        return Some(cached.clone());
    }
    let content = std::fs::read_to_string(&path).ok()?;
    let parsed = CachedConfigFile {
        path,
        stamp,
        enable_audio_cache: parse_enable_audio_cache(&content),
        prefs: prefs_from_config_text(&content),
        routing: routing_from_config_text(&content),
    };
    *guard = Some(parsed.clone());
    Some(parsed)
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[allow(non_snake_case)]
#[allow(clippy::upper_case_acronyms)]
struct MEMORYSTATUSEX {
    dwLength: u32,
    dwMemoryLoad: u32,
    ullTotalPhys: u64,
    ullAvailPhys: u64,
    ullTotalPageFile: u64,
    ullAvailPageFile: u64,
    ullTotalVirtual: u64,
    ullAvailVirtual: u64,
    ullAvailExtendedVirtual: u64,
}

#[cfg(target_os = "windows")]
unsafe extern "system" {
    fn GlobalMemoryStatusEx(lpBuffer: *mut MEMORYSTATUSEX) -> i32;
}

pub fn get_adobe_pref_str(key: &str) -> Option<String> {
    let content = load_adobe_prefs_content()?;
    let start_tag = format!("<{}>", key);
    let end_tag = format!("</{}>", key);
    // Prefs files can contain the same key more than once; the last
    // complete pair is the active one.
    let mut result = None;
    let mut search_from = 0;
    while let Some(rel_start) = content[search_from..].find(&start_tag) {
        let val_start = search_from + rel_start + start_tag.len();
        let Some(rel_end) = content[val_start..].find(&end_tag) else { break };
        let val_end = val_start + rel_end;
        result = Some(content[val_start..val_end].to_string());
        search_from = val_end + end_tag.len();
    }
    result
}

pub fn get_adobe_pref_bool(key: &str) -> Option<bool> {
    get_adobe_pref_str(key).map(|s| s.trim() == "true")
}

pub fn is_gpu_acceleration_enabled() -> bool {
    get_adobe_pref_bool("MZ.Prefs.UseGpuAcceleration").unwrap_or(true)
}

pub fn get_dynamic_cache_size() -> usize {
    static CACHE_SIZE: OnceLock<usize> = OnceLock::new();
    *CACHE_SIZE.get_or_init(|| {
        let mut total_gb = 16; // default fallback

        #[cfg(target_os = "windows")]
        {
            let mut mem_info = MEMORYSTATUSEX {
                dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
                dwMemoryLoad: 0,
                ullTotalPhys: 0,
                ullAvailPhys: 0,
                ullTotalPageFile: 0,
                ullAvailPageFile: 0,
                ullTotalVirtual: 0,
                ullAvailVirtual: 0,
                ullAvailExtendedVirtual: 0,
            };
            if unsafe { GlobalMemoryStatusEx(&mut mem_info) } != 0 {
                total_gb = mem_info.ullTotalPhys / (1024 * 1024 * 1024);
            }
        }

        #[cfg(target_os = "macos")]
        {
            let mut mem: u64 = 0;
            let mut len = std::mem::size_of::<u64>();
            unsafe {
                if let Ok(name) = std::ffi::CString::new("hw.memsize")
                    && libc::sysctlbyname(name.as_ptr(), &mut mem as *mut u64 as *mut _, &mut len, std::ptr::null_mut(), 0) == 0
                {
                    total_gb = mem / (1024 * 1024 * 1024);
                }
            }
        }

        if total_gb < 8 {
            4
        } else if total_gb < 16 {
            8
        } else if total_gb < 32 {
            16
        } else {
            32 // 32 GB or more: cache up to 32 frames for smooth scrubbing
        }
    })
}

pub fn should_avoid_audio_conform() -> bool {
    let path = match config_file_path() {
        Some(p) => p,
        None => return false,
    };

    if !path.exists() {
        if let Some(dir) = path.parent()
            && !dir.exists()
        {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(
            &path,
            "# NukeAV Importer Configuration\n\
             # Set to true/false to override, or auto to follow Adobe preferences:\n\
             # - If 'Save Media Cache files next to originals' is enabled in Adobe, we disable audio cache to avoid folder clutter.\n\
             # - If disabled in Adobe, we enable audio cache for better performance since it goes to a centralized directory.\n\
             enable_audio_cache=auto\n\
             # Optional per-clip / routing overrides:\n\
             # override_mp4=false\n\
             # override_mov=false\n\
             # disabled_extensions=\n\
             # force_software_decode=false\n\
             # audio_passthrough=false\n\
             # color_range=auto\n"
        );
    }

    if let Some(cfg) = load_cached_config()
        && let Some(enabled) = cfg.enable_audio_cache
    {
        return !enabled;
    }

    // In "auto" mode:
    if let Some(side_by_side) = get_adobe_pref_bool("BE.Prefs.MediaCache.FilesSideBySide") {
        return side_by_side; // if side-by-side (next to originals) is true, we avoid conforming.
    }

    true // default fallback
}

/// Parse per-clip importer prefs from config.txt content.
/// Keys: `force_software_decode=true|false`, `audio_passthrough=true|false`,
/// `color_range=auto|limited|full`. Unknown/malformed lines are ignored.
pub fn prefs_from_config_text(content: &str) -> crate::importer::types::ImporterPrefs {
    let mut prefs = crate::importer::types::ImporterPrefs::default();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        match (key, value) {
            ("force_software_decode", "true") => prefs.force_software = true,
            ("force_software_decode", "false") => prefs.force_software = false,
            ("audio_passthrough", "true") => prefs.audio_passthrough = true,
            ("audio_passthrough", "false") => prefs.audio_passthrough = false,
            ("color_range", "limited") => prefs.color_range_override = 0,
            ("color_range", "full") => prefs.color_range_override = 1,
            ("color_range", "auto") => prefs.color_range_override = 2,
            _ => {}
        }
    }
    prefs
}

/// Default per-clip importer prefs from NukeAV/config.txt (if present).
pub fn default_importer_prefs() -> crate::importer::types::ImporterPrefs {
    load_cached_config()
        .map(|c| c.prefs)
        .unwrap_or_default()
}

/// Number of audio channels handed to the host. Multichannel (5.1/7.1) sources
/// are downmixed to stereo: After Effects mixes in stereo, and AE/PPro both
/// accept a stereo clip from any layout.
pub fn output_channels(source_channels: i32) -> usize {
    if source_channels > 2 {
        2
    } else if source_channels < 1 {
        1
    } else {
        source_channels as usize
    }
}

/// Container-routing overrides parsed from NukeAV/config.txt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportRoutingConfig {
    pub override_mp4: bool,
    pub override_mov: bool,
    pub disabled_extensions: Vec<String>,
}

/// Parse container-routing overrides from config.txt content.
/// Keys: `override_mp4=true|false`, `override_mov=true|false`,
/// `disabled_extensions=ext1,ext2,...`.
pub fn routing_from_config_text(content: &str) -> ImportRoutingConfig {
    let mut cfg = ImportRoutingConfig::default();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "override_mp4" => match value {
                "true" => cfg.override_mp4 = true,
                "false" => cfg.override_mp4 = false,
                _ => {}
            },
            "override_mov" => match value {
                "true" => cfg.override_mov = true,
                "false" => cfg.override_mov = false,
                _ => {}
            },
            "disabled_extensions" => {
                cfg.disabled_extensions = value
                    .split(',')
                    .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            _ => {}
        }
    }
    cfg
}

/// Load container-routing overrides from NukeAV/config.txt (if present).
pub fn import_routing_config() -> ImportRoutingConfig {
    load_cached_config()
        .map(|c| c.routing)
        .unwrap_or_default()
}

/// Video codecs accepted in containers Adobe does not natively import
/// (Matroska/WebM/TS/FLV/AVI/ASF/OGV family).
fn is_open_container_codec(codec_name: &str) -> bool {
    matches!(
        codec_name,
        "av1"
            | "vp9"
            | "vp8"
            | "h264"
            | "hevc"
            | "ffv1"
            | "utvideo"
            | "magicyuv"
            | "huffyuv"
            | "prores"
            | "dnxhd"
            | "mpeg1video"
            | "mpeg2video"
            | "mpeg4"
            | "vc1"
            | "wmv3"
            | "theora"
            | "mjpeg"
            | "hap"
            | "hqx"
            | "hq_hqa"
            | "cfhd"
    )
}

/// Gate which video codecs NukeAV accepts by container extension and config:
/// - `disabled_extensions` in `config.txt` blocks any listed extension.
/// - `.mkv` / `.webm` / `.mka` / `.ts` / `.m2ts` / `.mts` / `.flv` / `.avi` /
///   `.asf` / `.wmv` / `.ogv`: accept the full open-codec set.
/// - `.bik`: `binkvideo`; `.vob`: `mpeg1video`/`mpeg2video`; `.rm`/`.rmvb`: RealVideo/H.264/HEVC.
/// - `.mov`: by default AV1/VP9/VP8 + HAP/Canopus HQX/CineForm; or all open codecs when `override_mov=true`.
/// - `.mp4`: by default AV1/VP9/VP8 only (preserving Adobe's native H.264/HEVC importer); or all open codecs when `override_mp4=true`.
pub fn is_supported_import_codec_with_config(
    path: &str,
    codec_name: &str,
    cfg: &ImportRoutingConfig,
) -> bool {
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    if let Some(ref ext_str) = ext
        && cfg.disabled_extensions.iter().any(|d| d == ext_str)
    {
        return false;
    }
    match ext.as_deref() {
        Some("webp") => codec_name == "webp",
        Some("apng") => codec_name == "apng",
        Some("bik") => codec_name == "binkvideo",
        Some("vob") => matches!(codec_name, "mpeg1video" | "mpeg2video"),
        Some("rm" | "rmvb") => {
            matches!(codec_name, "rv10" | "rv20" | "rv30" | "rv40" | "h264" | "hevc")
        }
        Some(
            "mkv" | "webm" | "mka" | "ts" | "m2ts" | "mts" | "flv" | "avi" | "asf" | "wmv" | "ogv",
        ) => is_open_container_codec(codec_name),
        Some("mp4") => {
            if cfg.override_mp4 {
                is_open_container_codec(codec_name)
            } else {
                matches!(codec_name, "av1" | "vp9" | "vp8")
            }
        }
        Some("mov") => {
            if cfg.override_mov {
                is_open_container_codec(codec_name)
            } else {
                matches!(
                    codec_name,
                    "av1" | "vp9" | "vp8" | "hap" | "hqx" | "hq_hqa" | "cfhd"
                )
            }
        }
        _ => matches!(codec_name, "av1" | "vp9" | "vp8"),
    }
}

pub fn is_supported_import_codec(path: &str, codec_name: &str) -> bool {
    is_supported_import_codec_with_config(path, codec_name, &import_routing_config())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_from_config_text_parsing() {
        let p = prefs_from_config_text(
            "# comment\nforce_software_decode=true\naudio_passthrough=true\ncolor_range=full\nunknown_key=true\n",
        );
        assert!(p.force_software);
        assert!(p.audio_passthrough);
        assert_eq!(p.color_range_override, 1);

        let p2 = prefs_from_config_text("color_range=limited\n");
        assert_eq!(p2.color_range_override, 0);
        assert!(!p2.force_software);

        let p3 = prefs_from_config_text("");
        assert_eq!(p3.color_range_override, 2);
    }

    #[test]
    fn output_channels_clamps_and_downmixes() {
        assert_eq!(output_channels(0), 1);
        assert_eq!(output_channels(1), 1);
        assert_eq!(output_channels(2), 2);
        assert_eq!(output_channels(6), 2);
        assert_eq!(output_channels(8), 2);
    }

    #[test]
    fn supported_import_codec_routes_by_container() {
        assert!(is_supported_import_codec("clip.mkv", "h264"));
        assert!(is_supported_import_codec("CLIP.MKV", "hevc"));
        assert!(is_supported_import_codec("clip.webm", "vp9"));
        assert!(is_supported_import_codec("clip.webm", "av1"));
        assert!(is_supported_import_codec("clip.webm", "vp8"));
        assert!(is_supported_import_codec("clip.mkv", "mpeg2video"));
        assert!(is_supported_import_codec("clip.mkv", "ffv1"));
        assert!(is_supported_import_codec("clip.mkv", "prores"));
        assert!(!is_supported_import_codec("clip.mkv", "vp6"));

        assert!(is_supported_import_codec("clip.mp4", "av1"));
        assert!(is_supported_import_codec("clip.mov", "vp9"));
        assert!(is_supported_import_codec("clip.mp4", "vp8"));
        assert!(!is_supported_import_codec("clip.mp4", "h264"));
        assert!(!is_supported_import_codec("clip.mov", "hevc"));
        // Adobe-native protection also covers the expanded codec set.
        assert!(!is_supported_import_codec("clip.mp4", "ffv1"));
        assert!(!is_supported_import_codec("clip.mov", "mpeg2video"));
        assert!(!is_supported_import_codec("clip.mp4", "prores"));
    }

    #[test]
    fn supported_import_codec_webp_apng() {
        assert!(is_supported_import_codec("anim.webp", "webp"));
        assert!(!is_supported_import_codec("anim.webp", "vp9"));
        assert!(is_supported_import_codec("anim.apng", "apng"));
        assert!(!is_supported_import_codec("anim.apng", "png"));
    }

    #[test]
    fn supported_import_codec_open_containers() {
        for ext in ["ts", "m2ts", "mts", "flv", "avi", "asf", "wmv", "ogv", "mka"] {
            let p = format!("clip.{ext}");
            assert!(is_supported_import_codec(&p, "h264"), "{p} h264");
            assert!(is_supported_import_codec(&p, "hevc"), "{p} hevc");
            assert!(is_supported_import_codec(&p, "mpeg2video"), "{p} mpeg2video");
            assert!(is_supported_import_codec(&p, "ffv1"), "{p} ffv1");
            assert!(is_supported_import_codec(&p, "theora"), "{p} theora");
            assert!(!is_supported_import_codec(&p, "unknowncodec"), "{p} unknown");
        }
    }

    #[test]
    fn routing_config_and_niche_formats() {
        let cfg = routing_from_config_text(
            "# comment\noverride_mp4=true\noverride_mov=false\ndisabled_extensions=.mkv, AVI\n",
        );
        assert!(cfg.override_mp4);
        assert!(!cfg.override_mov);
        assert_eq!(cfg.disabled_extensions, vec!["mkv", "avi"]);

        assert!(is_supported_import_codec_with_config("broken.mp4", "h264", &cfg));
        assert!(!is_supported_import_codec_with_config("clip.mov", "h264", &cfg));
        assert!(is_supported_import_codec_with_config("vj.mov", "hap", &cfg));
        assert!(is_supported_import_codec_with_config("edius.mov", "hqx", &cfg));
        assert!(is_supported_import_codec_with_config("cf.mov", "cfhd", &cfg));
        assert!(!is_supported_import_codec_with_config("blocked.mkv", "h264", &cfg));
        assert!(!is_supported_import_codec_with_config("blocked.AVI", "utvideo", &cfg));

        let default_cfg = ImportRoutingConfig::default();
        assert!(is_supported_import_codec_with_config("intro.bik", "binkvideo", &default_cfg));
        assert!(!is_supported_import_codec_with_config("intro.bik", "h264", &default_cfg));
        assert!(is_supported_import_codec_with_config("dvd.vob", "mpeg2video", &default_cfg));
        assert!(is_supported_import_codec_with_config("old.rmvb", "rv40", &default_cfg));
    }
}
