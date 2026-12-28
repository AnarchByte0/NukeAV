// Force build script rerun
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::fs;

/// vcpkg commit with the FFmpeg 9.1 port. Bindings are generated from the
/// installed FFmpeg headers, so this pin only controls which FFmpeg version is
/// built. Override with `VCPKG_COMMIT` to test another port version.
const VCPKG_PINNED_COMMIT: &str = "2b79905aad2ce7189465c685f90636347f3ba767";

/// Boolean env flags use an explicit allowlist so typos like `off`/`no`
/// cannot accidentally enable the flag (e.g. `SKIP_FFMPEG_BUILD=off`
/// must not skip the FFmpeg build).
fn env_flag(name: &str) -> bool {
    match env::var(name) {
        Ok(value) => {
            let value = value.trim();
            matches!(value, "1" | "true" | "TRUE" | "True" | "yes" | "YES" | "on" | "ON")
        }
        Err(_) => false,
    }
}

/// Check out the pinned vcpkg commit (or `VCPKG_COMMIT`). Returns false when
/// the directory is not a git checkout or the checkout failed.
fn checkout_vcpkg_commit(vcpkg_dir: &Path) -> bool {
    let commit = env::var("VCPKG_COMMIT").unwrap_or_else(|_| VCPKG_PINNED_COMMIT.to_string());

    if let Ok(output) = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(vcpkg_dir)
        .output()
        && String::from_utf8_lossy(&output.stdout).trim() == commit
    {
        return true;
    }

    // Make sure the pinned object exists locally before detaching. A
    // direct SHA fetch can fail with "not our ref" on shallow or
    // single-branch clones restored from CI caches, so fall back to
    // unshallowing and fetching all refs.
    let has_commit = |dir: &Path, commit: &str| {
        Command::new("git")
            .args(["cat-file", "-e", &format!("{commit}^{{commit}}")])
            .current_dir(dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    };
    if !has_commit(vcpkg_dir, &commit) {
        let _ = Command::new("git")
            .args(["fetch", "origin", &commit])
            .current_dir(vcpkg_dir)
            .status();
        if !has_commit(vcpkg_dir, &commit) {
            let is_shallow = Command::new("git")
                .args(["rev-parse", "--is-shallow-repository"])
                .current_dir(vcpkg_dir)
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "true")
                .unwrap_or(false);
            if is_shallow {
                let _ = Command::new("git")
                    .args(["fetch", "--unshallow", "origin"])
                    .current_dir(vcpkg_dir)
                    .status();
            }
            let _ = Command::new("git")
                .args(["fetch", "origin"])
                .current_dir(vcpkg_dir)
                .status();
        }
    }
    if !has_commit(vcpkg_dir, &commit) {
        return false;
    }

    let status = Command::new("git")
        .args(["checkout", "--detach", &commit])
        .current_dir(vcpkg_dir)
        .status();

    matches!(status, Ok(s) if s.success())
}

fn bootstrap_vcpkg(vcpkg_dir: &Path, target_os: &str) -> bool {
    let status = if target_os == "windows" {
        Command::new("cmd")
            .args(["/C", "bootstrap-vcpkg.bat"])
            .current_dir(vcpkg_dir)
            .status()
    } else if target_os == "macos" {
        // macOS: try sh first (bootstrap-vcpkg.sh), fall back to bash if needed
        match Command::new("sh")
            .arg("bootstrap-vcpkg.sh")
            .current_dir(vcpkg_dir)
            .status()
        {
            Ok(sh_status) if sh_status.success() => Ok(sh_status),
            _ => Command::new("bash")
                .arg("bootstrap-vcpkg.sh")
                .current_dir(vcpkg_dir)
                .status(),
        }
    } else {
        // Linux - use sh
        Command::new("sh")
            .arg("bootstrap-vcpkg.sh")
            .current_dir(vcpkg_dir)
            .status()
    };
    matches!(status, Ok(s) if s.success())
}

