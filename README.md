# NukeAV 🚀

[![Latest Release](https://img.shields.io/github/v/release/AnarchByte0/NukeAV?style=for-the-badge&color=blue)](https://github.com/AnarchByte0/NukeAV/releases/latest)
[![Premiere Pro](https://img.shields.io/badge/Premiere%20Pro-2024%2B-9999FF?style=for-the-badge)](#installation-)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20macOS-lightgrey?style=for-the-badge)](#installation-)
[![Ko-Fi](https://img.shields.io/badge/Ko--fi-F16061?style=for-the-badge&logo=ko-fi&logoColor=white)](https://ko-fi.com/anarchbyte)
[![Buy Me A Coffee](https://img.shields.io/badge/Buy%20Me%20A%20Coffee-FFDD00?style=for-the-badge&logo=buy-me-a-coffee&logoColor=black)](https://buymeacoffee.com/anarchbyte)

**Native AV1, VP8, VP9, and MKV/WebM (H.264/HEVC) importer & exporter plugin for Adobe Premiere Pro, After Effects, and Media Encoder (2024, 2025, 2026, 2027+) — written in Rust and powered by statically linked FFmpeg.**

Drop `.mkv`, `.webm`, `.mp4`, or `.mov` files straight onto your Premiere Pro or After Effects timeline without transcoding, and export back out with hardware acceleration (NVENC, AMF, QSV) or high-quality software encoders.

---

## Installation 📦

No compilation or external FFmpeg install is required — grab the pre-built plugin from the **[Releases page](https://github.com/AnarchByte0/NukeAV/releases/latest)**.

### Windows
1. Download **`NukeAV-*-Windows.prm`** from the latest release (you can rename it to `NukeAV.prm`).
2. Copy it into Adobe's shared MediaCore plugins folder:
   ```text
   C:\Program Files\Adobe\Common\Plug-ins\7.0\MediaCore\
   ```
3. Restart **Adobe Premiere Pro**.

### macOS
1. Download **`NukeAV-*-macOS.zip`** from the latest release and unzip it to get **`NukeAV.bundle`**.
   > The release bundle is universal: it runs on both Apple Silicon and Intel Macs.
2. Move `NukeAV.bundle` into Adobe's shared MediaCore plugins folder:
   ```text
   /Library/Application Support/Adobe/Common/Plug-ins/7.0/MediaCore/
   ```
3. If macOS Gatekeeper warns about an unidentified developer on first launch, remove the quarantine attribute:
   ```bash
   sudo xattr -rd com.apple.quarantine "/Library/Application Support/Adobe/Common/Plug-ins/7.0/MediaCore/NukeAV.bundle"
   ```
4. Restart **Adobe Premiere Pro**.

> [!TIP]
> **Where to find it in Premiere Pro:**
> - **Importing:** Just drag and drop `.mkv`, `.webm`, `.mp4`, or `.mov` files directly into your Project panel.
> - **Exporting:** In the Export / Media Encoder **Format** dropdown, choose **AV1 (Nuke)**, **VP9 (Nuke)**, or **VP8 (Nuke)**.

---

## Supported Formats & Hardware Acceleration 🎯

| Feature | Import (Decode) | Export (Encode) |
| :--- | :--- | :--- |
| **Video Codecs** | **AV1** (`dav1d` / `libaom`), **VP9**, **VP8** (incl. WebM alpha via libvpx), **H.264 / HEVC** (`.mkv`/`.webm`), FFV1, Ut Video, MagicYUV, HuffYUV, ProRes, DNxHD, MPEG-2/4, VC-1/WMV3, Theora, MJPEG | **AV1** (NVENC/AMF/QSV, **SVT-AV1**, libaom), **VP9**, **VP8** |
| **Containers** | `.mkv`, `.mka`, `.webm`, `.ts`, `.m2ts`, `.flv`, `.avi`, `.asf`, `.wmv`, `.ogv`, `.mp4`, `.mov` (AV1/VP9/VP8 only — Adobe's native H.264/HEVC importer is never hijacked) | `.mp4`, `.mkv`, `.webm`, `.3gp` |
| **Audio Codecs** | AAC, Opus, AC3/E-AC3, DTS, TrueHD, MP3/MP2, FLAC, Vorbis, ALAC, WMA, PCM (`swresample`, 5.1/7.1 downmixed to stereo) | **AAC**, **Opus**, **PCM** (`pcm_s16le`), **FLAC** |
| **Audio-Only Files** | `.opus`, `.ogg`/`.oga`, `.flac`, `.ac3`, `.eac3`, `.dts`, `.dtshd`, `.mp3`, `.mka` — multi-track files expose every audio track as its own stream (Premiere Pro / After Effects / Audition) | — |
| **GPU Acceleration** | D3D11VA & CUDA (Windows), VideoToolbox (macOS), software fallback for unsupported profiles (Hi10P, 4:2:2/4:4:4) | **NVENC** (NVIDIA), **AMF** (AMD), **QSV** (Intel) |
| **Color, Alpha & Bit Depth** | 8-bit, 10-bit+, HDR (32-bit float / 16-bit / 8-bit BGRA), straight alpha from WebM VP9/VP8 and lossless YUVA/Gbrp sources | 8-bit 4:2:0, 10-bit 4:2:0 (HDR), RGBA, **alpha channel** for VP9/VP8 WebM |

Supported in Adobe Premiere Pro, After Effects, Media Encoder, and Audition (audio-only files).

---

## Key Features ✨

* **Smooth Timeline Scrubbing & A/V Sync:** Asynchronous video importer with dedicated audio demuxing so video and audio never interfere or drift out of sync when seeking.
* **Smart RAM Frame Cache:** Automatically detects your system's physical RAM (`GlobalMemoryStatusEx` on Windows, `sysctl` on macOS) and scales the frame cache from **4 to 32 frames**.
* **Syncs with Premiere Pro Preferences:**
  * **Audio Cache Bypass:** Reads Premiere's *"Save media cache files next to originals"* setting — skips generating `.cfa`/`.pek` clutter next to your source files when enabled, or uses centralized caching when disabled (can also be overridden in `%APPDATA%\NukeAV\config.txt` / `~/Library/Application Support/NukeAV/config.txt`).
  * **GPU Preference Sync:** Respects Premiere Pro's global GPU acceleration toggle.
  * **Sequence Auto-Fill:** Pre-fills default export width, height, and FPS from your most recent sequence.
* **OBS-Style Exporter Controls:**
  * **Rate Control:** CBR, CQP, VBR, and VBR with Target Quality — UI labels and fields update dynamically.
  * **Tuning & Quality:** Presets (`P1`–`P7`), Tuning (`High Quality`, `Low Latency`, `Ultra Low Latency`), Multipass (Single Pass, 2-Pass Quarter/Full Resolution), Look-Ahead, Adaptive Quantization, B-Frames, Film Grain synthesis, and Custom FFmpeg flags (`key=val`).
  * **Multiplexer Control:** Switch between `MP4`, `3GPP`, or `None` (raw video stream with automatic audio silencing).

---

## Building from Source 🛠️

If you want to compile NukeAV yourself:

### Prerequisites
* **Windows:** Windows 10/11, [Rust](https://rustup.rs/) (Edition 2024), Visual Studio Build Tools (MSVC C++), Git, CMake, and LLVM (`libclang`).
* **macOS:** macOS 11.0+, [Rust](https://rustup.rs/) (Edition 2024), Xcode Command Line Tools, and Homebrew dependencies:
  ```bash
  brew install cmake ninja nasm
  ```

### Adobe Premiere Pro C++ SDK
Because Adobe's SDK headers are proprietary, they are not included in this repository:
1. Download the **Premiere Pro C++ SDK** (**24.0+** recommended for Premiere Pro 2024–2027+ compatibility) from the [Adobe Developer Portal](https://developer.adobe.com/premiere-pro/).
2. Place the `.zip` archive (or extracted SDK folder) into `sdk/`, or point `ADOBE_SDK_DIR` directly to the SDK's `Examples/Headers` directory.

### Compile & Package
```bash
cargo build --release
```
On Windows, you can also build and package `output/NukeAV.prm` in one step:
```bash
cargo run --release --bin package
```

> [!NOTE]
> **First build time:** The first release build automatically clones `vcpkg` and compiles FFmpeg along with `aom`, `dav1d`, and `libvpx` statically (~15–40 minutes depending on your CPU). Subsequent builds take just a few seconds.
>
> **Fast IDE / type-checking (`cargo check`):** Set `SKIP_FFMPEG_BUILD=1` to skip compiling FFmpeg when only checking Rust code or working in an IDE.

<details>
<summary><b>Architecture Overview</b> (for contributors)</summary>

* **`src/lib.rs`** — Main plugin entry points (`xImportEntry` and `xSDKExport`) exported for Premiere Pro.
* **`src/ffi/`** — Raw FFI bindings (`adobe.rs` generated via `bindgen` from `wrapper.hpp`, plus `ffmpeg.rs`).
* **`src/plugin/importer/`** — Importer selectors, format registration, metadata cache, async frame worker, and independent audio/video demuxers.
* **`src/plugin/exporter/`** — Exporter selectors, dynamic parameter UI, summary/query handlers, and FFmpeg encoding pipeline.
* **`src/plugin/shared.rs`** — Pixel format and color space conversion helpers shared between importer and exporter.
* **`src/utils/`** — `UIBuilder`, UTF-16 helpers, RAM detection, and Adobe preference readers.

</details>

---

## Contributors 🤝

* **[@Loony-dev](https://github.com/Loony-dev)** — H.264/HEVC MKV/WebM import, AC3/DTS/FLAC/MP3 audio codec support, multichannel downmixing, and After Effects 2027 timeline/duration fixes.

---

## License 📄

Licensed under the **GNU General Public License v3.0** with the **Adobe SDK Linking Exception** under **AnarchByte**. See [LICENSE](LICENSE) for full details.

FFmpeg and its bundled codecs are subject to their respective LGPL/GPL and third-party licenses.
