<div align="center">

# NukeAV

### **N**ative **U**niversal **K**ernel **E**ngine for **A**udio & **V**ideo

**Edit `.mkv`, `.webm`, `.ts`, AV1, and multi-track OBS recordings directly in Adobe Premiere Pro, After Effects, Media Encoder, and Audition (2024–2027+) — no transcoding required.**

Free, open-source import **and** export plugin for Windows and macOS. Export AV1, H.264, HEVC, VP9, ProRes, HAP, animated GIF/WebP, and lossless audio straight from Adobe.

[![Latest Release](https://img.shields.io/github/v/release/AnarchByte0/NukeAV?style=for-the-badge&color=blue&cacheSeconds=300)](https://github.com/AnarchByte0/NukeAV/releases/latest)
[![Adobe CC](https://img.shields.io/badge/Adobe%20CC-2024%E2%80%932027%2B-9999FF?style=for-the-badge)](#download--install)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20macOS-lightgrey?style=for-the-badge)](#download--install)
[![License: GPLv3](https://img.shields.io/badge/License-GPLv3-green?style=for-the-badge)](#license)
<br>
[![Ko-Fi](https://img.shields.io/badge/Ko--fi-F16061?style=for-the-badge&logo=ko-fi&logoColor=white)](https://ko-fi.com/anarchbyte)
[![Buy Me A Coffee](https://img.shields.io/badge/Buy%20Me%20A%20Coffee-FFDD00?style=for-the-badge&logo=buy-me-a-coffee&logoColor=black)](https://buymeacoffee.com/anarchbyte)

[Download & Install](#download--install) • [How to Use](#how-to-use) • [Why Editors Use NukeAV](#why-editors-use-nukeav) • [Supported Formats](#supported-formats) • [Settings](#settings--troubleshooting) • [FAQ](#faq) • [For Developers](#for-developers) • [Roadmap](ROADMAP.md) • [Contributors](https://github.com/AnarchByte0/NukeAV/graphs/contributors)

**English** • [Українська](README.uk.md) • [简体中文](README.zh-CN.md)

</div>

---

## Download & Install

No coding or separate FFmpeg install needed. Download the latest ready-to-use plugin from the **[Releases page](https://github.com/AnarchByte0/NukeAV/releases/latest)**.

### Windows
1. Download **`NukeAV-*-Windows.prm`** from the latest release. *(Tip: rename it to `NukeAV.prm` and delete any older `NukeAV-*.prm` files so Adobe doesn't load duplicates.)*
2. Copy it into Adobe's shared plugins folder:
   ```text
   C:\Program Files\Adobe\Common\Plug-ins\7.0\MediaCore\
   ```
3. Restart **Premiere Pro**, **After Effects**, **Media Encoder**, or **Audition**.

### macOS
1. Download **`NukeAV-*-macOS.zip`** and unzip it to get **`NukeAV.bundle`** *(works on both Apple Silicon and Intel Macs)*.
2. Move `NukeAV.bundle` into Adobe's shared plugins folder:
   ```text
   /Library/Application Support/Adobe/Common/Plug-ins/7.0/MediaCore/
   ```
3. If macOS warns about an unidentified developer the first time you open Adobe, run this once in Terminal:
   ```bash
   sudo xattr -rd com.apple.quarantine "/Library/Application Support/Adobe/Common/Plug-ins/7.0/MediaCore/NukeAV.bundle"
   ```
4. Restart **Premiere Pro**, **After Effects**, **Media Encoder**, or **Audition**.

> [!TIP]
> **Using Linux?** [PremiereNux](https://github.com/BuggingDev/PremiereNux) installs NukeAV automatically so Premiere Pro can play H.264/Opus MP4 files under Wine (`override_mp4=true`, `enable_audio_cache=false`).

---

## How to Use

### Importing
Just **drag and drop** `.mkv`, `.webm`, `.ts`, `.m2ts`, `.flv`, `.avi`, `.wmv`, `.ogv`, `.bik`, `.vob`, `.rmvb`, or audio-only files (`.opus`, `.flac`, `.ogg`, `.ac3`, `.dts`, etc.) straight into your Project panel or timeline.

Adobe's built-in `.mp4` and `.mov` importer for H.264/HEVC stays untouched by default — NukeAV only steps in for formats Adobe doesn't handle (like AV1, VP9, VP8, HAP, Canopus HQX, and CineForm).

### Exporting
Open **File → Export → Media** (or **Adobe Media Encoder**), click the **Format** dropdown, and pick one of the NukeAV formats:

| Format Name | Best For |
| :--- | :--- |
| **`AV1 (Nuke)`** | Smallest modern video files (YouTube, web, archiving) |
| **`H.264 (Nuke)`** | Maximum compatibility everywhere, with true CRF quality |
| **`HEVC (Nuke)`** | High quality at smaller file sizes (4K, HDR) |
| **`VP9 (Nuke)`** | WebM video and **transparent background** web overlays |
| **`VP8 (Nuke)`** | Legacy WebM video and alpha overlays |
| **`ProRes (Nuke)`** | Editing masters, including **ProRes 4444 with alpha** |
| **`HAP (Nuke)`** | Real-time VJ / Resolume playback (HAP, HAP Alpha, HAP Q) |
| **`GIF (Nuke)`** | High-quality animated GIFs with custom palette & dithering |
| **`WebP (Nuke)`** | Crisp animated WebP stickers and web loops (with alpha) |
| **`Audio Only (Nuke)`** | Direct lossless **`.flac`**, **`.opus`**, or **`.ogg`** audio export |

---

## Why Editors Use NukeAV

* **Built for OBS & Multi-Track Recordings:** Drop multi-track `.mkv` or `.ts` recordings onto your timeline and every audio track shows up separately — no more remuxing or losing mic/game tracks.
* **Smooth Scrubbing & After Effects Ready:** Designed for reliable frame-accurate seeking without audio drift. Includes automatic RAM frame caching (4–32 frames based on your system memory) and preroll support for retiming plugins like **Twixtor**, **Pixel Motion Blur**, and frame blending.
* **GPU Acceleration with Safe Fallback:** Uses **NVIDIA (NVENC)**, **AMD (AMF)**, **Intel (QSV / D3D11VA)**, and **Apple VideoToolbox** where available, and automatically falls back to CPU decoding when a video profile isn't supported by your GPU.
* **Target File Size Mode:** Need a clip that fits under a Discord or Telegram upload limit? Pick **Target File Size**, enter your megabytes, and NukeAV calculates the video bitrate for you. You also get OBS-style **CBR**, **CQP**, **VBR**, and true **CRF** (including **CRF 0 lossless**).
* **Alpha Transparency & Pro Color:** Import and export straight alpha transparency (**WebM VP9/VP8**, **ProRes 4444**, **HAP Alpha**, animated **WebP/APNG**), **10-bit HDR**, **4:2:2 / 4:4:4 / RGB** modes, and separate **per-track FLAC audio stems**.
* **Cleaner Project Folders:** Follows Premiere Pro's media cache and GPU preferences automatically, and can skip creating `.cfa`/`.pek` cache clutter next to your source files.

### NukeAV vs. Paid Plugins

NukeAV is a **free, open-source** alternative to paid plugins like **Autokroma Influx** (importer) and **AfterCodecs** (exporter) — giving you both import and export in one plugin.

| Feature | NukeAV | Paid Alternatives (Influx / AfterCodecs) |
| :--- | :--- | :--- |
| **Price & License** | **Free & Open-Source** (GPLv3) | Paid (sold separately for import & export) |
| **Import + Export** | **Both in one plugin** | Separate plugins |
| **Adobe Apps** | Premiere Pro, After Effects, Media Encoder, Audition | Premiere Pro, After Effects, Media Encoder, Audition |
| **GPU Acceleration** | D3D11VA, CUDA, VideoToolbox, NVENC, AMF, QSV | Varies by codec & plugin |
| **Native Adobe `.mp4`/`.mov`** | Preserved by default (optional override) | Configurable |

---

## Supported Formats

| Category | Import (Open in Adobe) | Export (Render from Adobe) |
| :--- | :--- | :--- |
| **Containers** | `.mkv`, `.mka`, `.webm`, `.ts`, `.m2ts`, `.flv`, `.avi`, `.asf`, `.wmv`, `.ogv`, `.bik`, `.vob`, `.rm`/`.rmvb`, `.webp`, `.apng`, `.mp4`, `.mov` | `.mp4` (faststart), `.mov`, `.mkv`, `.webm`, `.3gp`, `.gif`, `.webp`, `.flac`, `.opus`, `.ogg` |
| **Popular Video** | AV1, VP9, VP8, H.264, HEVC, ProRes, DNxHD, MJPEG, animated WebP & APNG | AV1, H.264, HEVC, VP9, VP8, ProRes (incl. 4444 Alpha), HAP, animated GIF & WebP |
| **Audio** | AAC, Opus, AC3 / E-AC3, DTS, TrueHD, MP3, MP2, FLAC, Vorbis, ALAC, WMA, PCM *(multi-track supported; 5.1/7.1 downmixed to stereo by default)* | AAC, Opus, PCM, FLAC *(plus per-track FLAC stems)* |
| **GPU Support** | D3D11VA & CUDA (Windows), VideoToolbox (macOS), automatic CPU fallback | NVENC (NVIDIA), AMF (AMD), QSV (Intel), VideoToolbox (macOS) |
| **Color & Alpha** | 8-bit, 10-bit+, HDR, WebM & lossless alpha | 8-bit 4:2:0, 10-bit HDR, 4:2:2, 4:4:4, RGB, CRF 0 lossless, alpha (ProRes 4444 / HAP / WebM / WebP) |

<details>
<summary><b>Full Codec & Container List</b></summary>

* **Video decoders:** AV1 (`dav1d`, `libaom`), VP9, VP8 (including WebM alpha via `libvpx`), H.264, HEVC, HAP / HAP Alpha, Canopus HQX, CineForm, FFV1, Ut Video, MagicYUV, HuffYUV, ProRes, DNxHD, Bink, RealVideo, MPEG-1/2/4, VC-1/WMV3, Theora, MJPEG, animated WebP & APNG (alpha).
* **Video encoders:** AV1 (NVENC, AMF, QSV, `SVT-AV1`, `libaom`), VP9, VP8, H.264 & HEVC (NVENC, AMF, QSV, VideoToolbox, `libx264`, `libx264rgb`, `libx265` with true CRF), ProRes (`prores_ks`, 4444 alpha), HAP / HAP Alpha / HAP Q, animated GIF (median-cut palette + Sierra/Floyd/Bayer dither), animated WebP (lossy/lossless + alpha).
* **Audio-only import:** `.opus`, `.ogg`/`.oga`, `.flac`, `.ac3`, `.eac3`, `.dts`, `.dtshd`, `.mp3`, `.mka`.
* **Default MP4/MOV behavior:** In `.mp4`, NukeAV handles AV1/VP9/VP8 by default. In `.mov`, it handles AV1/VP9/VP8/HAP/HQX/CineForm. Adobe's native H.264/HEVC importer is never hijacked unless you enable `override_mp4=true` or `override_mov=true` in `config.txt`.
* **Export quality guards:** Built-in odd-resolution check for 4:2:0 exports, even-width check for 4:2:2 exports, and custom FFmpeg `key=val` flags for power users.

</details>

---

## Settings & Troubleshooting

Everything works out of the box — you don't need to edit anything. If you want to tweak behavior, NukeAV creates an optional settings file on first run:

- **Windows:** `%APPDATA%\NukeAV\config.txt`
- **macOS:** `~/Library/Application Support/NukeAV/config.txt`

| Setting | What It Does |
| :--- | :--- |
| `enable_audio_cache=auto \| true \| false` | `auto` follows Premiere's cache preference; `false` skips creating `.cfa`/`.pek` files; `true` enables Adobe audio conforming. |
| `override_mp4=false \| true` | Set to `true` to let NukeAV open H.264/HEVC `.mp4` files that Adobe refuses to import (or Opus-in-MP4). |
| `override_mov=false \| true` | Set to `true` to let NukeAV also handle H.264/HEVC/ProRes `.mov` files. |
| `disabled_extensions=ext1,ext2` | Comma-separated extensions to ignore (for example `avi,wmv`) if you prefer another plugin for them. |
| `force_software_decode=false \| true` | Always use CPU decoding instead of your GPU (useful if a driver causes glitches). |
| `audio_passthrough=false \| true` | Keep 5.1/7.1 surround channels instead of downmixing to stereo. |
| `color_range=auto \| limited \| full` | Override the detected color range for imported clips. |
| `NUKEAV_DEBUG=1` | Environment variable that writes a detailed `NukeAV.log` next to `config.txt` (auto-truncated above 10 MB) for bug reports. |

---

## FAQ

**How do I import MKV, AV1, VP9, or Opus files into Premiere Pro without transcoding?**
Copy `NukeAV.prm` (Windows) or `NukeAV.bundle` (macOS) into Adobe's `MediaCore` plugins folder and restart Premiere Pro. You can then drag `.mkv`, `.webm`, `.ts`, `.m2ts`, `.flv`, `.avi`, `.ogv`, `.wmv`, `.bik`, `.vob`, `.rmvb`, and audio-only files straight onto your timeline.

**Is NukeAV really free?**
Yes. NukeAV is free and open-source under GPLv3 (with the Adobe SDK Linking Exception) — a single-plugin alternative to paid tools like Autokroma Influx and AfterCodecs.

**Will NukeAV break Adobe's built-in MP4 / MOV import?**
No. By default it leaves Adobe's native H.264/HEVC importer completely alone. Turn on `override_mp4=true` or `override_mov=true` in `config.txt` only if you want NukeAV to take over specific broken or Opus-in-MP4 files.

**Does it support multi-track audio (like OBS recordings)?**
Yes. Every audio track in multi-track MKV, TS, or MOV files appears as its own audio stream in Premiere Pro and After Effects.

**Does NukeAV work on Linux?**
Yes, via Wine using [PremiereNux](https://github.com/BuggingDev/PremiereNux).

**Something didn't import or export properly — how do I report it?**
Set `NUKEAV_DEBUG=1`, reproduce the issue, and [open a bug report](https://github.com/AnarchByte0/NukeAV/issues/new/choose) with `NukeAV.log` attached.

---

## For Developers

<details>
<summary><b>Building from Source, Benchmark & Architecture</b></summary>

### Prerequisites
* **Windows:** Windows 10/11, [Rust](https://rustup.rs/) (Edition 2024), Visual Studio Build Tools (MSVC C++), Git, CMake, and LLVM (`libclang`).
* **macOS:** macOS 11.0+, [Rust](https://rustup.rs/) (Edition 2024), Xcode Command Line Tools, and Homebrew dependencies:
  ```bash
  brew install cmake ninja nasm
  ```

### Adobe Premiere Pro C++ SDK
Because Adobe's SDK headers are proprietary, they are not included in this repository:
1. Download the **Premiere Pro C++ SDK** (**24.0+** recommended for 2024–2027+ compatibility) from the [Adobe Developer Portal](https://developer.adobe.com/premiere-pro/).
2. Place the `.zip` archive (or extracted SDK folder) into `sdk/`, or set `ADOBE_SDK_DIR` to the SDK's `Examples/Headers` directory.

### Compile & Package
```bash
cargo build --release
```
On Windows, build and package `output/NukeAV.prm` in one step:
```bash
cargo run --release --bin package
```

### Decode Benchmark
```bash
cargo run --release --bin bench -- <file> [frames]
```

> [!NOTE]
> **First build time:** The first release build clones `vcpkg` and compiles FFmpeg 9.1 statically along with `aom`, `svt-av1`, `dav1d`, `libvpx`, `libx264`, `libx265`, `libwebp`, and `libsnappy` (~15–40 minutes depending on CPU). Subsequent builds take seconds.
>
> **Fast type-checking & tests:** Set `SKIP_FFMPEG_BUILD=1` to skip compiling FFmpeg when running `cargo check`, `cargo clippy`, or `cargo test`.

### Architecture Overview
* **`src/lib.rs`** — Main plugin entry points (`xImportEntry` and `xSDKExport`) exported for Adobe MediaCore.
* **`src/ffi/`** — Raw FFI bindings (`adobe.rs` generated via `bindgen` from `wrapper.hpp`, plus `ffmpeg.rs` / `ffmpeg_bindings_cache.rs`).
* **`src/plugin/importer/`** — Importer selectors, format registration, metadata cache, async frame worker, and isolated audio/video demuxers.
* **`src/plugin/exporter/`** — Exporter selectors, dynamic parameter UI, summary/query handlers, and FFmpeg encoding pipeline.
* **`src/plugin/shared.rs`** — Pixel format and color space conversion helpers shared between importer and exporter.
* **`src/utils/`** — `UIBuilder`, UTF-16 helpers, RAM detection, container/codec routing, and Adobe preference readers.

</details>

---

## License

Licensed under the **GNU General Public License v3.0** with the **Adobe SDK Linking Exception** under **AnarchByte**. See [LICENSE](LICENSE) for full details.

FFmpeg and its bundled codecs (`dav1d`, `aom`, `svt-av1`, `libvpx`, `x264`, `x265`, `webp`, `snappy`) are subject to their respective LGPL/GPL/BSD and third-party licenses.

<sub>Adobe Premiere Pro, After Effects, Media Encoder, Audition, Autokroma Influx, and AfterCodecs are trademarks of their respective owners. NukeAV is an independent open-source project.</sub>
