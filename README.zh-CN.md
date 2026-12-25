<div align="center">

# NukeAV

### **N**ative **U**niversal **K**ernel **E**ngine for **A**udio & **V**ideo

**免费开源的 Adobe Premiere Pro / After Effects / Media Encoder / Audition (2024–2027+) 导入与导出插件 — 基于 Rust 与静态链接 FFmpeg 9.1 构建。**

[![Latest Release](https://img.shields.io/github/v/release/AnarchByte0/NukeAV?style=for-the-badge&color=blue&cacheSeconds=300)](https://github.com/AnarchByte0/NukeAV/releases/latest)
[![Adobe CC](https://img.shields.io/badge/Adobe%20CC-2024%E2%80%932027%2B-9999FF?style=for-the-badge)](#安装方法)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20macOS-lightgrey?style=for-the-badge)](#安装方法)
[![License: GPLv3](https://img.shields.io/badge/License-GPLv3-green?style=for-the-badge)](#开源协议)
<br>
[![Ko-Fi](https://img.shields.io/badge/Ko--fi-F16061?style=for-the-badge&logo=ko-fi&logoColor=white)](https://ko-fi.com/anarchbyte)
[![Buy Me A Coffee](https://img.shields.io/badge/Buy%20Me%20A%20Coffee-FFDD00?style=for-the-badge&logo=buy-me-a-coffee&logoColor=black)](https://buymeacoffee.com/anarchbyte)

[English](README.md) • [Українська](README.uk.md) • **简体中文**

[安装方法](#安装方法) • [为什么选择 NukeAV？](#为什么选择-nukeav) • [支持格式](#支持格式与硬件加速) • [核心特性](#核心特性) • [配置说明](#配置说明) • [从源码构建](#从源码构建) • [Roadmap](ROADMAP.md) • [贡献者](https://github.com/AnarchByte0/NukeAV/graphs/contributors)

</div>

---

无需转码，直接将 `.mkv`、`.webm`、`.ts`、`.m2ts`、`.flv`、`.avi`、`.wmv`、`.ogv`、`.bik`、`.vob`、`.rmvb`、`.mp4`、`.mov` 及纯音频文件拖入 **Premiere Pro**、**After Effects** 或 **Audition** 时间线；同时支持硬件加速（**NVENC**、**AMF**、**QSV**、**VideoToolbox**）或高速 **SVT-AV1** 导出 **AV1**、**VP9**、**VP8**（含 **WebM 透明通道**）、**H.264/HEVC**（真 `CRF`）、动图 **GIF** 与 **WebP**。

---

## 为什么选择 NukeAV？

NukeAV 是付费 Adobe FFmpeg 插件（如 **Autokroma Influx** 导入器与 **AfterCodecs** 导出器）的**免费开源**替代方案，将**导入与导出**集于同一轻量级 Rust + FFmpeg 9.1 插件中。

| 特性 | NukeAV | 付费替代品 (Influx / AfterCodecs) |
| :--- | :--- | :--- |
| **价格与协议** | **免费开源** (GPLv3) | 付费（导入与导出需分别购买） |
| **导入 + 导出** | **单插件二合一** | 独立插件 |
| **核心引擎** | **Rust + FFmpeg 9.1**（异步解码 + 智能内存缓存） | C++ / FFmpeg |
| **支持软件** | Premiere Pro, After Effects, Media Encoder, Audition | Premiere Pro, After Effects, Media Encoder, Audition |
| **GPU 加速** | D3D11VA, CUDA, VideoToolbox, NVENC, AMF, QSV | 视具体编码器/插件而定 |
| **Adobe 原生 `.mp4`/`.mov`** | 保留原生处理（默认仅接管 AV1/VP9/VP8/HAP/HQX/CineForm） | 可配置 |

---

## 支持格式与硬件加速

| 类别 | 导入（解码） | 导出（编码） |
| :--- | :--- | :--- |
| **视频编码** | **AV1** (`dav1d` / `libaom`)、**VP9**、**VP8**（支持 `libvpx` WebM 透明通道）、**H.264 / HEVC** (`.mkv`/`.webm`)、**HAP / HAP Alpha**、**Canopus HQX**、**CineForm**、**FFV1**、**Ut Video**、**MagicYUV**、**HuffYUV**、**ProRes**、**DNxHD**、**Bink**、**RealVideo**、MPEG-1/2/4、VC-1/WMV3、Theora、MJPEG、动态 **WebP / APNG**（透明通道） | **AV1** (NVENC, AMF, QSV, **SVT-AV1**, `libaom`)、**VP9**、**VP8**、**H.264 / HEVC** (NVENC/AMF/QSV/VideoToolbox, `libx264`/`libx264rgb`/`libx265` 真 CRF)、**ProRes** (`prores_ks`, **4444 透明通道**)、**HAP / HAP Alpha / HAP Q**、动态 **GIF** & **WebP** |
| **封装容器** | `.mkv`, `.mka`, `.webm`, `.ts`, `.m2ts`, `.flv`, `.avi`, `.asf`, `.wmv`, `.ogv`, `.bik`, `.vob`, `.rm`/`.rmvb`, `.webp`, `.apng`, `.mp4`, `.mov` *(未开启 `override_mp4`/`override_mov` 时绝不抢占 Adobe 原生 H.264/HEVC)* | `.mp4` (faststart), `.mov`, `.mkv`, `.webm`, `.3gp`, `.gif`, `.webp`、**纯音频 `.flac` / `.opus` / `.ogg`** |
| **音频编码** | AAC, Opus, AC3 / E-AC3, DTS, TrueHD, MP3 / MP2, FLAC, Vorbis, ALAC, WMA, PCM (`swresample`，5.1/7.1 自动混音为立体声) | **AAC**, **Opus**, **PCM** (`pcm_s16le`), **FLAC** |
| **纯音频与多音轨** | `.opus`, `.ogg`/`.oga`, `.flac`, `.ac3`, `.eac3`, `.dts`, `.dtshd`, `.mp3`, `.mka` — 多音轨文件会暴露**所有独立音轨** | — |
| **GPU 加速** | **D3D11VA** & **CUDA** (Windows)、**VideoToolbox** (macOS)，不支持的规格（Hi10P, 4:2:2/4:4:4）自动回退软件解码 | **NVENC** (NVIDIA), **AMF** (AMD), **QSV** (Intel), **VideoToolbox** (macOS) |
| **色彩、透明通道与位深** | 8-bit、10-bit+、HDR (32-bit float / 16-bit / 8-bit BGRA)、WebM VP9/VP8 及无损 YUVA/GBRP 透明通道 | 8-bit 4:2:0、10-bit 4:2:0 (HDR)、**4:2:2 / 4:4:4 / x264 RGB 与 CRF 0 无损**、奇数分辨率校验、RGBA、**ProRes 4444 / HAP / WebM VP9/VP8 透明通道**、多音轨 FLAC 分轨导出 |

---

## 安装方法

无需编译或单独安装 FFmpeg，直接前往 **[Releases 页面](https://github.com/AnarchByte0/NukeAV/releases/latest)** 下载预编译插件。

### Windows
1. 下载最新版本的 **`NukeAV-*-Windows.prm`**（可重命名为 `NukeAV.prm`，并删除旧版 `NukeAV-*.prm` 以避免重复加载）。
2. 复制到 Adobe MediaCore 共享插件目录：
   ```text
   C:\Program Files\Adobe\Common\Plug-ins\7.0\MediaCore\
   ```
3. 重启 **Adobe Premiere Pro / After Effects / Media Encoder**。

### macOS
1. 下载 **`NukeAV-*-macOS.zip`** 并解压得到 **`NukeAV.bundle`** *(Apple Silicon 与 Intel Mac 通用二进制)*。
2. 将 `NukeAV.bundle` 移动到：
   ```text
   /Library/Application Support/Adobe/Common/Plug-ins/7.0/MediaCore/
   ```
3. 若首次启动时 macOS Gatekeeper 提示无法验证开发者，请移除隔离属性：
   ```bash
   sudo xattr -rd com.apple.quarantine "/Library/Application Support/Adobe/Common/Plug-ins/7.0/MediaCore/NukeAV.bundle"
   ```
4. 重启 **Adobe Premiere Pro / After Effects / Media Encoder**。

> [!TIP]
> **Linux / Wine (`PremiereNux`)：** [PremiereNux](https://github.com/BuggingDev/PremiereNux) 也集成了 NukeAV，用于在 Linux Wine 环境下为 Adobe Premiere Pro 提供 H.264/Opus MP4 直读支持（`override_mp4=true`、`enable_audio_cache=false`）。

---

## 核心特性

* **流畅异步预览与音画同步：** 音视频分离解复用（对未使用流启用 `AVDISCARD_ALL`），定位跳转不卡顿、不丢帧、不不同步。
* **After Effects 深度适配：** 精确的 `vidScale`/`vidSampleSize` 与 `vidDurationInFrames`、`i128` NTSC 帧率计算、关键帧对齐定位及 8 帧预读缓存（适配 Twixtor / 补帧插件）。
* **智能内存帧缓存：** 自动检测系统物理内存，动态扩展 **4 至 32 帧**缓存。
* **多音轨与 WebM 透明通道：** 完整识别 OBS/MKV 多音轨，支持 WebM VP9/VP8 透明通道导入与导出。
* **同步 Adobe 首选项：** 自动读取 *"在原始文件旁保存媒体缓存文件"* 设置（跳过 `.cfa`/`.pek` 冗余缓存）、全局 GPU 开关与当前序列参数。
* **OBS 风格导出控制：** 支持 **NVENC / AMF / QSV / VideoToolbox** 硬件编码与 **SVT-AV1**、`libx264`/`libx265`（真 `CRF`）、CBR/CQP/VBR/目标文件大小模式（适配 Discord/Telegram）、动图 **GIF/WebP** 及 `MP4` / `MKV` / `WebM` / `3GP` 封装。

---

## 配置说明

插件首次运行会自动生成配置文件：
- **Windows:** `%APPDATA%\NukeAV\config.txt`
- **macOS:** `~/Library/Application Support/NukeAV/config.txt`

| 配置项 / 环境变量 | 说明 |
| :--- | :--- |
| `enable_audio_cache=auto \| true \| false` | `auto` 跟随 Premiere 首选项；`false` 跳过 `.cfa`/`.pek`；`true` 启用 Adobe 音频缓存。 |
| `override_mp4=false \| true` | 设为 `true` 可让 NukeAV 接管 `.mp4` 中的 H.264/HEVC（适合修复 Adobe 无法打开的异常 MP4）。 |
| `override_mov=false \| true` | 设为 `true` 可让 NukeAV 接管 `.mov` 中的 H.264/HEVC/ProRes。 |
| `disabled_extensions=ext1,ext2` | 逗号分隔的忽略扩展名列表（如 `avi,wmv`）。 |
| `force_software_decode=false \| true` | 默认强制使用软件解码。 |
| `audio_passthrough=false \| true` | 保留 5.1/7.1 多声道而非混音为立体声。 |
| `color_range=auto \| limited \| full` | 覆盖导入素材的色彩范围。 |
| `NUKEAV_DEBUG=1` | 设置环境变量以开启详细调试日志（生成在 `config.txt` 同级 `NukeAV.log`）。 |

---

## 常见问题 (FAQ)

**如何在不转码的情况下将 MKV、AV1、VP9 或 Opus 导入 Premiere Pro？**
将 `NukeAV.prm`（Windows）或 `NukeAV.bundle`（macOS）复制到 Adobe `MediaCore` 插件目录并重启 Premiere Pro，即可直接拖入时间线。

**NukeAV 是 Autokroma Influx 和 AfterCodecs 的免费开源替代品吗？**
是的。NukeAV 基于 GPLv3 开源，在单个插件中同时提供 FFmpeg 9.1 导入与导出功能。

**NukeAV 会影响 Adobe 原生 MP4 / MOV 导入吗？**
不会。默认仅接管 AV1、VP9、VP8、HAP、Canopus HQX 与 CineForm；如需处理异常或含 Opus 的 MP4，可在 `config.txt` 中设置 `override_mp4=true`。

**支持 Linux 吗？**
支持通过 [PremiereNux](https://github.com/BuggingDev/PremiereNux) 在 Wine 下运行。

---

## 从源码构建

完整构建依赖（Rust Edition 2024、`vcpkg`、Adobe Premiere Pro C++ SDK）请参阅主文档 [README.md](README.md#building-from-source)。

---

## 开源协议

基于 **GNU General Public License v3.0** 及 **Adobe SDK Linking Exception** 协议开源（**AnarchByte**）。详情见 [LICENSE](LICENSE)。

<sub>Adobe Premiere Pro、After Effects、Media Encoder、Audition、Autokroma Influx 与 AfterCodecs 均为各自所有者的商标。NukeAV 为独立开源项目。</sub>
