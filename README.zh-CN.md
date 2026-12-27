<div align="center">

# NukeAV

### **N**ative **U**niversal **K**ernel **E**ngine for **A**udio & **V**ideo

**无需转码，直接在 Adobe Premiere Pro、After Effects、Media Encoder 和 Audition (2024–2027+) 中剪辑 `.mkv`、`.webm`、`.ts`、AV1 与多音轨 OBS 录像。**

适用于 Windows 和 macOS 的免费开源导入**与**导出二合一插件。可在 Adobe 内直接导出 AV1、H.264、HEVC、VP9、ProRes、HAP、动态 GIF/WebP 及无损音频。

[![Latest Release](https://img.shields.io/github/v/release/AnarchByte0/NukeAV?style=for-the-badge&color=blue&cacheSeconds=300)](https://github.com/AnarchByte0/NukeAV/releases/latest)
[![Adobe CC](https://img.shields.io/badge/Adobe%20CC-2024%E2%80%932027%2B-9999FF?style=for-the-badge)](#下载与安装)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20macOS-lightgrey?style=for-the-badge)](#下载与安装)
[![License: GPLv3](https://img.shields.io/badge/License-GPLv3-green?style=for-the-badge)](#开源协议)
<br>
[![Ko-Fi](https://img.shields.io/badge/Ko--fi-F16061?style=for-the-badge&logo=ko-fi&logoColor=white)](https://ko-fi.com/anarchbyte)
[![Buy Me A Coffee](https://img.shields.io/badge/Buy%20Me%20A%20Coffee-FFDD00?style=for-the-badge&logo=buy-me-a-coffee&logoColor=black)](https://buymeacoffee.com/anarchbyte)

[下载与安装](#下载与安装) • [使用方法](#使用方法) • [为什么选择 NukeAV](#为什么剪辑师选择-nukeav) • [支持格式](#支持格式) • [设置与排障](#设置与排障) • [FAQ](#常见问题-faq) • [开发者](#开发者) • [Roadmap](ROADMAP.md) • [贡献者](https://github.com/AnarchByte0/NukeAV/graphs/contributors)

[English](README.md) • [Українська](README.uk.md) • **简体中文**

</div>

---

## 下载与安装

无需编译或单独安装 FFmpeg，直接前往 **[Releases 页面](https://github.com/AnarchByte0/NukeAV/releases/latest)** 下载现成插件即可。

### Windows
1. 从最新 Release 下载 **`NukeAV-*-Windows.prm`**。*(提示：可重命名为 `NukeAV.prm`，并删除旧版 `NukeAV-*.prm` 以避免重复加载。)*
2. 将其复制到 Adobe 共享插件目录：
   ```text
   C:\Program Files\Adobe\Common\Plug-ins\7.0\MediaCore\
   ```
3. 重启 **Premiere Pro**、**After Effects**、**Media Encoder** 或 **Audition**。

### macOS
1. 下载 **`NukeAV-*-macOS.zip`** 并解压得到 **`NukeAV.bundle`** *(同时支持 Apple Silicon 与 Intel Mac)*。
2. 将 `NukeAV.bundle` 移动到 Adobe 共享插件目录：
   ```text
   /Library/Application Support/Adobe/Common/Plug-ins/7.0/MediaCore/
   ```
3. 若首次启动时 macOS 提示无法验证开发者，请在终端执行一次：
   ```bash
   sudo xattr -rd com.apple.quarantine "/Library/Application Support/Adobe/Common/Plug-ins/7.0/MediaCore/NukeAV.bundle"
   ```
4. 重启 **Premiere Pro**、**After Effects**、**Media Encoder** 或 **Audition**。

> [!TIP]
> **Linux 用户？** [PremiereNux](https://github.com/BuggingDev/PremiereNux) 会自动安装 NukeAV，让 Premiere Pro 在 Wine 下直接播放 H.264/Opus MP4（`override_mp4=true`、`enable_audio_cache=false`）。

---

## 使用方法

### 导入素材
直接将 `.mkv`、`.webm`、`.ts`、`.m2ts`、`.flv`、`.avi`、`.wmv`、`.ogv`、`.bik`、`.vob`、`.rmvb` 或纯音频文件（`.opus`、`.flac`、`.ogg`、`.ac3`、`.dts` 等）**拖入**项目面板或时间线即可。

默认不会影响 Adobe 原生的 `.mp4`/`.mov`（H.264/HEVC）导入器 — NukeAV 只接管 Adobe 本身不支持的格式（如 AV1、VP9、VP8、HAP、Canopus HQX 与 CineForm）。

### 导出视频 / 音频
打开 **文件 → 导出 → 媒体**（或 **Adobe Media Encoder**），在 **格式** 下拉菜单中选择对应的 NukeAV 格式：

| 格式名称 | 适用场景 |
| :--- | :--- |
| **`AV1 (Nuke)`** | 体积最小的现代视频格式（B站/YouTube/网页/存档） |
| **`H.264 (Nuke)`** | 兼容性最强，支持真 CRF 质量模式 |
| **`HEVC (Nuke)`** | 更小体积保留高画质（4K、HDR） |
| **`VP9 (Nuke)`** | WebM 视频及**透明背景**网页叠加素材 |
| **`VP8 (Nuke)`** | 传统 WebM 视频与透明叠加素材 |
| **`ProRes (Nuke)`** | 剪辑母带，支持 **ProRes 4444 透明通道** |
| **`HAP (Nuke)`** | VJ / Resolume 实时播放（HAP、HAP Alpha、HAP Q） |
| **`GIF (Nuke)`** | 高质量动图 GIF（自定义调色板与抖动算法） |
| **`WebP (Nuke)`** | 清晰流畅的动态 WebP（支持透明通道） |
| **`Audio Only (Nuke)`** | 直接导出无损 **`.flac`**、**`.opus`** 或 **`.ogg`** 音频 |

---

## 为什么剪辑师选择 NukeAV

* **专为 OBS 与多音轨录像打造：** 多音轨 `.mkv`/`.ts` 拖入时间线即可分离显示所有音轨（麦克风、游戏、语音等），无需再提前转封装。
* **拖动流畅 & 适配 After Effects：** 精准定位不音画不同步，根据系统内存自动管理 **4–32 帧**缓存，并适配 **Twixtor**、**Pixel Motion Blur** 等补帧/变速插件。
* **GPU 硬件加速 + 自动回退：** 支持 **NVIDIA (NVENC)**、**AMD (AMF)**、**Intel (QSV / D3D11VA)** 与 **Apple VideoToolbox**；遇到显卡不支持的规格时自动回退 CPU 解码。
* **目标文件大小模式：** 需要控制在 Discord / Telegram 上传限制内？选择 **Target File Size** 并输入 MB 数即可自动计算码率，同时支持 **CBR**、**CQP**、**VBR** 与真 **CRF**（含 **CRF 0 无损**）。
* **透明通道与专业色彩：** 支持导入导出透明通道（**WebM VP9/VP8**、**ProRes 4444**、**HAP Alpha**、动态 **WebP/APNG**）、**10-bit HDR**、**4:2:2 / 4:4:4 / RGB** 以及按音轨拆分导出 **FLAC 分轨文件**。
* **保持素材目录整洁：** 自动跟随 Premiere Pro 的媒体缓存与 GPU 设置，可跳过在原文件旁生成 `.cfa`/`.pek` 缓存文件。

### NukeAV vs. 付费插件

NukeAV 是 **Autokroma Influx**（导入器）与 **AfterCodecs**（导出器）的**免费开源**替代方案，单插件同时包含导入与导出。

| 特性 | NukeAV | 付费替代品 (Influx / AfterCodecs) |
| :--- | :--- | :--- |
| **价格与协议** | **免费开源** (GPLv3) | 付费（导入与导出需分别购买） |
| **导入 + 导出** | **单插件二合一** | 独立插件 |
| **支持软件** | Premiere Pro, After Effects, Media Encoder, Audition | Premiere Pro, After Effects, Media Encoder, Audition |
| **GPU 加速** | D3D11VA, CUDA, VideoToolbox, NVENC, AMF, QSV | 视具体编码器/插件而定 |
| **Adobe 原生 `.mp4`/`.mov`** | 默认保留（可按需开启接管） | 可配置 |

---

## 支持格式

| 类别 | 导入（在 Adobe 中打开） | 导出（从 Adobe 渲染） |
| :--- | :--- | :--- |
| **封装容器** | `.mkv`, `.mka`, `.webm`, `.ts`, `.m2ts`, `.flv`, `.avi`, `.asf`, `.wmv`, `.ogv`, `.bik`, `.vob`, `.rm`/`.rmvb`, `.webp`, `.apng`, `.mp4`, `.mov` | `.mp4` (faststart), `.mov`, `.mkv`, `.webm`, `.3gp`, `.gif`, `.webp`, `.flac`, `.opus`, `.ogg` |
| **常用视频** | AV1, VP9, VP8, H.264, HEVC, ProRes, DNxHD, MJPEG, 动态 WebP 与 APNG | AV1, H.264, HEVC, VP9, VP8, ProRes（含 4444 Alpha）, HAP, 动态 GIF 与 WebP |
| **音频** | AAC, Opus, AC3 / E-AC3, DTS, TrueHD, MP3, MP2, FLAC, Vorbis, ALAC, WMA, PCM *(多音轨；5.1/7.1 默认混音为立体声)* | AAC, Opus, PCM, FLAC *(及 FLAC 分轨导出)* |
| **GPU 加速** | D3D11VA 与 CUDA (Windows)、VideoToolbox (macOS)，不支持时自动回退 CPU | NVENC (NVIDIA), AMF (AMD), QSV (Intel), VideoToolbox (macOS) |
| **色彩与透明** | 8-bit、10-bit+、HDR、WebM 与无损透明通道 | 8-bit 4:2:0、10-bit HDR、4:2:2、4:4:4、RGB、CRF 0 无损、透明通道 (ProRes 4444 / HAP / WebM / WebP) |

<details>
<summary><b>完整编解码器与容器列表</b></summary>

* **视频解码器：** AV1 (`dav1d`, `libaom`)、VP9、VP8（支持 `libvpx` WebM 透明通道）、H.264、HEVC、HAP / HAP Alpha、Canopus HQX、CineForm、FFV1、Ut Video、MagicYUV、HuffYUV、ProRes、DNxHD、Bink、RealVideo、MPEG-1/2/4、VC-1/WMV3、Theora、MJPEG、动态 WebP 与 APNG（透明通道）。
* **视频编码器：** AV1 (NVENC, AMF, QSV, `SVT-AV1`, `libaom`)、VP9、VP8、H.264 与 HEVC (NVENC, AMF, QSV, VideoToolbox, `libx264`, `libx264rgb`, `libx265` 真 CRF)、ProRes (`prores_ks`, 4444 透明通道)、HAP / HAP Alpha / HAP Q、动态 GIF（median-cut 调色板 + Sierra/Floyd/Bayer 抖动）、动态 WebP（有损/无损 + 透明通道）。
* **纯音频导入：** `.opus`, `.ogg`/`.oga`, `.flac`, `.ac3`, `.eac3`, `.dts`, `.dtshd`, `.mp3`, `.mka`。
* **MP4/MOV 默认策略：** `.mp4` 默认仅接管 AV1/VP9/VP8，`.mov` 默认仅接管 AV1/VP9/VP8/HAP/HQX/CineForm。未开启 `override_mp4`/`override_mov` 时绝不抢占 Adobe 原生 H.264/HEVC。

</details>

---

## 设置与排障

安装后即开即用，无需修改任何配置。如需微调行为，可编辑首次运行自动生成的文件：

- **Windows:** `%APPDATA%\NukeAV\config.txt`
- **macOS:** `~/Library/Application Support/NukeAV/config.txt`

| 设置项 | 说明 |
| :--- | :--- |
| `enable_audio_cache=auto \| true \| false` | `auto` 跟随 Premiere 设置；`false` 跳过生成 `.cfa`/`.pek`；`true` 启用 Adobe 音频缓存。 |
| `override_mp4=false \| true` | 设为 `true` 可让 NukeAV 接管 Adobe 无法打开的异常 H.264/HEVC 或含 Opus 的 `.mp4`。 |
| `override_mov=false \| true` | 设为 `true` 可让 NukeAV 同时接管 `.mov` 中的 H.264/HEVC/ProRes。 |
| `disabled_extensions=ext1,ext2` | 逗号分隔的忽略扩展名列表（如 `avi,wmv`）。 |
| `force_software_decode=false \| true` | 强制使用 CPU 解码（显卡驱动出现异常时使用）。 |
| `audio_passthrough=false \| true` | 保留 5.1/7.1 多声道而非混音为立体声。 |
| `color_range=auto \| limited \| full` | 覆盖导入素材的色彩范围。 |
| `NUKEAV_DEBUG=1` | 环境变量：开启调试日志，输出到 `config.txt` 同级的 `NukeAV.log`（超过 10 MB 自动截断）。 |

---

## 常见问题 (FAQ)

**如何在不转码的情况下将 MKV、AV1、VP9 或 Opus 导入 Premiere Pro？**
将 `NukeAV.prm`（Windows）或 `NukeAV.bundle`（macOS）复制到 Adobe `MediaCore` 目录并重启 Premiere Pro，即可直接拖入时间线。

**NukeAV 真的完全免费吗？**
是的。NukeAV 基于 GPLv3（含 Adobe SDK Linking Exception）开源，在一个插件中同时替代付费的 Autokroma Influx 与 AfterCodecs。

**会影响 Adobe 原生 MP4 / MOV 导入吗？**
不会。默认完全保留 Adobe 原生 H.264/HEVC 导入器；仅在需要处理异常或含 Opus 的 MP4/MOV 时，再于 `config.txt` 开启 `override_mp4=true` 或 `override_mov=true`。

**支持 OBS 多音轨录像吗？**
支持。MKV、TS 或 MOV 中的每条音轨都会在 Premiere Pro 与 After Effects 中独立显示。

**支持 Linux 吗？**
支持通过 [PremiereNux](https://github.com/BuggingDev/PremiereNux) 在 Wine 下运行。

**遇到导入或导出问题怎么反馈？**
设置 `NUKEAV_DEBUG=1` 复现问题，然后前往 [Issues 页面](https://github.com/AnarchByte0/NukeAV/issues/new/choose) 提交反馈并附上 `NukeAV.log`。

---

## 开发者

源码构建说明、解码基准测试与架构概览请参阅英文文档 [README.md](README.md#for-developers)。

---

## 开源协议

基于 **GNU General Public License v3.0** 及 **Adobe SDK Linking Exception** 协议开源（**AnarchByte**）。详情见 [LICENSE](LICENSE)。

<sub>Adobe Premiere Pro、After Effects、Media Encoder、Audition、Autokroma Influx 与 AfterCodecs 均为各自所有者的商标。NukeAV 为独立开源项目。</sub>
