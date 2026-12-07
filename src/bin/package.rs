use std::process::Command;
use std::path::PathBuf;
use std::fs;

fn main() {
    println!("=== NukeAV Plugin Builder ===");
    println!("Compiling NukeAV release...");

    // 1. Build the library (use release by default, but if this package tool is built in debug/dev, compile lib in debug/dev)
    let is_debug = cfg!(debug_assertions);
    let mut args = vec!["build", "--lib"];
    if !is_debug {
        args.push("--release");
    }

    let status = Command::new("cargo")
        .args(&args)
        .env("SKIP_FFMPEG_UPDATE", "1") // <- Disable double verification check
        .status()
        .expect("Failed to run cargo build");

    if !status.success() {
        eprintln!("Build failed!");
        std::process::exit(1);
    }

    // 2. Prepare paths
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".into());
    let profile_dir = if is_debug { "debug" } else { "release" };
    let target_dir = PathBuf::from(&manifest_dir).join("target").join(profile_dir);
    let output_dir = PathBuf::from(&manifest_dir).join("output");

    if !output_dir.exists()
        && let Err(e) = fs::create_dir_all(&output_dir) {
            eprintln!("Failed to create output directory: {}", e);
            std::process::exit(1);
        }

    if cfg!(target_os = "macos") {
        let source_dylib = target_dir.join("libNukeAV.dylib");
        let bundle_dir = output_dir.join("NukeAV.bundle");
        let contents_dir = bundle_dir.join("Contents");
        let macos_dir = contents_dir.join("MacOS");

        if let Err(e) = fs::create_dir_all(&macos_dir) {
            eprintln!("Failed to create bundle directory: {}", e);
            std::process::exit(1);
        }

        let dest_bin = macos_dir.join("NukeAV");
        println!("Packaging NukeAV.bundle to {}...", output_dir.display());
        if let Err(e) = fs::copy(&source_dylib, &dest_bin) {
            eprintln!("Failed to package plugin binary: {}", e);
            std::process::exit(1);
        }

        let version = env!("CARGO_PKG_VERSION");
        let info_plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>English</string>
    <key>CFBundleExecutable</key>
    <string>NukeAV</string>
    <key>CFBundleIdentifier</key>
    <string>com.anarchbyte.NukeAV</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>NukeAV</string>
    <key>CFBundlePackageType</key>
    <string>BNDL</string>
    <key>CFBundleSignature</key>
    <string>????</string>
    <key>CFBundleVersion</key>
    <string>{version}</string>
</dict>
</plist>
"#
        );
        if let Err(e) = fs::write(contents_dir.join("Info.plist"), info_plist) {
            eprintln!("Failed to write Info.plist: {}", e);
            std::process::exit(1);
        }

        println!("Success! Your plugin is ready at: {}", bundle_dir.display());
        println!("To use it, copy this bundle to your Premiere Pro plugins folder!");
    } else {
        let source_dll = target_dir.join("NukeAV.dll");
        let dest_prm = output_dir.join("NukeAV.prm");

        // 3. Copy the compiled DLL as a .prm file
        println!("Packaging NukeAV.prm to {}...", output_dir.display());
        match fs::copy(&source_dll, &dest_prm) {
            Ok(_) => {
                println!("Success! Your plugin is ready at: {}", dest_prm.display());
                println!("To use it, copy this file to your Premiere Pro plugins folder!");
            }
            Err(e) => {
                eprintln!("Failed to package plugin: {}", e);
                std::process::exit(1);
            }
        }
    }
}