/// With SKIP_FFMPEG_BUILD=1 there are no real FFmpeg libraries to link,
/// so `cargo test` fails at link time with dozens of unresolved symbols.
/// Link real libs when a vcpkg/FFMPEG_INCLUDE_DIR layout provides them;
/// otherwise compile generated C stubs for every FFmpeg binding function
/// (test-only: pure-logic tests must still link and run). `avcodec_get_name`
/// gets a generated id->name table because stream-selection tests depend
/// on codec names.
fn link_ffmpeg_for_skip_build(vcpkg_dir: &Path, triplet: &str, out_dir: &Path) {
    let mut lib_dirs: Vec<PathBuf> = Vec::new();
    if let Ok(inc) = env::var("FFMPEG_INCLUDE_DIR")
        && let Some(parent) = Path::new(&inc).parent()
    {
        lib_dirs.push(parent.join("lib"));
    }
    lib_dirs.push(vcpkg_dir.join("installed").join(triplet).join("lib"));

    // Only link a directory when it provides all five libraries
    // (static or shared); a partial directory must fall through to the
    // next candidate/stubs instead of leaving unresolved symbols.
    for dir in &lib_dirs {
        let lib_present = |name: &str| {
            dir.join(format!("{name}.lib")).exists()
                || dir.join(format!("lib{name}.a")).exists()
                || dir.join(format!("lib{name}.dylib")).exists()
                || dir.join(format!("lib{name}.so")).exists()
                || dir.join(format!("lib{name}.dll.a")).exists()
        };
        if ["avcodec", "avformat", "avutil", "swscale", "swresample"]
            .iter()
            .all(|name| lib_present(name))
        {
            println!("cargo:rustc-link-search=native={}", dir.display());
            for name in ["avcodec", "avformat", "avutil", "swscale", "swresample"] {
                println!("cargo:rustc-link-lib={name}");
            }
            return;
        }
    }

    let bindings_path = out_dir.join("ffmpeg_bindings.rs");
    let Ok(bindings) = fs::read_to_string(&bindings_path) else {
        panic!(
            "SKIP_FFMPEG_BUILD is set but generated FFmpeg bindings not found at {}; \
             cannot build test stubs",
            bindings_path.display()
        );
    };
    let mut names: Vec<String> = Vec::new();
    let mut codec_ids: Vec<(i32, String)> = Vec::new();
    let mut in_extern = false;
    for line in bindings.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("unsafe extern \"C\" {") {
            in_extern = true;
            continue;
        }
        if in_extern && trimmed == "}" {
            in_extern = false;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("pub const AV_CODEC_ID_")
            && let Some(eq) = rest.find('=')
        {
            let codec = rest[..eq].split(':').next().unwrap_or("").trim().to_ascii_lowercase()
                .replace("libvpx_vp9", "libvpx-vp9")
                .replace("libvpx_vp8", "libvpx-vp8")
                .replace("libaom_av1", "libaom-av1");
            let value: i32 = rest[eq + 1..]
                .trim()
                .trim_end_matches(';')
                .trim()
                .parse()
                .unwrap_or(-1);
            if value >= 0 && !codec_ids.iter().any(|(v, _)| *v == value) {
                codec_ids.push((value, codec));
            }
            continue;
        }
        if in_extern
            && let Some(rest) = trimmed.strip_prefix("pub fn ")
            && let Some(paren) = rest.find('(')
        {
            let name = rest[..paren].trim().to_string();
            // Only FFmpeg symbols: the bindings also contain CRT/libc
            // declarations pulled in via system headers, which must
            // keep resolving to the real CRT.
            let is_ffmpeg = name.starts_with("av")
                || name.starts_with("sws_")
                || name.starts_with("swr_");
            if is_ffmpeg && !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        }
    }
    if names.is_empty() {
        panic!(
            "SKIP_FFMPEG_BUILD is set but no FFmpeg symbols were parsed from {}; \
             the bindgen output format may have changed",
            bindings_path.display()
        );
    }
    let mut src = String::from("#include <stddef.h>\n");
    for (value, codec) in &codec_ids {
        src.push_str(&format!("static const char codec_name_{value}[] = \"{codec}\";\n"));
    }
    for name in &names {
        if name == "avcodec_get_name" {
            src.push_str("const char *avcodec_get_name(int id) {\n    switch (id) {\n");
            for (value, _) in &codec_ids {
                src.push_str(&format!("        case {value}: return codec_name_{value};\n"));
            }
            src.push_str("        default: return NULL;\n    }\n}\n");
        } else {
            src.push_str(&format!("long long {name}(void) {{ return 0; }}\n"));
        }
    }
    let stub_path = out_dir.join("ffmpeg_test_stubs.c");
    if fs::write(&stub_path, src).is_ok() {
        cc::Build::new().file(&stub_path).compile("ffmpeg_test_stubs");
    }
}

