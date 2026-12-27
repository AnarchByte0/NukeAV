<div align="center">

# NukeAV

### **N**ative **U**niversal **K**ernel **E**ngine for **A**udio & **V**ideo

**Редагуйте `.mkv`, `.webm`, `.ts`, AV1 та багатотрекові записи OBS прямо в Adobe Premiere Pro, After Effects, Media Encoder та Audition (2024–2027+) — без перекодування.**

Безкоштовний open-source плагін імпорту **та** експорту для Windows і macOS. Експортуйте AV1, H.264, HEVC, VP9, ProRes, HAP, анімовані GIF/WebP та lossless-аудіо напряму з Adobe.

[![Latest Release](https://img.shields.io/github/v/release/AnarchByte0/NukeAV?style=for-the-badge&color=blue&cacheSeconds=300)](https://github.com/AnarchByte0/NukeAV/releases/latest)
[![Adobe CC](https://img.shields.io/badge/Adobe%20CC-2024%E2%80%932027%2B-9999FF?style=for-the-badge)](#завантаження-та-встановлення)
[![Platform](https://img.shields.io/badge/Platform-Windows%20%7C%20macOS-lightgrey?style=for-the-badge)](#завантаження-та-встановлення)
[![License: GPLv3](https://img.shields.io/badge/License-GPLv3-green?style=for-the-badge)](#ліцензія)
<br>
[![Ko-Fi](https://img.shields.io/badge/Ko--fi-F16061?style=for-the-badge&logo=ko-fi&logoColor=white)](https://ko-fi.com/anarchbyte)
[![Buy Me A Coffee](https://img.shields.io/badge/Buy%20Me%20A%20Coffee-FFDD00?style=for-the-badge&logo=buy-me-a-coffee&logoColor=black)](https://buymeacoffee.com/anarchbyte)

[Встановлення](#завантаження-та-встановлення) • [Як користуватися](#як-користуватися) • [Чому NukeAV](#чому-монтери-обирають-nukeav) • [Формати](#підтримувані-формати) • [Налаштування](#налаштування-та-діагностика) • [FAQ](#часті-питання-faq) • [Для розробників](#для-розробників) • [Roadmap](ROADMAP.md) • [Контриб'ютори](https://github.com/AnarchByte0/NukeAV/graphs/contributors)

[English](README.md) • **Українська** • [简体中文](README.zh-CN.md)

</div>

---

## Завантаження та встановлення

Не потрібна ані компіляція, ані окреме встановлення FFmpeg. Завантажте готовий плагін зі сторінки **[Releases](https://github.com/AnarchByte0/NukeAV/releases/latest)**.

### Windows
1. Завантажте **`NukeAV-*-Windows.prm`** з останнього релізу. *(Порада: перейменуйте файл на `NukeAV.prm` і видаліть старі `NukeAV-*.prm`, щоб Adobe не завантажував дублікати.)*
2. Скопіюйте його у спільну папку плагінів Adobe:
   ```text
   C:\Program Files\Adobe\Common\Plug-ins\7.0\MediaCore\
   ```
3. Перезапустіть **Premiere Pro**, **After Effects**, **Media Encoder** або **Audition**.

### macOS
1. Завантажте **`NukeAV-*-macOS.zip`** і розпакуйте **`NukeAV.bundle`** *(працює і на Apple Silicon, і на Intel Mac)*.
2. Перемістіть `NukeAV.bundle` у спільну папку плагінів Adobe:
   ```text
   /Library/Application Support/Adobe/Common/Plug-ins/7.0/MediaCore/
   ```
3. Якщо при першому запуску macOS попереджає про невідомого розробника, виконайте один раз у Терміналі:
   ```bash
   sudo xattr -rd com.apple.quarantine "/Library/Application Support/Adobe/Common/Plug-ins/7.0/MediaCore/NukeAV.bundle"
   ```
4. Перезапустіть **Premiere Pro**, **After Effects**, **Media Encoder** або **Audition**.

> [!TIP]
> **Працюєте на Linux?** Проєкт [PremiereNux](https://github.com/BuggingDev/PremiereNux) автоматично встановлює NukeAV, щоб Premiere Pro міг відкривати H.264/Opus MP4 через Wine (`override_mp4=true`, `enable_audio_cache=false`).

---

## Як користуватися

### Імпорт
Просто **перетягніть** `.mkv`, `.webm`, `.ts`, `.m2ts`, `.flv`, `.avi`, `.wmv`, `.ogv`, `.bik`, `.vob`, `.rmvb` або аудіофайли (`.opus`, `.flac`, `.ogg`, `.ac3`, `.dts` тощо) прямо в панель проєкту чи на таймлайн.

Вбудований імпортер Adobe для `.mp4` і `.mov` (H.264/HEVC) за замовчуванням не чіпається — NukeAV бере лише ті формати, які Adobe не підтримує сам (наприклад, AV1, VP9, VP8, HAP, Canopus HQX та CineForm).

### Експорт
Відкрийте **File → Export → Media** (або **Adobe Media Encoder**), у списку **Format** оберіть потрібний формат NukeAV:

| Назва формату | Для чого найкраще підходить |
| :--- | :--- |
| **`AV1 (Nuke)`** | Мінімальний розмір сучасного відео (YouTube, веб, архів) |
| **`H.264 (Nuke)`** | Максимальна сумісність скрізь, із чесним режимом якості CRF |
| **`HEVC (Nuke)`** | Висока якість у меншому файлі (4K, HDR) |
| **`VP9 (Nuke)`** | Відео WebM та оверлеї з **прозорим фоном** |
| **`VP8 (Nuke)`** | Старий WebM та прозорі оверлеї |
| **`ProRes (Nuke)`** | Монтажні майстри, включно з **ProRes 4444 (alpha)** |
| **`HAP (Nuke)`** | Плавне відтворення у VJ / Resolume (HAP, HAP Alpha, HAP Q) |
| **`GIF (Nuke)`** | Якісні анімовані GIF із палітрою та дітерингом |
| **`WebP (Nuke)`** | Чіткі анімовані WebP для вебу та стікерів (з alpha) |
| **`Audio Only (Nuke)`** | Прямий експорт у lossless **`.flac`**, **`.opus`** або **`.ogg`** |

---

## Чому монтери обирають NukeAV

* **Створено для OBS і багатотрекових записів:** Кидайте `.mkv` чи `.ts` із кількома доріжками на таймлайн — кожна аудіодоріжка (мікрофон, гра, Discord) з'являється окремо, без ремуксингу.
* **Плавний скрабінг і готовність до After Effects:** Точне перемотування без розсинхронізації звуку, автоматичний RAM-кеш (4–32 кадри залежно від обсягу ОЗП) і підтримка плагінів сповільнення на кшталт **Twixtor** та **Pixel Motion Blur**.
* **GPU-прискорення з безпечним fallback:** Використовує **NVIDIA (NVENC)**, **AMD (AMF)**, **Intel (QSV / D3D11VA)** та **Apple VideoToolbox**, а якщо відеокарта не підтримує певний профіль — автоматично перемикається на CPU.
* **Режим Target File Size:** Потрібно вкласти відео в ліміт Discord або Telegram? Оберіть **Target File Size**, задайте розмір у мегабайтах — NukeAV сам порахує бітрейт. Також є **CBR**, **CQP**, **VBR** та чесний **CRF** (аж до **CRF 0 lossless**).
* **Прозорість (Alpha) і профі-колір:** Імпорт та експорт прозорості (**WebM VP9/VP8**, **ProRes 4444**, **HAP Alpha**, анімовані **WebP/APNG**), **10-bit HDR**, **4:2:2 / 4:4:4 / RGB** і окремі **FLAC-стеми по кожній аудіодоріжці**.
* **Чисті папки з матеріалами:** Враховує налаштування кешу й GPU Premiere Pro та може пропускати створення `.cfa`/`.pek` поруч із вихідними файлами.

### NukeAV vs. платні аналоги

NukeAV — це **безкоштовна open-source** альтернатива платним плагінам **Autokroma Influx** (імпортер) і **AfterCodecs** (експортер), що поєднує обидві функції в одному плагіні.

| Можливість | NukeAV | Платні аналоги (Influx / AfterCodecs) |
| :--- | :--- | :--- |
| **Ціна та ліцензія** | **Безкоштовно & Open-Source** (GPLv3) | Платні (продаються окремо для імпорту й експорту) |
| **Імпорт + Експорт** | **Обидва в одному плагіні** | Окремі плагіни |
| **Програми Adobe** | Premiere Pro, After Effects, Media Encoder, Audition | Premiere Pro, After Effects, Media Encoder, Audition |
| **GPU-прискорення** | D3D11VA, CUDA, VideoToolbox, NVENC, AMF, QSV | Залежить від кодека та плагіна |
| **Нативний `.mp4`/`.mov` Adobe** | Збережено за замовчуванням (можна увімкнути override) | Налаштовується |

---

## Підтримувані формати

| Категорія | Імпорт (відкриття в Adobe) | Експорт (рендер з Adobe) |
| :--- | :--- | :--- |
| **Контейнери** | `.mkv`, `.mka`, `.webm`, `.ts`, `.m2ts`, `.flv`, `.avi`, `.asf`, `.wmv`, `.ogv`, `.bik`, `.vob`, `.rm`/`.rmvb`, `.webp`, `.apng`, `.mp4`, `.mov` | `.mp4` (faststart), `.mov`, `.mkv`, `.webm`, `.3gp`, `.gif`, `.webp`, `.flac`, `.opus`, `.ogg` |
| **Популярне відео** | AV1, VP9, VP8, H.264, HEVC, ProRes, DNxHD, MJPEG, анімовані WebP та APNG | AV1, H.264, HEVC, VP9, VP8, ProRes (вкл. 4444 Alpha), HAP, анімовані GIF та WebP |
| **Аудіо** | AAC, Opus, AC3 / E-AC3, DTS, TrueHD, MP3, MP2, FLAC, Vorbis, ALAC, WMA, PCM *(мультитрек; 5.1/7.1 за замовчуванням у стерео)* | AAC, Opus, PCM, FLAC *(та окремі FLAC-стеми)* |
| **GPU** | D3D11VA та CUDA (Windows), VideoToolbox (macOS), автоматичний CPU fallback | NVENC (NVIDIA), AMF (AMD), QSV (Intel), VideoToolbox (macOS) |
| **Колір і Alpha** | 8-bit, 10-bit+, HDR, WebM та lossless alpha | 8-bit 4:2:0, 10-bit HDR, 4:2:2, 4:4:4, RGB, CRF 0 lossless, alpha (ProRes 4444 / HAP / WebM / WebP) |

<details>
<summary><b>Повний список кодеків і контейнерів</b></summary>

* **Відеодекодери:** AV1 (`dav1d`, `libaom`), VP9, VP8 (включно з WebM alpha через `libvpx`), H.264, HEVC, HAP / HAP Alpha, Canopus HQX, CineForm, FFV1, Ut Video, MagicYUV, HuffYUV, ProRes, DNxHD, Bink, RealVideo, MPEG-1/2/4, VC-1/WMV3, Theora, MJPEG, анімовані WebP та APNG (alpha).
* **Відеоенкодери:** AV1 (NVENC, AMF, QSV, `SVT-AV1`, `libaom`), VP9, VP8, H.264 та HEVC (NVENC, AMF, QSV, VideoToolbox, `libx264`, `libx264rgb`, `libx265` із чесним CRF), ProRes (`prores_ks`, 4444 alpha), HAP / HAP Alpha / HAP Q, анімовані GIF (палітра median-cut + дітеринг Sierra/Floyd/Bayer), анімовані WebP (lossy/lossless + alpha).
* **Тільки аудіо (імпорт):** `.opus`, `.ogg`/`.oga`, `.flac`, `.ac3`, `.eac3`, `.dts`, `.dtshd`, `.mp3`, `.mka`.
* **Поведінка для MP4/MOV:** за замовчуванням у `.mp4` обробляються лише AV1/VP9/VP8, а в `.mov` — AV1/VP9/VP8/HAP/HQX/CineForm. Нативний H.264/HEVC імпортер Adobe не перехоплюється без `override_mp4=true` або `override_mov=true`.

</details>

---

## Налаштування та діагностика

Усе працює «з коробки» — нічого редагувати не потрібно. За бажанням параметри можна змінити у файлі, який створюється після першого запуску:

- **Windows:** `%APPDATA%\NukeAV\config.txt`
- **macOS:** `~/Library/Application Support/NukeAV/config.txt`

| Параметр | Що робить |
| :--- | :--- |
| `enable_audio_cache=auto \| true \| false` | `auto` слідує налаштуванню Premiere; `false` пропускає створення `.cfa`/`.pek`; `true` вмикає конформінг аудіо Adobe. |
| `override_mp4=false \| true` | `true` дозволяє відкривати через NukeAV проблемні H.264/HEVC або Opus у `.mp4`. |
| `override_mov=false \| true` | `true` дозволяє NukeAV також обробляти H.264/HEVC/ProRes у `.mov`. |
| `disabled_extensions=ext1,ext2` | Список розширень через кому (напр. `avi,wmv`), які NukeAV ігноруватиме. |
| `force_software_decode=false \| true` | Завжди декодувати на CPU замість GPU (якщо драйвер дає артефакти). |
| `audio_passthrough=false \| true` | Зберігати 5.1/7.1 канали замість downmix у стерео. |
| `color_range=auto \| limited \| full` | Примусово задати діапазон кольорів для імпортованих кліпів. |
| `NUKEAV_DEBUG=1` | Змінна середовища для запису логу `NukeAV.log` поруч із `config.txt` (автоматично обрізається понад 10 МБ). |

---

## Часті питання (FAQ)

**Як імпортувати MKV, AV1, VP9 або Opus у Premiere Pro без перекодування?**
Скопіюйте `NukeAV.prm` (Windows) або `NukeAV.bundle` (macOS) у папку `MediaCore` та перезапустіть Premiere Pro. Після цього файли `.mkv`, `.webm`, `.ts`, `.flv`, `.avi`, `.ogv`, `.wmv`, `.bik`, `.vob`, `.rmvb` та аудіофайли відкриваються прямо на таймлайні.

**NukeAV справді безкоштовний?**
Так. NukeAV поширюється під ліцензією GPLv3 (з Adobe SDK Linking Exception) — це безкоштовна альтернатива платним Autokroma Influx та AfterCodecs в одному плагіні.

**Чи ламає NukeAV нативний імпорт MP4 / MOV в Adobe?**
Ні. За замовчуванням він не чіпає стандартний H.264/HEVC імпортер Adobe. Вмикайте `override_mp4=true` або `override_mov=true` у `config.txt`, лише якщо це потрібно.

**Чи підтримується багатотрекове аудіо (як в OBS)?**
Так. Кожна аудіодоріжка в MKV, TS чи MOV з'являється як окремий аудіопотік у Premiere Pro та After Effects.

**Чи працює NukeAV на Linux?**
Так, через Wine у проєкті [PremiereNux](https://github.com/BuggingDev/PremiereNux).

**Що робити, якщо файл не імпортується або погано експортується?**
Увімкніть `NUKEAV_DEBUG=1`, відтворіть проблему та [створіть баг-репорт](https://github.com/AnarchByte0/NukeAV/issues/new/choose), прикріпивши `NukeAV.log`.

---

## Для розробників

Інструкції зі збірки з вихідного коду, бенчмарк та огляд архітектури дивіться в англійському [README.md](README.md#for-developers).

---

## Ліцензія

Ліцензовано під **GNU General Public License v3.0** з **Adobe SDK Linking Exception** (**AnarchByte**). Деталі у файлі [LICENSE](LICENSE).

<sub>Adobe Premiere Pro, After Effects, Media Encoder, Audition, Autokroma Influx та AfterCodecs є торговими марками відповідних власників. NukeAV є незалежним open-source проєктом.</sub>
