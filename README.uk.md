<div align="center">

# NukeAV

### **N**ative **U**niversal **K**ernel **E**ngine for **A**udio & **V**ideo

**Безкоштовний open-source FFmpeg 9.1 плагін імпорту та експорту для Adobe Premiere Pro, After Effects, Media Encoder та Audition (2024–2027+), написаний на Rust.**

[![Latest Release](https://img.shields.io/github/v/release/AnarchByte0/NukeAV?style=for-the-badge&color=blue&cacheSeconds=300)](https://github.com/AnarchByte0/NukeAV/releases/latest)
[![Adobe CC](https://img.shields.io/badge/Adobe%20CC-2024%E2%80%932027%2B-9999FF?style=for-the-badge)](#встановлення)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20macOS-lightgrey?style=for-the-badge)](#встановлення)
[![License: GPLv3](https://img.shields.io/badge/License-GPLv3-green?style=for-the-badge)](#ліцензія)
<br>
[![Ko-Fi](https://img.shields.io/badge/Ko--fi-F16061?style=for-the-badge&logo=ko-fi&logoColor=white)](https://ko-fi.com/anarchbyte)
[![Buy Me A Coffee](https://img.shields.io/badge/Buy%20Me%20A%20Coffee-FFDD00?style=for-the-badge&logo=buy-me-a-coffee&logoColor=black)](https://buymeacoffee.com/anarchbyte)

[English](README.md) • **Українська** • [简体中文](README.zh-CN.md)

[Встановлення](#встановлення) • [Чому NukeAV?](#чому-nukeav) • [Підтримувані формати](#підтримувані-формати-та-апаратне-прискорення) • [Ключові можливості](#ключові-можливості) • [Конфігурація](#конфігурація) • [Збірка з коду](#збірка-з-вихідного-коду) • [Roadmap](ROADMAP.md) • [Контриб'ютори](https://github.com/AnarchByte0/NukeAV/graphs/contributors)

</div>

---

Перетягуйте `.mkv`, `.webm`, `.ts`, `.m2ts`, `.flv`, `.avi`, `.wmv`, `.ogv`, `.bik`, `.vob`, `.rmvb`, `.mp4`, `.mov` та аудіофайли прямо на таймлайн **Premiere Pro**, **After Effects** або **Audition** без перекодування — та експортуйте в **AV1**, **VP9**, **VP8** (включно з **WebM alpha**), **H.264/HEVC** (чесний `CRF`), анімовані **GIF** та **WebP** з апаратним прискоренням (**NVENC**, **AMF**, **QSV**, **VideoToolbox**) або швидким **SVT-AV1**.

---

## Чому NukeAV?

NukeAV — це **безкоштовна open-source** альтернатива платним плагінам FFmpeg для Adobe, таким як **Autokroma Influx** (імпортер) та **AfterCodecs** (експортер), що поєднує **імпорт та експорт** в одному статично злінкованому плагіні на Rust + FFmpeg 9.1.

| Можливість | NukeAV | Платні аналоги (Influx / AfterCodecs) |
| :--- | :--- | :--- |
| **Ціна та ліцензія** | **Безкоштовно & Open-Source** (GPLv3) | Платні (продаються окремо для імпорту й експорту) |
| **Імпорт + Експорт** | **Обидва в одному плагіні** | Окремі плагіни |
| **Рушій** | **Rust + FFmpeg 9.1** (асинхронний декодер + розумний RAM-кеш) | C++ / FFmpeg |
| **Програми Adobe** | Premiere Pro, After Effects, Media Encoder, Audition | Premiere Pro, After Effects, Media Encoder, Audition |
| **GPU-прискорення** | D3D11VA, CUDA, VideoToolbox, NVENC, AMF, QSV | Залежить від кодека та плагіна |
| **Нативний `.mp4`/`.mov` Adobe** | Збережено (за замовчуванням бере лише AV1/VP9/VP8/HAP/HQX/CineForm) | Налаштовується |

---

## Підтримувані формати та апаратне прискорення

| Категорія | Імпорт (Декодування) | Експорт (Кодування) |
| :--- | :--- | :--- |
| **Відеокодеки** | **AV1** (`dav1d` / `libaom`), **VP9**, **VP8** (incl. WebM alpha via `libvpx`), **H.264 / HEVC** (`.mkv`/`.webm`), **HAP / HAP Alpha**, **Canopus HQX**, **CineForm**, **FFV1**, **Ut Video**, **MagicYUV**, **HuffYUV**, **ProRes**, **DNxHD**, **Bink**, **RealVideo**, MPEG-1/2/4, VC-1/WMV3, Theora, MJPEG, анімовані **WebP / APNG** (alpha) | **AV1** (NVENC, AMF, QSV, **SVT-AV1**, `libaom`), **VP9**, **VP8**, **H.264 / HEVC** (NVENC/AMF/QSV/VideoToolbox, `libx264`/`libx264rgb`/`libx265` true CRF), **ProRes** (`prores_ks`, **4444 alpha**), **HAP / HAP Alpha / HAP Q**, анімовані **GIF** & **WebP** |
| **Контейнери** | `.mkv`, `.mka`, `.webm`, `.ts`, `.m2ts`, `.flv`, `.avi`, `.asf`, `.wmv`, `.ogv`, `.bik`, `.vob`, `.rm`/`.rmvb`, `.webp`, `.apng`, `.mp4`, `.mov` *(нативний H.264/HEVC імпортер Adobe не перехоплюється без `override_mp4`/`override_mov`)* | `.mp4` (faststart), `.mov`, `.mkv`, `.webm`, `.3gp`, `.gif`, `.webp`, **audio-only `.flac` / `.opus` / `.ogg`** |
| **Аудіокодеки** | AAC, Opus, AC3 / E-AC3, DTS, TrueHD, MP3 / MP2, FLAC, Vorbis, ALAC, WMA, PCM (`swresample`, 5.1/7.1 downmix у стерео) | **AAC**, **Opus**, **PCM** (`pcm_s16le`), **FLAC** |
| **Тільки аудіо та мультитрек** | `.opus`, `.ogg`/`.oga`, `.flac`, `.ac3`, `.eac3`, `.dts`, `.dtshd`, `.mp3`, `.mka` — багатотрекові файли віддають **кожну аудіодоріжку** окремо | — |
| **GPU-прискорення** | **D3D11VA** & **CUDA** (Windows), **VideoToolbox** (macOS), автоматичний software fallback для Hi10P та 4:2:2/4:4:4 | **NVENC** (NVIDIA), **AMF** (AMD), **QSV** (Intel), **VideoToolbox** (macOS) |
| **Колір, Alpha та бітність** | 8-bit, 10-bit+, HDR (32-bit float / 16-bit / 8-bit BGRA), straight alpha з WebM VP9/VP8 та lossless YUVA/GBRP | 8-bit 4:2:0, 10-bit 4:2:0 (HDR), **4:2:2 / 4:4:4 / x264 RGB та CRF 0 lossless**, odd-resolution guard, RGBA, **ProRes 4444 / HAP / WebM VP9/VP8 alpha**, окремі FLAC-стеми по доріжках |

---

## Встановлення

Компіляція чи окреме встановлення FFmpeg не потрібні — завантажте готовий плагін зі сторінки **[Releases](https://github.com/AnarchByte0/NukeAV/releases/latest)**.

### Windows
1. Завантажте **`NukeAV-*-Windows.prm`** з останнього релізу (за бажанням перейменуйте на `NukeAV.prm` та видаліть старіші `NukeAV-*.prm`, щоб Adobe не завантажував дублікати).
2. Скопіюйте файл у спільну папку плагінів Adobe MediaCore:
   ```text
   C:\Program Files\Adobe\Common\Plug-ins\7.0\MediaCore\
   ```
3. Перезапустіть **Adobe Premiere Pro / After Effects / Media Encoder**.

### macOS
1. Завантажте **`NukeAV-*-macOS.zip`** і розпакуйте **`NukeAV.bundle`** *(універсальний бінарник для Apple Silicon та Intel Mac)*.
2. Перемістіть `NukeAV.bundle` у папку MediaCore:
   ```text
   /Library/Application Support/Adobe/Common/Plug-ins/7.0/MediaCore/
   ```
3. Якщо macOS Gatekeeper попереджає про невідомого розробника, зніміть карантин:
   ```bash
   sudo xattr -rd com.apple.quarantine "/Library/Application Support/Adobe/Common/Plug-ins/7.0/MediaCore/NukeAV.bundle"
   ```
4. Перезапустіть **Adobe Premiere Pro / After Effects / Media Encoder**.

> [!TIP]
> **Linux / Wine (`PremiereNux`):** NukeAV також інтегрований у [PremiereNux](https://github.com/BuggingDev/PremiereNux) для прямого відтворення H.264/Opus MP4 у Adobe Premiere Pro під Linux через Wine (`override_mp4=true`, `enable_audio_cache=false`).

---

## Ключові можливості

* **Асинхронний скрабінг та A/V-синхронізація:** Окремі демюксери для відео й аудіо (`AVDISCARD_ALL` на невикористаних потоках), щоб звук і відео не розсинхронізувалися при перемотуванні.
* **Готовність до After Effects:** Точний раціональний `vidScale`/`vidSampleSize` + `vidDurationInFrames`, `i128` NTSC-округлення, keyframe-seek та 8-кадровий preroll-кеш для Twixtor / Pixel Motion Blur.
* **Розумний RAM-кеш кадрів:** Автоматично визначає обсяг ОЗП і масштабує кеш від **4 до 32 кадрів**.
* **Мультитрекове аудіо та WebM Alpha:** Віддає всі аудіодоріжки з MKV/TS/MOV та підтримує прозорість (alpha) у WebM VP9/VP8 на імпорт і експорт.
* **Синхронізація з налаштуваннями Premiere Pro:** Автоматично читає `Save media cache files next to originals` (щоб не смітити `.cfa`/`.pek`), глобальний перемикач GPU та параметри активної секвенції.
* **OBS-стиль експортера:** Hardware **NVENC / AMF / QSV / VideoToolbox** + **SVT-AV1**, `libx264`/`libx265` (true `CRF`), CBR/CQP/VBR/Target File Size (під Discord/Telegram), анімовані **GIF** і **WebP**, контейнери `MP4` / `MKV` / `WebM` / `3GP`.

---

## Конфігурація

Файл налаштувань створюється автоматично при першому запуску:
- **Windows:** `%APPDATA%\NukeAV\config.txt`
- **macOS:** `~/Library/Application Support/NukeAV/config.txt`

| Опція / Змінна середовища | Опис |
| :--- | :--- |
| `enable_audio_cache=auto \| true \| false` | `auto` слідує налаштуванню Premiere; `false` пропускає `.cfa`/`.pek`; `true` вмикає конформінг аудіо Adobe. |
| `override_mp4=false \| true` | `true` дозволяє NukeAV також відкривати H.264/HEVC у `.mp4` (корисно для нестандартних/битих MP4). |
| `override_mov=false \| true` | `true` дозволяє NukeAV також відкривати H.264/HEVC/ProRes у `.mov`. |
| `disabled_extensions=ext1,ext2` | Список розширень через кому (напр. `avi,wmv`), які NukeAV ігноруватиме. |
| `force_software_decode=false \| true` | Примусове програмне декодування замість GPU. |
| `audio_passthrough=false \| true` | Зберігати 5.1/7.1 канали замість downmix у стерео. |
| `color_range=auto \| limited \| full` | Примусовий діапазон кольорів для імпортованих кліпів. |
| `NUKEAV_DEBUG=1` | Змінна середовища для детального логування (`NukeAV.log` поруч із `config.txt`). |

---

## Часті питання (FAQ)

**Як імпортувати MKV, AV1, VP9 або Opus у Premiere Pro без перекодування?**
Скопіюйте `NukeAV.prm` (Windows) або `NukeAV.bundle` (macOS) у теку `MediaCore` та перезапустіть Premiere Pro. Після цього `.mkv`, `.webm`, `.ts`, `.flv`, `.avi`, `.ogv`, `.wmv`, `.bik`, `.vob`, `.rmvb` та аудіофайли `.opus`/`.flac`/`.ac3`/`.dts` відкриваються прямо на таймлайні.

**Чи це безкоштовна open-source альтернатива Autokroma Influx та AfterCodecs?**
Так. NukeAV поширюється під ліцензією GPLv3 і поєднує імпортер та експортер на базі FFmpeg 9.1 в одному плагіні.

**Чи ламає NukeAV нативний імпортер MP4 / MOV від Adobe?**
Ні. За замовчуванням NukeAV бере лише AV1, VP9, VP8, HAP, Canopus HQX та CineForm. За потреби увімкніть `override_mp4=true` або `override_mov=true` у `config.txt`.

**Чи працює NukeAV на Linux?**
Так, через Wine у проєкті [PremiereNux](https://github.com/BuggingDev/PremiereNux).

---

## Збірка з вихідного коду

Дивіться технічні вимоги та інструкції зі збірки (Rust Edition 2024, `vcpkg`, Adobe Premiere Pro C++ SDK) в основному [README.md](README.md#building-from-source).

---

## Ліцензія

Ліцензовано під **GNU General Public License v3.0** з **Adobe SDK Linking Exception** (**AnarchByte**). Деталі у файлі [LICENSE](LICENSE).

<sub>Adobe Premiere Pro, After Effects, Media Encoder, Audition, Autokroma Influx та AfterCodecs є торговими марками відповідних власників. NukeAV є незалежним open-source проєктом.</sub>