fn hack_portfile(vcpkg_dir: &Path, target_os: &str) {
    let portfile = vcpkg_dir.join("ports").join("ffmpeg").join("portfile.cmake");

    // Start from a clean portfile when this is a git checkout; on a
    // cache-restored/non-git tree the checkout fails and we fall back to
    // the on-disk content (already-patched trees are detected below).
    let _ = Command::new("git")
        .args(["checkout", "--", "ports/ffmpeg/portfile.cmake"])
        .current_dir(vcpkg_dir)
        .status();

    let content = fs::read_to_string(&portfile).unwrap_or_else(|e| {
        panic!("Cannot read FFmpeg portfile at {}: {} (vcpkg tree incomplete?)", portfile.display(), e)
    });

    // Idempotent: a previously patched portfile needs no second patch.
    if content.contains("--disable-everything --enable-decoder=vp8") {
        return;
    }
    
    let hwaccel_flags = if target_os == "windows" {
        " --enable-nvdec --enable-hwaccel=hevc_nvdec,h264_nvdec,av1_nvdec,vp9_nvdec,h264_d3d11va,h264_d3d11va2,hevc_d3d11va,hevc_d3d11va2,av1_d3d11va,av1_d3d11va2,vp9_d3d11va,vp9_d3d11va2"
    } else if target_os == "macos" {
        " --enable-hwaccel=h264_videotoolbox,hevc_videotoolbox,av1_videotoolbox,vp9_videotoolbox"
    } else {
        ""
    };

    let platform_encoders = if target_os == "windows" {
        ",h264_nvenc,hevc_nvenc,h264_amf,hevc_amf,h264_qsv,hevc_qsv"
    } else if target_os == "macos" {
        ",h264_videotoolbox,hevc_videotoolbox,prores_videotoolbox"
    } else {
        ""
    };

    let minimal_flags = format!(
        "--disable-everything --enable-decoder=vp8,vp9,av1,libdav1d,libaom_av1,libvpx-vp9,libvpx,av1_cuvid,av1_qsv,h264,hevc,ffv1,utvideo,magicyuv,huffyuv,prores,dnxhd,mpeg1video,mpeg2video,mpeg4,vc1,wmv3,theora,mjpeg,webp,apng,hap,bink,rv10,rv20,rv30,rv40,hqx,hq_hqa,cfhd,aac,opus,ac3,eac3,dca,truehd,mp3,mp2,flac,vorbis,alac,wmav2,wmapro,binkaudio_dct,binkaudio_rdft,cook,ra_144,ra_288,sipr,pcm_s16le,pcm_s24le,pcm_f32le,pcm_s16be,pcm_s24be,pcm_s32le,pcm_u8{} --enable-encoder=libvpx_vp8,libvpx_vp9,libaom_av1,libsvtav1,av1_nvenc,av1_amf,av1_qsv{},aac,opus,pcm_s16le,flac,libx264,libx264rgb,libx265,libwebp_anim,libwebp,gif,prores_ks,hap --enable-libsvtav1 --enable-libx264 --enable-libx265 --enable-libwebp --enable-libsnappy --enable-parser=vp8,vp9,av1,h264,hevc,mpegvideo,mpeg4video,vc1,aac,opus,ac3,dca,mlp,mpegaudio,flac,vorbis --enable-demuxer=matroska,webm,mov,mp4,m4a,3gp,3g2,mj2,ogg,flv,mpegts,mpegps,avi,asf,flac,mp3,ac3,dts,webp,apng,bink,rm --enable-muxer=webm,matroska,mp4,mov,ipod,null,3gp,gif,webp,flac,ogg,opus --enable-bsf=vp9_superframe,extract_extradata,aac_adtstoasc,av1_metadata,av1_frame_merge --enable-protocol=file",
        hwaccel_flags, platform_encoders
    );
    
    let new_content = content.replace(
        "set(OPTIONS \"--enable-pic",
        &format!("set(OPTIONS \"{} --enable-pic", minimal_flags)
    );
    if new_content == content {
        panic!(
            "FFmpeg portfile patch did not apply: expected `set(OPTIONS \"--enable-pic` in {}",
            portfile.display()
        );
    }
    fs::write(&portfile, &new_content).unwrap_or_else(|e| {
        panic!("Cannot write patched FFmpeg portfile at {}: {}", portfile.display(), e)
    });
}

const FFMPEG_WRAPPER_HEADER: &str = r#"
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/avutil.h>
#include <libavutil/channel_layout.h>
#include <libavutil/dict.h>
#include <libavutil/error.h>
#include <libavutil/frame.h>
#include <libavutil/hwcontext.h>
#include <libavutil/imgutils.h>
#include <libavutil/log.h>
#include <libavutil/opt.h>
#include <libavutil/pixdesc.h>
#include <libavutil/samplefmt.h>
#include <libavutil/version.h>
#include <libswscale/swscale.h>
#include <libswresample/swresample.h>
"#;

fn ffmpeg_include_dir(vcpkg_dir: &Path, triplet: &str, allow_env_override: bool) -> Option<PathBuf> {
    // Only honor FFMPEG_INCLUDE_DIR when no FFmpeg is being built/linked
    // (SKIP_FFMPEG_BUILD): otherwise bindings could come from a different
    // FFmpeg than the one vcpkg links against.
    if allow_env_override
        && let Ok(dir) = env::var("FFMPEG_INCLUDE_DIR")
    {
        let path = PathBuf::from(dir);
        if path.join("libavcodec").join("avcodec.h").exists() {
            return Some(path);
        }
    }
    let path = vcpkg_dir.join("installed").join(triplet).join("include");
    if path.join("libavcodec").join("avcodec.h").exists() {
        Some(path)
    } else {
        None
    }
}

