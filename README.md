<div align="center">

# NukeAV

Experimental fork branch: Windows CUDA selection and MPEG-TS seeking fixes.
See [patch notes, build instructions, and test limitations](CUDA-TS-FIX.md).

### **N**ative **U**niversal **K**ernel **E**ngine for **A**udio & **V**ideo

**Free, open-source FFmpeg 9.1 importer & exporter plugin for Adobe Premiere Pro, After Effects, Media Encoder, and Audition (2024–2027+), written in Rust.**

[![Latest Release](https://img.shields.io/github/v/release/AnarchByte0/NukeAV?style=for-the-badge&color=blue&cacheSeconds=300)](https://github.com/AnarchByte0/NukeAV/releases/latest)
[![Adobe CC](https://img.shields.io/badge/Adobe%20CC-2024%E2%80%932027%2B-9999FF?style=for-the-badge)](#installation)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20macOS-lightgrey?style=for-the-badge)](#installation)
[![License: GPLv3](https://img.shields.io/badge/License-GPLv3-green?style=for-the-badge)](#license)
<br>
[![Ko-Fi](https://img.shields.io/badge/Ko--fi-F16061?style=for-the-badge&logo=ko-fi&logoColor=white)](https://ko-fi.com/anarchbyte)
[![Buy Me A Coffee](https://img.shields.io/badge/Buy%20Me%20A%20Coffee-FFDD00?style=for-the-badge&logo=buy-me-a-coffee&logoColor=black)](https://buymeacoffee.com/anarchbyte)

[Installation](#installation) • [Why NukeAV?](#why-nukeav) • [Supported Formats](#supported-formats--hardware-acceleration) • [Key Features](#key-features) • [Configuration](#configuration) • [FAQ](#faq) • [Building from Source](#building-from-source) • [Roadmap](ROADMAP.md) • [Contributors](https://github.com/AnarchByte0/NukeAV/graphs/contributors)

**English** • [Українська](README.uk.md) • [简体中文](README.zh-CN.md)

</div>

---

Drop `.mkv`, `.webm`, `.ts`, `.m2ts`, `.flv`, `.avi`, `.wmv`, `.ogv`, `.mp4`, `.mov`, and audio-only files straight onto your **Premiere Pro**, **After Effects**, or **Audition** timeline without transcoding — and export **AV1**, **VP9**, or **VP8** (including **WebM alpha**) with hardware acceleration (**NVENC**, **AMF**, **QSV**) or high-speed **SVT-AV1**.

---

## Why NukeAV?

NukeAV is a **free, open-source** alternative to paid Adobe FFmpeg plugins such as **Autokroma Influx** (importer) and **AfterCodecs** (exporter) — combining both **import and export** in a single, statically linked Rust + FFmpeg 9.1 plugin.

| Feature | NukeAV | Paid Alternatives (Influx / AfterCodecs) |
| :--- | :--- | :--- |
| **Price & License** | **Free & Open-Source** (GPLv3) | Paid (sold separately for import & export) |
| **Import + Export** | **Both in one plugin** | Separate plugins |
| **Core Engine** | **Rust + FFmpeg 9.1** (async decode + smart RAM cache) | C++ / FFmpeg |
| **Adobe Apps** | Premiere Pro, After Effects, Media Encoder, Audition | Premiere Pro, After Effects, Media Encoder, Audition |
| **GPU Acceleration** | D3D11VA, CUDA, VideoToolbox, NVENC, AMF, QSV | Varies by codec & plugin |
| **Native Adobe `.mp4`/`.mov`** | Preserved (only handles AV1/VP9/VP8 in MP4/MOV) | Configurable |

---

## Supported Formats & Hardware Acceleration

| Feature | Import (Decode) | Export (Encode) |
| :--- | :--- | :--- |
| **Video Codecs** | **AV1** (`dav1d` / `libaom`), **VP9**, **VP8** (incl. WebM alpha via `libvpx`), **H.264 / HEVC** (`.mkv`/`.webm`), **HAP / HAP Alpha**, **Canopus HQX**, **CineForm**, **FFV1**, **Ut Video**, **MagicYUV**, **HuffYUV**, **ProRes**, **DNxHD**, **Bink**, **RealVideo**, MPEG-1/2/4, VC-1/WMV3, Theora, MJPEG, animated **WebP / APNG** (alpha) | **AV1** (NVENC, AMF, QSV, **SVT-AV1**, `libaom`), **VP9**, **VP8**, **H.264 / HEVC** (NVENC/AMF/QSV/VideoToolbox, `libx264`/`libx264rgb`/`libx265` true CRF), **ProRes** (`prores_ks`, **4444 alpha**), **HAP / HAP Alpha / HAP Q**, animated **GIF** & **WebP** |
| **Containers** | `.mkv`, `.mka`, `.webm`, `.ts`, `.m2ts`, `.flv`, `.avi`, `.asf`, `.wmv`, `.ogv`, `.bik`, `.vob`, `.rm`/`.rmvb`, `.webp`, `.apng`, `.mp4`, `.mov` *(MP4: AV1/VP9/VP8 by default; MOV: AV1/VP9/VP8/HAP/HQX/CineForm — Adobe's native H.264/HEVC importer is never hijacked unless `override_mp4`/`override_mov` is enabled)* | `.mp4` (faststart), `.mov`, `.mkv`, `.webm`, `.3gp`, `.gif`, `.webp`, **audio-only `.flac` / `.opus` / `.ogg`** |
| **Audio Codecs** | AAC, Opus, AC3 / E-AC3, DTS, TrueHD, MP3 / MP2, FLAC, Vorbis, ALAC, WMA, PCM (`swresample`, 5.1/7.1 downmixed to stereo) | **AAC**, **Opus**, **PCM** (`pcm_s16le`), **FLAC** |
| **Audio-Only & Multi-Track** | `.opus`, `.ogg`/`.oga`, `.flac`, `.ac3`, `.eac3`, `.dts`, `.dtshd`, `.mp3`, `.mka` — multi-track files expose **every audio track** as its own stream | — |
| **GPU Acceleration** | **D3D11VA** & **CUDA** (Windows), **VideoToolbox** (macOS), automatic software fallback for unsupported profiles (Hi10P, 4:2:2/4:4:4) | **NVENC** (NVIDIA), **AMF** (AMD), **QSV** (Intel) |
| **Color, Alpha & Bit Depth** | 8-bit, 10-bit+, HDR (32-bit float / 16-bit / 8-bit BGRA), straight alpha from WebM VP9/VP8 and lossless YUVA/GBRP sources | 8-bit 4:2:0, 10-bit 4:2:0 (HDR), **4:2:2 / 4:4:4 / x264 RGB & CRF 0 lossless** (`libx264`/`libx264rgb`/`libx265`/`libaom-av1`), odd-resolution guard, RGBA, **ProRes 4444 / HAP / WebM VP9/VP8 alpha**, per-track FLAC audio stems |

---

## Installation

No compilation or external FFmpeg install is required — grab the pre-built plugin from the **[Releases page](https://github.com/AnarchByte0/NukeAV/releases/latest)**.

### Windows
1. Download **`NukeAV-*-Windows.prm`** from the latest release (optionally rename it to `NukeAV.prm`, and remove any older `NukeAV-*.prm` files so Adobe doesn't load duplicates).
2. Copy it into Adobe's shared MediaCore plugins folder:
   ```text
   C:\Program Files\Adobe\Common\Plug-ins\7.0\MediaCore\
   ```
3. Restart **Adobe Premiere Pro / After Effects / Media Encoder**.

### macOS
1. Download **`NukeAV-*-macOS.zip`** from the latest release and unzip it to get **`NukeAV.bundle`** *(universal binary for Apple Silicon and Intel Macs)*.
2. Move `NukeAV.bundle` into Adobe's shared MediaCore plugins folder:
   ```text
   /Library/Application Support/Adobe/Common/Plug-ins/7.0/MediaCore/
   ```
3. If macOS Gatekeeper warns about an unidentified developer on first launch, remove the quarantine attribute:
   ```bash
   sudo xattr -rd com.apple.quarantine "/Library/Application Support/Adobe/Common/Plug-ins/7.0/MediaCore/NukeAV.bundle"
   ```
4. Restart **Adobe Premiere Pro / After Effects / Media Encoder**.

> [!TIP]
> **Linux / Wine (`PremiereNux`):** NukeAV is also used by [PremiereNux](https://github.com/BuggingDev/PremiereNux) to enable direct H.264/Opus MP4 playback in Adobe Premiere Pro on Linux via Wine (`override_mp4=true`, `enable_audio_cache=false`).

> [!TIP]
> **Where to find NukeAV in Adobe apps:**
> - **Importing:** Drag and drop `.mkv`, `.webm`, `.ts`, `.m2ts`, `.flv`, `.avi`, `.ogv`, `.wmv`, `.mp4`, `.mov`, or audio-only files directly into your Project panel.
> - **Exporting:** In the Export / Media Encoder **Format** dropdown, choose **AV1 (Nuke)**, **VP9 (Nuke)**, or **VP8 (Nuke)**.

---

## Key Features

* **Async Timeline Scrubbing & A/V Sync:** Asynchronous video importer with isolated per-stream audio demuxing (`AVDISCARD_ALL` on unused streams) so video and audio never interfere or drift out of sync when seeking.
* **After Effects Ready:** Exact rational `vidScale`/`vidSampleSize` + `vidDurationInFrames` reporting, `i128` NTSC timebase rounding, keyframe-aligned seeking, and an 8-frame preroll cache for retiming plugins (Twixtor, Pixel Motion Blur, frame blending).
* **Smart RAM Frame Cache:** Automatically detects physical system RAM (`GlobalMemoryStatusEx` on Windows, `sysctl` on macOS) and scales the frame cache from **4 to 32 frames**.
* **Multi-Track Audio & WebM Alpha:** Exposes all audio streams in multi-track MKV/TS/MOV files (e.g., OBS multi-track recordings) and decodes/exports straight alpha transparency in WebM VP9/VP8.
* **Syncs with Premiere Pro Preferences:**
  * **Audio Cache Bypass:** Reads *"Save media cache files next to originals"* to skip `.cfa`/`.pek` clutter when enabled.
  * **GPU Preference Sync:** Respects Premiere Pro's global GPU acceleration toggle.
  * **Sequence Auto-Fill:** Pre-fills default export width, height, and FPS from your active sequence.
* **OBS-Style Exporter Controls:**
  * **Encoders:** Hardware **NVENC / AMF / QSV / VideoToolbox** (macOS) + high-speed software **SVT-AV1** (`preset 0–13`), `libaom-av1`, `libvpx-vp9`, `libvpx`, `libx264`/`libx265` (true CRF), plus animated **GIF** (palette + dither) and **WebP** exporters.
  * **Rate Control:** CBR, CQP, VBR, VBR Target Quality, and **Target File Size** (auto-computes video bitrate from duration + audio bitrate for Discord/Telegram-sized outputs) with dynamic UI fields.
  * **Decode Benchmark:** `cargo run --release --bin bench -- <file> [frames]` prints sustained decode FPS (ms/frame) for performance tracking.
  * **Tuning & Muxing:** Presets, Tuning, Multipass (Single Pass, 2-Pass Quarter/Full), Look-Ahead, Adaptive Quantization, B-Frames, Film Grain synthesis, WebM Alpha, Custom FFmpeg flags (`key=val`), and `MP4` / `MKV` / `WebM` / `3GP` / `None` multiplexers.

---

## Configuration

NukeAV creates a configuration file on first run at:
- **Windows:** `%APPDATA%\NukeAV\config.txt`
- **macOS:** `~/Library/Application Support/NukeAV/config.txt`

| Option / Env Var | Description |
| :--- | :--- |
| `enable_audio_cache=auto \| true \| false` | `auto` follows Premiere's *"Save media cache files next to originals"* preference; `false` skips `.cfa`/`.pek` files; `true` enables Adobe audio conforming. |
| `override_mp4=false \| true` | Set `true` to let NukeAV also handle H.264/HEVC/etc. in `.mp4` (useful for malformed MP4 files Adobe rejects). |
| `override_mov=false \| true` | Set `true` to let NukeAV also handle H.264/HEVC/ProRes/etc. in `.mov`. |
| `disabled_extensions=ext1,ext2` | Comma-separated list of extensions to ignore (e.g., `avi,wmv`) so another importer handles them. |
| `force_software_decode=false \| true` | Default per-clip preference to force software decoding instead of GPU hardware acceleration. |
| `audio_passthrough=false \| true` | Default per-clip preference to keep 5.1/7.1 multichannel audio instead of downmixing to stereo. |
| `color_range=auto \| limited \| full` | Override detected color range for imported clips. |
| `NUKEAV_DEBUG=1` | Set as an environment variable to enable verbose diagnostic logging (`NukeAV.log` next to `config.txt`, auto-truncated above 10 MB). |

---

## FAQ

**How do I import MKV, AV1, VP9, or Opus files into Adobe Premiere Pro without transcoding?**
Copy `NukeAV.prm` (Windows) or `NukeAV.bundle` (macOS) into Adobe's `MediaCore` plug-ins folder and restart Premiere Pro. You can then drag `.mkv`, `.webm`, `.ts`, `.m2ts`, `.flv`, `.avi`, `.ogv`, `.wmv`, `.bik`, `.vob`, `.rmvb`, and audio-only `.opus`/`.flac`/`.ac3`/`.dts` files directly onto your timeline.

**Is NukeAV a free open-source alternative to Autokroma Influx and AfterCodecs?**
Yes. NukeAV is licensed under GPLv3 (with the Adobe SDK Linking Exception) and combines both an FFmpeg 9.1 importer and exporter in a single plugin.

**Does NukeAV break Adobe's native MP4 / MOV importer?**
No. By default NukeAV only takes over AV1, VP9, VP8, HAP, Canopus HQX, and CineForm in MP4/MOV so Adobe's native H.264/HEVC importer stays untouched. Set `override_mp4=true` or `override_mov=true` in `config.txt` if you want NukeAV to handle malformed or Opus-in-MP4 files.

**Does NukeAV support multi-track audio and multiple video streams?**
Yes. Multi-track recordings (such as OBS MKV/TS files) expose every audio track as its own stream in Premiere Pro and After Effects.

**Does NukeAV work on Linux?**
Yes, via Wine using [PremiereNux](https://github.com/BuggingDev/PremiereNux), which installs NukeAV automatically for direct H.264/Opus MP4 playback.

---

## Building from Source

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
On Windows, you can also build and package `output/NukeAV.prm` in one step:
```bash
cargo run --release --bin package
```

> [!NOTE]
> **First build time:** The first release build clones `vcpkg` and compiles FFmpeg 9.1 statically along with `aom`, `svt-av1`, `dav1d`, and `libvpx` (~15–40 minutes depending on CPU). Subsequent builds take seconds.
>
> **Fast type-checking & tests:** Set `SKIP_FFMPEG_BUILD=1` to skip compiling FFmpeg when running `cargo check`, `cargo clippy`, or `cargo test`.

<details>
<summary><b>Architecture Overview</b> (for contributors)</summary>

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

FFmpeg and its bundled codecs (`dav1d`, `aom`, `svt-av1`, `libvpx`) are subject to their respective LGPL/GPL/BSD and third-party licenses.

<sub>Adobe Premiere Pro, After Effects, Media Encoder, Audition, Autokroma Influx, and AfterCodecs are trademarks of their respective owners. NukeAV is an independent open-source project.</sub>