/// Generate the FFmpeg FFI directly from the installed headers so the bindings
/// always match the FFmpeg version vcpkg actually built.
fn generate_ffmpeg_bindings(include_dir: &Path, out_dir: &Path) {
    let builder = bindgen::Builder::default()
        .header_contents("ffmpeg_wrapper.h", FFMPEG_WRAPPER_HEADER)
        .clang_arg(format!("-I{}", include_dir.display()))
        .prepend_enum_name(false)
        .layout_tests(false);

    // The bundled clang on Windows does not know where the C runtime headers
    // are; reuse the same MinGW include roots as the Adobe bindings above.
    #[cfg(windows)]
    let builder = {
        let mut builder = builder;
        // clang.exe defaults to the MSVC target even when Rust targets MinGW;
        // that makes MinGW's headers expand __declspec in places clang rejects.
        if matches!(env::var("CARGO_CFG_TARGET_ENV").as_deref(), Ok("gnu")) {
            let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
            let triplet = if arch == "x86" {
                "i686-w64-windows-gnu"
            } else {
                "x86_64-w64-windows-gnu"
            };
            builder = builder.clang_arg(format!("--target={}", triplet));
        }
        for sys_inc in &[
            r"C:\msys64\ucrt64\include",
            r"C:\msys64\mingw64\include",
        ] {
            let path = Path::new(sys_inc);
            if path.exists() {
                builder = builder.clang_arg(format!("-isystem{}", path.display()));
            }
        }
        // GCC's private headers (mm_malloc.h, stddef.h, ...) live under
        // mingw64/lib/gcc/<target>/<version>/include.
        if let Ok(targets) = fs::read_dir(r"C:\msys64\mingw64\lib\gcc") {
            for target in targets.flatten() {
                if let Ok(versions) = fs::read_dir(target.path()) {
                    for version in versions.flatten() {
                        let include = version.path().join("include");
                        if include.exists() {
                            builder = builder.clang_arg(format!("-isystem{}", include.display()));
                        }
                    }
                }
            }
        }
        builder
    };

    let bindings = builder
        .generate()
        .unwrap_or_else(|e| panic!("Cannot generate FFmpeg bindings from {}: {:?}", include_dir.display(), e));

    let path = out_dir.join("ffmpeg_bindings.rs");
    bindings
        .write_to_file(&path)
        .expect("Couldn't write FFmpeg bindings!");
}

fn run_command_streaming(cmd_program: &Path, cmd_args: &[&str], current_dir: &Path) -> std::process::ExitStatus {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;

    eprintln!("Running: {} {}", cmd_program.display(), cmd_args.join(" "));

    let mut child = Command::new(cmd_program)
        .args(cmd_args)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .current_dir(current_dir)
        .spawn()
        .expect("Failed to spawn process");

    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for l in reader.lines().map_while(Result::ok) {
            eprintln!("{l}");
        }
    }

    child.wait().expect("Failed to wait on child process")
}

fn main() {
    // Get target info early
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();

    // Ensure vcpkg binary cache directory exists if specified
    if let Ok(cache_dir) = env::var("VCPKG_DEFAULT_BINARY_CACHE") {
        let _ = fs::create_dir_all(cache_dir);
    }

    // Auto-detect LLVM / libclang if not explicitly set
    if env::var("LIBCLANG_PATH").is_err() {
        if target_os == "windows" {
            for candidate in &[
                r"C:\Program Files\LLVM\bin",
                r"C:\Program Files (x86)\LLVM\bin",
                r"C:\msys64\clang64\bin",
                r"C:\msys64\mingw64\bin",
            ] {
                let candidate_path = Path::new(candidate);
                if candidate_path.join("libclang.dll").exists() {
                    unsafe {
                        env::set_var("LIBCLANG_PATH", candidate_path);
                    }
                    break;
                }
            }
            // Visual Studio bundled LLVM (VC.Llvm.Clang component):
            // <ProgramFiles>\Microsoft Visual Studio\<edition>\VC\Tools\Llvm\[x64\]bin
            if env::var("LIBCLANG_PATH").is_err() {
                let mut vs_roots: Vec<PathBuf> =
                    vec![PathBuf::from(r"C:\Program Files\Microsoft Visual Studio")];
                for var in ["ProgramFiles", "ProgramFiles(x86)"] {
                    if let Ok(root) = env::var(var) {
                        vs_roots.push(PathBuf::from(root).join("Microsoft Visual Studio"));
                    }
                }
                'vs_search: for root in &vs_roots {
                    let Ok(editions) = fs::read_dir(root) else { continue };
                    for edition in editions.flatten() {
                        for sub in [r"VC\Tools\Llvm\x64\bin", r"VC\Tools\Llvm\bin"] {
                            let candidate = edition.path().join(sub);
                            if candidate.join("libclang.dll").exists() {
                                unsafe {
                                    env::set_var("LIBCLANG_PATH", &candidate);
                                }
                                break 'vs_search;
                            }
                        }
                    }
                }
            }
        } else if target_os == "macos" {
            for candidate in &[
                "/Library/Developer/CommandLineTools/usr/bin",
                "/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin",
                "/opt/homebrew/opt/llvm/bin",
                "/usr/local/opt/llvm/bin",
                "/usr/bin",
            ] {
                let candidate_path = Path::new(candidate);
                if candidate_path.join("libclang.dylib").exists() || candidate_path.join("libclang.so").exists() {
                    unsafe {
                        env::set_var("LIBCLANG_PATH", candidate_path);
                    }
                    break;
                }
            }
        } else {
            // Linux
            for candidate in &[
                "/usr/lib/llvm-18/bin",
                "/usr/lib/llvm-17/bin",
                "/usr/lib/llvm-16/bin",
                "/usr/lib/llvm-15/bin",
                "/usr/bin",
            ] {
                let candidate_path = Path::new(candidate);
                if candidate_path.join("libclang.so").exists() || candidate_path.join("libclang.so.18").exists() {
                    unsafe {
                        env::set_var("LIBCLANG_PATH", candidate_path);
                    }
                    break;
                }
            }
        }
    }

    println!("cargo:rustc-check-cfg=cfg(ffmpeg_fallback_bindings)");
    println!("cargo:rerun-if-changed=src/ffi/wrapper.hpp");
    println!("cargo:rerun-if-changed=src/ffi/ffmpeg_bindings_cache.rs");
    for var in [
        "SKIP_FFMPEG_BUILD",
        "SKIP_FFMPEG_UPDATE",
        "VCPKG_COMMIT",
        "VCPKG_ROOT",
        "FFMPEG_INCLUDE_DIR",
        "ADOBE_SDK_DIR",
        "VCPKG_DEFAULT_BINARY_CACHE",
        "LIBCLANG_PATH",
    ] {
        println!("cargo:rerun-if-env-changed={}", var);
    }
    
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    
    // 1. Setup Adobe SDK (Find Windows or Mac SDK zip file or existing directory)
    // Recursively locate the SDK's `Headers` directory (containing `PrSDKImport.h`)
    // so any SDK version/layout (24.0, 26.0, 27.0, spaces or underscores, nested folders) works.
    fn find_sdk_headers(base: &Path) -> Option<PathBuf> {
        if !base.exists() {
            return None;
        }
        if base.join("PrSDKImport.h").exists() {
            return Some(base.to_path_buf());
        }
        for entry in fs::read_dir(base).ok()?.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str())
                    && name == "__MACOSX" {
                        continue;
                    }
                if let Some(found) = find_sdk_headers(&p) {
                    return Some(found);
                }
            }
        }
        None
    }

    let sdk_headers = if let Ok(custom_dir) = env::var("ADOBE_SDK_DIR") {
        PathBuf::from(custom_dir)
    } else {
        let manifest_sdk = PathBuf::from(&manifest_dir).join("sdk");
        println!("cargo:rerun-if-changed={}", manifest_sdk.display());

        find_sdk_headers(&manifest_sdk).unwrap_or_else(|| {
            let mut zip_path = manifest_sdk.join("Premiere Pro 26.0 C++ SDK Windows.zip");
            if !zip_path.exists() {
                zip_path = manifest_sdk.join("Premiere Pro 26.0 C++ SDK Mac.zip");
            }
            if !zip_path.exists()
                && let Ok(entries) = fs::read_dir(&manifest_sdk)
                    && let Some(any_zip) = entries
                        .flatten()
                        .map(|e| e.path())
                        .find(|p| p.extension().and_then(|e| e.to_str()) == Some("zip"))
                    {
                        zip_path = any_zip;
                    }

            // Key the extraction directory by the zip's size+mtime so that
            // replacing the SDK zip actually takes effect.
            let meta = fs::metadata(&zip_path).expect("Failed to stat Adobe SDK zip in sdk/");
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let adobe_sdk_dir = out_dir.join(format!(
                "Adobe_Premiere_Pro_SDK_{:x}_{:x}",
                meta.len(),
                modified
            ));

            find_sdk_headers(&adobe_sdk_dir).unwrap_or_else(|| {
                if adobe_sdk_dir.exists() {
                    let _ = fs::remove_dir_all(&adobe_sdk_dir);
                }
                fs::create_dir_all(&adobe_sdk_dir).unwrap();

                let file = std::fs::File::open(&zip_path).expect("Failed to open Adobe SDK zip in sdk/");
                let mut archive = zip::ZipArchive::new(file).expect("Failed to parse zip archive");
                archive.extract(&adobe_sdk_dir).expect("Failed to extract Adobe SDK");

                find_sdk_headers(&adobe_sdk_dir)
                    .expect("Adobe SDK: no Headers directory containing PrSDKImport.h found after extraction")
            })
        })
    };

    // 2. Generate Premiere Pro Bindings
    let mut builder = bindgen::Builder::default()
        .header("src/ffi/wrapper.hpp")
        .rust_target(bindgen::RustTarget::nightly())
        .clang_arg(format!("-I{}", sdk_headers.display()))
        .clang_arg("-x")
        .clang_arg("c++")
        .clang_arg("-std=c++14")
        .layout_tests(false)
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()));

    // Add clang builtin includes if available
    if let Ok(llvm_path) = env::var("LIBCLANG_PATH") {
        let llvm_lib = PathBuf::from(llvm_path).parent().unwrap().join("lib").join("clang");
        if let Ok(entries) = fs::read_dir(llvm_lib) {
            for entry in entries.flatten() {
                let inc = entry.path().join("include");
                if inc.exists() {
                    builder = builder.clang_arg(format!("-isystem{}", inc.display()));
                }
            }
        }
    }
    // Also include system headers if present
    if target_os == "windows" {
        for sys_inc in &[
            r"C:\msys64\ucrt64\include",
            r"C:\msys64\mingw64\include",
        ] {
            let p = Path::new(sys_inc);
            if p.exists() {
                builder = builder.clang_arg(format!("-isystem{}", p.display()));
            }
        }
        if let Ok(root) = env::var("MINGW_ROOT") {
            for sys_inc in [
                PathBuf::from(&root).join("include"),
                PathBuf::from(&root).join("x86_64-w64-mingw32/include"),
            ] {
                if sys_inc.exists() {
                    builder = builder.clang_arg(format!("-isystem{}", sys_inc.display()));
                }
            }
        }
    } else if target_os == "macos" {
        // macOS SDK headers
        for sys_inc in &[
            "/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk/usr/include",
            "/Applications/Xcode.app/Contents/Developer/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk/usr/include",
            "/usr/local/include",
            "/usr/include",
        ] {
            let p = Path::new(sys_inc);
            if p.exists() {
                builder = builder.clang_arg(format!("-isystem{}", p.display()));
            }
        }
    } else {
        // Linux
        for sys_inc in &[
            "/usr/include",
            "/usr/local/include",
        ] {
            let p = Path::new(sys_inc);
            if p.exists() {
                builder = builder.clang_arg(format!("-isystem{}", p.display()));
            }
        }
    }

    let bindings = builder.generate();

    match bindings {
        Ok(b) => {
            let path = out_dir.join("pr_sdk_bindings.rs");
            b.write_to_file(&path)
                .expect("Couldn't write bindings!");
        }
        Err(e) => {
            panic!("Cannot generate bindings for Premiere Pro SDK: {:?}", e);
        }
    }

    // 3. Setup VCPKG and Compile FFmpeg statically
    let vcpkg_dir = if let Ok(root) = env::var("VCPKG_ROOT") {
        PathBuf::from(root)
    } else {
        out_dir.join("vcpkg")
    };
    
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let triplet = if target_os == "windows" {
        // Match the triplet to the Rust target instead of always using x64/MSVC.
        match (target_arch.as_str(), target_env.as_str()) {
            ("x86_64", "msvc") => "x64-windows-static-md",
            ("x86", "msvc") => "x86-windows-static-md",
            ("aarch64", "msvc") => "arm64-windows-static-md",
            ("x86_64", "gnu") => "x64-mingw-static",
            ("x86", "gnu") => "x86-mingw-static",
            ("aarch64", "gnu") => "arm64-mingw-static",
            _ => panic!(
                "Unsupported Windows target: arch={} env={}",
                target_arch, target_env
            ),
        }
    } else if target_os == "macos" {
        if target_arch == "aarch64" {
            "arm64-osx"
        } else {
            "x64-osx"
        }
    } else if target_os == "linux" {
        if target_arch == "aarch64" {
            "arm64-linux"
        } else {
            "x64-linux"
        }
    } else {
        "x64-osx"
    };

    let ffmpeg_features = if target_os == "windows" {
        "ffmpeg[core,avcodec,avformat,swscale,swresample,vpx,dav1d,aom,svt-av1,x264,x265,gpl,webp,snappy,nvcodec,amf,qsv]"
    } else if target_os == "macos" {
        // NOTE: vcpkg ffmpeg port has no `zstd`/`videotoolbox` features;
        // VideoToolbox is enabled by the port itself on macOS.
        "ffmpeg[core,avcodec,avformat,swscale,swresample,vpx,dav1d,aom,svt-av1,x264,x265,gpl,webp,snappy]"
    } else if target_os == "linux" {
        "ffmpeg[core,avcodec,avformat,swscale,swresample,vpx,dav1d,aom,svt-av1,x264,x265,gpl,webp,snappy,vaapi,vdpau]"
    } else {
        "ffmpeg[core,avcodec,avformat,swscale,swresample,vpx,dav1d,aom,svt-av1,x264,x265,gpl,webp,snappy]"
    };

    let skip_ffmpeg_build = env_flag("SKIP_FFMPEG_BUILD");

    // A restored CI cache can leave a vcpkg tree whose installed FFmpeg
    // headers are missing; directory existence alone is not proof of a
    // usable install, so gate the skip-update path on the actual header.
    let ffmpeg_headers_present = vcpkg_dir
        .join("installed")
        .join(triplet)
        .join("include/libavcodec/avcodec.h")
        .exists();
    let ffmpeg_installed = ffmpeg_headers_present && {
        let lib_dir = vcpkg_dir.join("installed").join(triplet).join("lib");
        ["avcodec", "avformat", "avutil", "swscale", "swresample"]
            .iter()
            .all(|name| {
                lib_dir.join(format!("{name}.lib")).exists()
                    || lib_dir.join(format!("lib{name}.a")).exists()
                    || lib_dir.join(format!("lib{name}.dylib")).exists()
                    || lib_dir.join(format!("lib{name}.so")).exists()
                    || lib_dir.join(format!("lib{name}.dll.a")).exists()
            })
    };

    // A partial cache restore may leave only a skeleton vcpkg directory
    // (no .git and/or no ports tree); drop it so the clone branch below
    // can recreate it cleanly instead of failing mid-install.
    let portfile_present = vcpkg_dir
        .join("ports/ffmpeg/portfile.cmake")
        .exists();
    if !skip_ffmpeg_build
        && vcpkg_dir.exists()
        && (!portfile_present
            || (!ffmpeg_headers_present && !vcpkg_dir.join(".git").exists()))
    {
        // Never recursively delete a user-supplied VCPKG_ROOT tree: only
        // build-owned trees (under OUT_DIR, our CI `.vcpkg` dir, or a tree
        // we cloned and marked) may be auto-deleted for a clean re-clone.
        let build_owned = vcpkg_dir.starts_with(&out_dir)
            || vcpkg_dir
                .file_name()
                .map(|n| n == ".vcpkg")
                .unwrap_or(false)
            || vcpkg_dir.join(".nukeav-vcpkg-owned").exists();
        if !build_owned {
            panic!(
                "Refusing to delete incomplete vcpkg tree at {} (VCPKG_ROOT is user-supplied). \
                 Fix or remove that directory manually, or point VCPKG_ROOT at a dedicated build tree.",
                vcpkg_dir.display()
            );
        }
        if let Err(e) = fs::remove_dir_all(&vcpkg_dir) {
            panic!("Failed to remove incomplete vcpkg tree at {}: {}", vcpkg_dir.display(), e);
        }
    }

    if skip_ffmpeg_build {
        eprintln!("SKIP_FFMPEG_BUILD is set. Skipping vcpkg compilation.");
    } else if !vcpkg_dir.exists() {
        eprintln!("Cloning vcpkg and compiling FFmpeg from source. This will take 15-40 minutes!");
        
        let status = Command::new("git")
            .args(["clone", "https://github.com/microsoft/vcpkg.git", vcpkg_dir.to_str().unwrap()])
            .status().unwrap();
        if !status.success() { panic!("Failed to clone vcpkg"); }
        // Mark as build-owned so the skeleton-cleanup above may delete it.
        let _ = fs::write(vcpkg_dir.join(".nukeav-vcpkg-owned"), "nukeav build-owned vcpkg tree\n");

        // vcpkg HEAD tracks a newer FFmpeg than our checked-in bindings
        // support, so build against a known-good commit.
        if !checkout_vcpkg_commit(&vcpkg_dir) {
            panic!("Failed to check out pinned vcpkg commit {}", VCPKG_PINNED_COMMIT);
        }

        if !bootstrap_vcpkg(&vcpkg_dir, &target_os) { panic!("Failed to bootstrap vcpkg"); }

        hack_portfile(&vcpkg_dir, &target_os);

        let vcpkg_binary = if target_os == "windows" {
            vcpkg_dir.join("vcpkg.exe")
        } else {
            vcpkg_dir.join("vcpkg")
        };

        let status = run_command_streaming(
            &vcpkg_binary,
            &[
                "install",
                &format!("{}:{}", ffmpeg_features, triplet),
                "--recurse",
            ],
            &vcpkg_dir
        );

        if !status.success() {
            panic!("Failed to install ffmpeg via vcpkg");
        }
    } else if !ffmpeg_installed || !env_flag("SKIP_FFMPEG_UPDATE") {
        // --- PINNED VCPKG UPDATE ---
        // Also taken when a cached vcpkg tree has no installed FFmpeg
        // headers (partial cache restore), even if updates are skipped.
        eprintln!("Checking out pinned vcpkg commit for FFmpeg...");
        
        let _ = Command::new("git")
            .args(["checkout", "--", "ports/ffmpeg/portfile.cmake"])
            .current_dir(&vcpkg_dir)
            .status();

        let checkout_status = checkout_vcpkg_commit(&vcpkg_dir);

        // Even if the pinned checkout failed, a tree without installed
        // headers must still go through install or the build cannot proceed.
        if checkout_status || !ffmpeg_installed {
            hack_portfile(&vcpkg_dir, &target_os);

            let vcpkg_binary = if target_os == "windows" {
                vcpkg_dir.join("vcpkg.exe")
            } else {
                vcpkg_dir.join("vcpkg")
            };

            if !vcpkg_binary.exists() && !bootstrap_vcpkg(&vcpkg_dir, &target_os) {
                panic!("Could not bootstrap vcpkg at {} and no vcpkg binary exists; cannot install FFmpeg", vcpkg_dir.display());
            }

            let status = run_command_streaming(
                &vcpkg_binary,
                &[
                    "install",
                    &format!("{}:{}", ffmpeg_features, triplet),
                    "--recurse",
                ],
                &vcpkg_dir
            );
            if !status.success() {
                if ffmpeg_installed {
                    println!("cargo:warning=Could not update FFmpeg; using the existing installation.");
                } else {
                    panic!("vcpkg install of FFmpeg failed and no usable existing installation is present");
                }
            }
        } else {
            println!("cargo:warning=Could not check out the pinned vcpkg commit; using the existing FFmpeg installation.");
        }
    }

    // Bindings come from the actual headers vcpkg installed. SKIP_FFMPEG_BUILD
    // falls back to the checked-in FFmpeg 9 cache for local type-checking.
    let vcpkg_include = vcpkg_dir.join("installed").join(triplet).join("include");
    if vcpkg_include.exists() {
        println!("cargo:rerun-if-changed={}", vcpkg_include.display());
    }
    match ffmpeg_include_dir(&vcpkg_dir, triplet, skip_ffmpeg_build) {
        Some(include_dir) => generate_ffmpeg_bindings(&include_dir, &out_dir),
        None if skip_ffmpeg_build => {
            // The checked-in cache is Windows-generated (va_list = *mut c_char
            // and no __va_list_tag type), so crate code must not use SysV
            // va_list types when these fallback bindings are in effect.
            println!("cargo:rustc-cfg=ffmpeg_fallback_bindings");
            let fallback = PathBuf::from(&manifest_dir)
                .join("src")
                .join("ffi")
                .join("ffmpeg_bindings_cache.rs");
            fs::copy(&fallback, out_dir.join("ffmpeg_bindings.rs")).unwrap_or_else(|e| {
                panic!(
                    "Failed to copy FFmpeg fallback bindings from {}: {}",
                    fallback.display(),
                    e
                )
            });
        }
        None => panic!(
            "FFmpeg headers not found in {} after vcpkg install",
            vcpkg_dir.display()
        ),
    }

    if !skip_ffmpeg_build {
        unsafe {
            if env::var("VCPKG_ROOT").is_err() {
                env::set_var("VCPKG_ROOT", &vcpkg_dir);
            }
        }
        vcpkg::Config::new()
            .target_triplet(triplet)
            .find_package("ffmpeg")
            .expect("Failed to link ffmpeg from vcpkg");
    } else {
        link_ffmpeg_for_skip_build(&vcpkg_dir, triplet, &out_dir);
    }

    // Link target-specific libraries
    if target_os == "windows" {
        println!("cargo:rustc-link-lib=Secur32");
        println!("cargo:rustc-link-lib=Ncrypt");
        println!("cargo:rustc-link-lib=Crypt32");
        println!("cargo:rustc-link-lib=Bcrypt");
        println!("cargo:rustc-link-lib=Ole32");
        println!("cargo:rustc-link-lib=User32");
        println!("cargo:rustc-link-lib=Advapi32");
    } else if target_os == "macos" {
        // x265 (and other C++ deps) need libc++ on macOS.
        println!("cargo:rustc-link-lib=c++");
        // FFmpeg's VideoToolbox backend uses @available(...), which references
        // ___isPlatformVersionAtLeast from Apple Clang's libclang_rt.osx.a.
        // With ThinLTO + rustc's -nodefaultlibs, link clang_rt.osx explicitly.
        if let Ok(out) = Command::new("clang").arg("--print-resource-dir").output()
            && out.status.success()
        {
            let resource_dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let darwin_lib = Path::new(&resource_dir).join("lib").join("darwin");
            if darwin_lib.join("libclang_rt.osx.a").exists() {
                println!("cargo:rustc-link-search=native={}", darwin_lib.display());
                println!("cargo:rustc-link-lib=static=clang_rt.osx");
            }
        }
        println!("cargo:rustc-link-lib=framework=CoreFoundation");
        println!("cargo:rustc-link-lib=framework=CoreVideo");
        println!("cargo:rustc-link-lib=framework=CoreMedia");
        println!("cargo:rustc-link-lib=framework=VideoToolbox");
        println!("cargo:rustc-link-lib=framework=Metal");
        println!("cargo:rustc-link-lib=framework=AudioToolbox");
        println!("cargo:rustc-link-lib=framework=Security");
        println!("cargo:rustc-link-lib=framework=AppKit");
        println!("cargo:rustc-link-lib=iconv");
        println!("cargo:rustc-link-lib=bz2");
        println!("cargo:rustc-link-lib=z");
        // NOTE: do NOT link lzma/zstd on macOS — they are not system libs and
        // vcpkg's ffmpeg build for arm64-osx does not require them.
    }


}
