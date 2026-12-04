# NukeAV Code Analysis Report

**Project:** NukeAV - Adobe Premiere Pro AV1/VP9/VP8 Importer/Exporter Plugin  
**Date:** 2026-12-04  
**Analyzed Files:** All Rust source files in `src/`, `build.rs`, `Cargo.toml`

---

## Executive Summary

The codebase is a well-structured Premiere Pro plugin for AV1/VP9/VP8 import/export with hardware acceleration support. However, there are **critical platform-specific bugs**, **memory safety issues**, and **optimization opportunities** that need addressing for production readiness on both Windows and macOS.

---

## 🔴 CRITICAL Issues (Must Fix)

### 1. Hardcoded Windows Paths in `build.rs` — **BREAKS macOS BUILD**

**Location:** `build.rs` lines 147-155, 63-72, 207-210, 222-226

```rust
// Lines 147-155: Hardcoded MSYS2 paths - ONLY exist on Windows
for sys_inc in &[
    r"C:\msys64\ucrt64\include",
    r"C:\msys64\mingw64\include",
] { ... }

// Lines 63-72: Auto-detect LLVM - Windows paths only
for candidate in &[
    r"C:\Program Files\LLVM\bin",
    r"C:\Program Files (x86)\LLVM\bin",
    r"C:\msys64\clang64\bin",
    r"C:\msys64\mingw64\bin",
] { ... }

// Lines 207-210, 222-226: Bootstrap commands assume cmd/sh
let bootstrap_status = if target_os == "windows" {
    Command::new("cmd").args(["/C", "bootstrap-vcpkg.bat"])
} else {
    Command::new("sh").arg("bootstrap-vcpkg.sh")  // ❌ Wrong! macOS uses bash/sh but vcpkg bootstrap differs
};
```

**Impact:** Build **completely fails on macOS** — cannot find libclang, cannot bootstrap vcpkg, hardcoded include paths don't exist.

**Fix:** Use platform-appropriate paths, detect Xcode Command Line Tools on macOS, use `vcpkg` macOS bootstrap correctly.

---

### 2. macOS Triplet Wrong in `build.rs` — **WRONG ARCHITECTURE**

**Location:** `build.rs` lines 177-187

```rust
let triplet = if target_os == "windows" {
    "x64-windows-static"
} else if target_os == "macos" {
    if target_arch == "aarch64" {
        "arm64-osx"  // ✅ Correct for Apple Silicon
    } else {
        "x64-osx"    // ❌ WRONG: Should be `x64-osx` for Intel, but vcpkg uses `x64-osx` NOT `x64-osx`
    }
} else {
    "x64-osx"        // ❌ Fallback assumes macOS for Linux too!
};
```

**Impact:** Linux builds get macOS triplet. Intel Macs may work but triplet naming should be verified against vcpkg.

**Fix:** Add proper Linux triplet (`x64-linux`), verify vcpkg triplet names.

---

### 3. FFmpeg Features Missing macOS Hardware Acceleration — **NO HW ACCEL ON MAC**

**Location:** `build.rs` lines 189-193

```rust
let ffmpeg_features = if target_os == "windows" {
    "ffmpeg[core,avcodec,avformat,swscale,swresample,vpx,dav1d,aom,nvcodec,amf,qsv]"
} else {
    "ffmpeg[core,avcodec,avformat,swscale,swresample,vpx,dav1d,aom]"  // ❌ Missing videotoolbox!
};
```

**Impact:** No VideoToolbox hardware decoding/encoding on macOS — performance severely degraded.

**Fix:** Add `videotoolbox` feature for macOS.

---

### 4. `prRect` Definition Wrong on macOS — **WRONG COORDINATES**

**Location:** `async_importer.rs` lines 291-304, 550-563, `export.rs` similar patterns

```rust
#[cfg(target_os = "windows")]
let bounds = prRect {
    top:    0,
    left:   0,
    bottom: height,
    right:  width,
};
#[cfg(not(target_os = "windows"))]  // ❌ This catches macOS AND Linux!
let bounds = prRect {
    top:    0,
    left:   0,
    bottom: height as i16,   // ❌ Truncates to i16!
    right:  width as i16,    // ❌ Truncates to i16!
};
```

**Impact:** On 4K+ footage (width > 32767), coordinates overflow `i16`. Also assumes all non-Windows use same struct — Adobe SDK may differ.

**Fix:** Use proper `cfg(target_os = "macos")` and check Adobe SDK headers for actual `prRect` definition per platform.

---

### 5. Memory Leaks in Async Importer — **LEAKS `AsyncImporterData`**

**Location:** `async_importer.rs` lines 80-85, 149-160

```rust
// Line 81: Created with Box::into_raw — ownership transferred to Premiere
let async_data_raw = Box::into_raw(async_data);

// Lines 87-88: Stored in TWO places!
(*creation_rec).outAsyncEntry = Some(async_importer_entry);
(*creation_rec).outAsyncPrivateData = async_data_raw as *mut c_void;

// Line 85: ALSO stored in ImporterData!
(&mut *(file_ref as *mut ImporterData)).async_data_ptr = async_data_raw as *mut c_void;

// Lines 149-160: aiClose only frees ONE copy!
let async_data_ptr = param as *mut AsyncImporterData;
if !async_data_ptr.is_null() {
    let ad = &*async_data_ptr;
    if ad.importer_data_ptr != 0 {
        let imp = &mut *(ad.importer_data_ptr as *mut ImporterData);
        imp.async_data_ptr = ptr::null_mut();  // Only nulls pointer, doesn't drop!
    }
    drop(Box::from_raw(async_data_ptr));  // Only drops if aiClose called with correct pointer
}
```

**Impact:** Double-store creates ambiguity about ownership. If Premiere calls `aiClose` with `outAsyncPrivateData` but `ImporterData.async_data_ptr` still points to it, or vice versa, **leak or double-free**.

**Fix:** Single ownership. Store only in `outAsyncPrivateData`. In `ImporterData`, store `Option<NonNull<AsyncImporterData>>` and clear on close.

---

### 6. Worker Thread Never Joined — **THREAD LEAK ON CLOSE**

**Location:** `file.rs` lines 285-287, 319-324

```rust
// Spawned but handle stored in Option
let worker_thread = std::thread::spawn(move || { ... });
// ...
worker_thread: Some(worker_thread),

// In handle_close_file:
pub unsafe fn handle_close_file(param1: *mut c_void) -> prMALError {
    let file_ref = param1;
    if !file_ref.is_null() {
        let _ = Box::from_raw(file_ref as *mut ImporterData);  // ❌ Drops ImporterData but worker_thread still running!
    }
    malNoError as prMALError
}
```

**Impact:** Background thread continues running after plugin unload — **crash on access to freed memory**, resource leak.

**Fix:** Send `WorkerCommand::Terminate` and `join()` in `Drop` impl for `ImporterData`.

---

### 7. `av_buffer_unref` on Uninitialized `hw_device_ctx` — **USE-AFTER-FREE / NULL DEREF**

**Location:** `file.rs` lines 122, 154-157, 162-164

```rust
let mut hw_device_ctx: *mut AVBufferRef = ptr::null_mut();  // Starts NULL

// ... potentially set later ...

if !hw_device_ctx.is_null() {
    (*codec_ctx).hw_device_ctx = av_buffer_ref(hw_device_ctx);  // Increments refcount
    (*codec_ctx).get_format = Some(get_format);
}

// On error path:
if avcodec_open2(codec_ctx, codec, ptr::null_mut()) < 0 {
    if !hw_device_ctx.is_null() {        // ❌ Checks original, not the ref in codec_ctx!
        av_buffer_unref(&mut hw_device_ctx);  // Decrements refcount
    }
    avcodec_free_context(&mut codec_ctx);     // ❌ This ALSO frees codec_ctx.hw_device_ctx!
}
```

**Impact:** Double-free of `AVBufferRef` if `hw_device_ctx` was set, or use-after-free in `get_format` callback.

**Fix:** Track ownership properly. Only `av_buffer_unref` the one in `codec_ctx` on error, or set `codec_ctx.hw_device_ctx = null` before freeing.

---

### 8. `libc::EAGAIN` Hardcoded + Magic Number — **NON-PORTABLE**

**Location:** `image.rs` line 171

```rust
} else if receive_res == -libc::EAGAIN || receive_res == -541478725 {  // ❌ Magic number!
```

**Impact:** `EAGAIN` value differs by platform (Linux=11, macOS=35, Windows=11 via libc). The magic number `-541478725` appears to be `AVERROR(EAGAIN)` from older FFmpeg — **breaks on macOS** where `EAGAIN=35`.

**Fix:** Use `av_err2str` or check `receive_res < 0` and compare with `AVERROR(EAGAIN)` from FFmpeg constants.

---

## 🟠 HIGH Issues (Should Fix)

### 9. No macOS Framework Linking for FFmpeg Dependencies

**Location:** `build.rs` lines 295-305

```rust
} else if target_os == "macos" {
    println!("cargo:rustc-link-lib=framework=CoreFoundation");
    // ... other frameworks ...
    println!("cargo:rustc-link-lib=iconv");
    println!("cargo:rustc-link-lib=bz2");
    println!("cargo:rustc-link-lib=z");
}
```

**Missing:** `lzma`, `zstd`, `xml2`, `fontconfig`, `freetype`, `moltenvk` (for Vulkan), `videotoolbox` framework. Also missing `Security` framework for TLS.

**Impact:** Linker errors on macOS when FFmpeg was built with these dependencies.

---

### 10. Audio Resampler Created Per-Frame in Exporter — **PERFORMANCE KILLER**

**Location:** `ffmpeg.rs` lines 560-580 — but this is in constructor, actually OK. However:

**Location:** `export.rs` lines 520-530 — audio resampling happens per-frame in render loop

```rust
// This is in the render loop, but resampler is created once in FFmpegEncoder::new ✅
```

Actually the resampler is created once. But audio buffer handling has issues:

```rust
// Line 520: Creates new Vec every frame!
let mut channel_buffers = vec![vec![0.0f32; samples_to_request as usize]; channels as usize];
```

**Impact:** Allocation per frame — GC pressure, cache misses.

**Fix:** Reuse pre-allocated buffers in `FFmpegEncoder`.

---

### 11. `sws_getContext` with `SWS_FAST_BILINEAR` — **LOW QUALITY**

**Location:** `image.rs` line 303, `ffmpeg.rs` line 670

```rust
// Importer (image.rs):
sws_getContext(..., SWS_FAST_BILINEAR as i32, ...)

// Exporter (ffmpeg.rs):
sws_getContext(..., SWS_BILINEAR as i32, ...)
```

**Impact:** `FAST_BILINEAR` is lowest quality. For HDR content (colorspace 1/2), should use `SWS_LANCZOS` or `SWS_BICUBIC`.

**Fix:** Use quality-appropriate scaler based on content type.

---

### 12. Cache Eviction Uses `Vec::remove(0)` — **O(n) PERFORMANCE**

**Location:** `image.rs` lines 119-121, 146-148

```rust
if cache_guard.frame_cache.len() >= limit {
    let mut oldest = cache_guard.frame_cache.remove(0);  // ❌ O(n) shift!
    av_frame_free(&mut oldest.frame);
}
```

**Impact:** With 32-frame cache, every eviction shifts 31 elements. Under heavy scrubbing, measurable overhead.

**Fix:** Use `VecDeque` or ring buffer for O(1) pop_front.

---

### 13. Hardcoded `AV_NOPTS_VALUE = i64::MIN` — **CONFLICTS WITH FFmpeg**

**Location:** `image.rs` line 8

```rust
pub const AV_NOPTS_VALUE: i64 = i64::MIN;
```

**Impact:** FFmpeg defines `AV_NOPTS_VALUE` as `INT64_MIN` (which is `i64::MIN`) — OK, but should use FFmpeg's constant via bindings to stay in sync.

**Fix:** Use `crate::ffmpeg_ffi::AV_NOPTS_VALUE` if exposed, or bindgen it.

---

### 14. No Error Handling for `av_frame_clone` Failure

**Location:** `image.rs` lines 115, 142, 155, 243, 260

```rust
let cloned = av_frame_clone(target_frame);
if !cloned.is_null() { ... }  // Silent failure!
```

**Impact:** OOM during clone → frame dropped silently → glitches.

**Fix:** Return error, log, implement fallback (re-decode).

---

### 15. `sws_scale` with Unverified `dst_fmt` Support

**Location:** `image.rs` line 326, `ffmpeg.rs` line 667-671

```rust
// Importer forces BGRA64LE or BGRA
let dst_fmt = AV_PIX_FMT_BGRA64LE;  // or AV_PIX_FMT_BGRA

// Exporter picks from encoder-supported formats
```

**Impact:** If `sws_getContext` returns NULL (unsupported conversion), `sws_scale` crashes.

**Fix:** Check `sws_ctx` non-null before use.

---

## 🟡 MEDIUM Issues (Optimization & Correctness)

### 16. `log_debug` Macro Opens/Closes File Every Call — **SLOW**

**Location:** `lib.rs` lines 13-25, `export.rs` lines 6-23 (duplicate!)

```rust
macro_rules! log_debug {
    ($($arg:tt)*) => {
        if let Ok(mut file) = std::fs::OpenOptions::new()  // ❌ Opens file EVERY log!
            .create(true)
            .append(true)
            .open(std::env::temp_dir().join("NukeAV_debug.log"))
        { ... }
    };
}
```

**Impact:** Hundreds of syscalls/second during export/import. Severe I/O bottleneck.

**Fix:** Use `tracing` crate with file appender, or single global `Mutex<File>` opened once.

---

### 17. Duplicate `log_debug` Implementation in `export.rs`

**Location:** `export.rs` lines 6-23

```rust
fn log_debug(msg: &str) { ... }  // Duplicate of macro in lib.rs!
```

**Impact:** Inconsistent logging, maintenance burden.

**Fix:** Use the macro from `crate::log_debug!`.

---

### 18. `get_dynamic_cache_size` Reads System RAM Every Call — **UNNECESSARY SYSCALL**

**Location:** `importer.rs` lines 100-143, called from `image.rs` lines 118, 145

```rust
pub fn get_dynamic_cache_size() -> usize {
    // ... calls GlobalMemoryStatusEx / sysctlbyname EVERY TIME ...
}
```

**Impact:** Called during every frame cache eviction check — syscall overhead.

**Fix:** Cache result in `OnceLock` or compute once at startup.

---

### 19. `temp_bgra64_buffer` Resized Every Frame — **ALLOCATION THRASHING**

**Location:** `image.rs` lines 329-333

```rust
let mut temp_buf = importer_data.temp_bgra64_buffer.lock().unwrap();
if temp_buf.len() < num_pixels * 4 {
    temp_buf.resize(num_pixels * 4, 0);  // ❌ Reallocates on resolution change
}
```

**Impact:** Resolution changes (e.g., proxy toggling) cause reallocation.

**Fix:** Pre-allocate for max expected resolution, or use `Vec::with_capacity`.

---

### 20. Audio Buffer `Vec<Vec<f32>>` Grows Unbounded — **MEMORY LEAK RISK**

**Location:** `ffmpeg.rs` lines 798-827, `export.rs` lines 514-530

```rust
// In resample_and_buffer_audio:
self.audio_buffer[ch].extend_from_slice(&out_buffers[ch][..converted as usize]);
// Never drained except in encode_frame loop which may not keep up
```

**Impact:** If audio render produces faster than encoder consumes, buffer grows indefinitely.

**Fix:** Add max buffer size, drop oldest samples, or backpressure.

---

### 21. `container_choice` Logic Uses Magic Numbers — **UNMAINTAINABLE**

**Location:** `export.rs` lines 121-127, `ffmpeg.rs` lines 619-642

```rust
let codec_choice = if export_rec.fileType == u32::from_be_bytes(*b"NukA") { 0 }  // AV1
                  else if export_rec.fileType == u32::from_be_bytes(*b"Nuk9") { 1 }  // VP9
                  else { 2 };  // VP8
```

**Impact:** Fragile, no documentation of FourCC codes.

**Fix:** Define constants with comments.

---

### 22. No `Send`/`Sync` for `ImporterData` — **UNSAFE THREAD SHARING**

**Location:** `types.rs` (not shown but implied by usage in `file.rs`)

```rust
// ImporterData contains:
ffmpeg: Arc<Mutex<FFmpegContext>>,  // ✅ Send+Sync
cache: Arc<(Mutex<CacheState>, Condvar)>,  // ✅
worker_tx: std::sync::mpsc::Sender<WorkerCommand>,  // ✅
worker_thread: Option<std::thread::JoinHandle<()>>,  // ❌ JoinHandle is NOT Send if thread not joined!
hw_device_ctx: *mut AVBufferRef,  // ❌ Raw pointer!
std_parms: *mut imStdParms,  // ❌ Raw pointer from host!
async_data_ptr: *mut c_void,  // ❌ Raw pointer!
```

**Impact:** `ImporterData` sent across threads (worker, async) but contains non-Send types. UB risk.

**Fix:** Wrap raw pointers in `NonNull` with proper `Send`/`Sync` impls (if safe), or use `Arc<Mutex<>>`.

---

### 23. `PrTime` to Frame Conversion Uses Float — **PRECISION LOSS**

**Location:** `async_importer.rs` lines 113-115, 205-207, `export.rs` line 321

```rust
const TICKS_PER_SEC: f64 = 254016000000.0;
let time_sec = frame_time as f64 / TICKS_PER_SEC;
let frame_number = (time_sec * fps).round() as i32;
```

**Impact:** `f64` has 53-bit mantissa. `PrTime` is 64-bit integer. For long timelines (> ~104 days), precision loss causes frame drift.

**Fix:** Use integer arithmetic: `frame_number = (frame_time * fps_num) / (fps_den * TICKS_PER_SEC)` with 128-bit intermediate.

---

### 24. `av_seek_frame` with `AVSEEK_FLAG_BACKWARD` Only — **INACCURATE SEEKING**

**Location:** `image.rs` lines 70-76

```rust
av_seek_frame(ffmpeg.format_ctx, video_stream_idx, target_pts, AVSEEK_FLAG_BACKWARD as i32);
```

**Impact:** Always seeks to keyframe BEFORE target. For forward scrubbing, adds latency. Should use `AVSEEK_FLAG_ANY` or combine flags.

**Fix:** Use `AVSEEK_FLAG_BACKWARD | AVSEEK_FLAG_ANY` for nearest keyframe.

---

### 25. No Timeout on `Condvar::wait` — **POTENTIAL DEADLOCK**

**Location:** `image.rs` line 255

```rust
state = cvar.wait(state).unwrap();  // Waits forever!
```

**Impact:** If worker thread panics or deadlocks, main thread hangs forever → Premiere freeze.

**Fix:** Use `wait_timeout` with fallback, or poison detection.

---

## 🟢 LOW Issues (Code Quality)

### 26. `#[allow(dead_code)]` and `#[allow(warnings)]` on Entire Modules

**Location:** `lib.rs` lines 1-2, `ffmpeg.rs` line 1, `adobe.rs` lines 1-7

```rust
#![allow(dead_code)]
#![allow(unsafe_op_in_unsafe_fn)]
#![allow(warnings)]  // ❌ Hides real issues!
```

**Impact:** Masks legitimate warnings, dead code accumulates.

**Fix:** Remove blanket allows, fix individual warnings.

---

### 27. `symphonia` Dependency Unused — **BLOAT**

**Location:** `Cargo.toml` line 12

```toml
symphonia = { version = "0.6", features = ["all"] }
```

**Impact:** Adds compile time, binary size. Not used anywhere in codebase (grep confirms).

**Fix:** Remove if not needed, or use for audio parsing instead of FFmpeg.

---

### 28. `mp4` and `webm-iterable` Dependencies Unused

**Location:** `Cargo.toml` lines 13-14

```toml
mp4 = "0.14"
webm-iterable = "0.6"
```

**Impact:** Same as above — unused dependencies.

---

### 29. Magic Numbers Throughout — **UNMAINTAINABLE**

Examples:
- `image.rs` line 69: `requested_frame > last_decoded_frame + 10` (why 10?)
- `image.rs` line 193: `decode_attempts > 1000`
- `ffmpeg.rs` line 149: `(*codec_ctx).gop_size = 250` (fallback)
- `export.rs` line 363: `total_passes = 2` for multipass

**Fix:** Define as `const` with comments.

---

### 30. Inconsistent Error Return Types

Some functions return `prMALError`, others `Result<_, String>`, others `Option<>`.

**Fix:** Standardize on `Result<_, PluginError>` with `From` impls.

---

## 📋 Platform-Specific Summary

### Windows-Specific Issues
| Issue | Severity | File/Line |
|-------|----------|-----------|
| Hardcoded MSYS2 paths in build.rs | 🔴 Critical | build.rs:147-155 |
| `cmd /C bootstrap-vcpkg.bat` assumes cmd.exe | 🟠 High | build.rs:207-210 |
| `Secur32`, `Ncrypt` etc. linking OK | ✅ OK | build.rs:287-294 |
| `prRect` uses `i32` fields | ✅ OK | async_importer.rs:291-297 |

### macOS-Specific Issues
| Issue | Severity | File/Line |
|-------|----------|-----------|
| No libclang auto-detect (Xcode) | 🔴 Critical | build.rs:58-73 |
| Wrong vcpkg bootstrap script | 🔴 Critical | build.rs:212-217 |
| Missing `videotoolbox` FFmpeg feature | 🔴 Critical | build.rs:191-193 |
| Missing framework linking (VideoToolbox, etc.) | 🟠 High | build.rs:295-305 |
| `prRect` uses `i16` — overflow at 4K | 🔴 Critical | async_importer.rs:298-304 |
| `EAGAIN` value differs (35 vs 11) | 🔴 Critical | image.rs:171 |
| No Metal/Vulkan hwaccel path | 🟠 High | file.rs:125-149 |
| `sysctlbyname` for RAM detection OK | ✅ OK | importer.rs:121-130 |

### Linux-Specific Issues
| Issue | Severity | File/Line |
|-------|----------|-----------|
| Triplet falls through to macOS | 🔴 Critical | build.rs:185-187 |
| No VA-API / VDPAU hwaccel | 🟠 High | file.rs:125-149 |
| `prRect` assumes macOS layout | 🔴 Critical | async_importer.rs:298-304 |

---

## ⚡ Optimization Opportunities

### 1. **Frame Decoding Pipeline** (High Impact)
- **Current:** Seek → decode sequentially → cache
- **Optimization:** Implement **parallel pipeline** — decode-ahead with multiple worker threads, prioritized by distance to playhead
- **Expected gain:** 2-3x scrubbing responsiveness

### 2. **SwsContext Reuse** (Medium Impact)
- **Current:** Cached per `SwsParams` struct
- **Optimization:** Pre-create contexts for common format transitions (BGRA→NV12, BGRA64→P010)
- **Expected gain:** Eliminate `sws_getContext` latency on format change

### 3. **Audio Buffer Pool** (Medium Impact)
- **Current:** `Vec<Vec<f32>>` allocated per frame
- **Optimization:** Ring buffer with pre-allocated capacity
- **Expected gain:** Zero allocations in hot path

### 4. **Logging Overhaul** (High Impact for Debug Builds)
- **Current:** File open/close per log line
- **Optimization:** `tracing` + `tracing-appender` with non-blocking writer
- **Expected gain:** 10-100x logging throughput

### 5. **SIMD Pixel Conversion** (Low-Medium Impact)
- **Current:** Scalar loops in `bgra64_to_f32`, `f32_to_bgra64`, `bgra64_to_u16_shift`
- **Optimization:** Use `std::simd` or `packed_simd` for 4x/8x throughput
- **Expected gain:** 2-4x faster pixel format conversion

### 6. **Cache Data Structure** (Low Impact)
- **Current:** `Vec` with `remove(0)` O(n)
- **Optimization:** `VecDeque` or `RingBuffer`
- **Expected gain:** Negligible for 32 frames, but correct

---

## 🛠 Recommended Fix Priority Order

1. **macOS Build Fixes** (Critical — blocks platform)
   - Fix `build.rs` libclang detection for Xcode
   - Fix vcpkg bootstrap for macOS
   - Add `videotoolbox` FFmpeg feature
   - Fix framework linking

2. **Memory Safety Fixes** (Critical — crashes)
   - Fix `hw_device_ctx` double-free
   - Join worker thread on close
   - Fix `AsyncImporterData` ownership
   - Add `Send`/`Sync` safety

3. **Portability Fixes** (Critical — wrong behavior)
   - Fix `EAGAIN` handling
   - Fix `prRect` for macOS
   - Fix `PrTime` integer math
   - Fix seek flags

4. **Performance Fixes** (High — user experience)
   - Fix logging I/O bottleneck
   - Cache `get_dynamic_cache_size`
   - Pre-allocate temp buffers
   - Audio buffer pool

5. **Code Quality** (Medium — maintainability)
   - Remove unused dependencies
   - Remove blanket `allow` attributes
   - Replace magic numbers with constants
   - Standardize error handling

---

## 📝 Suggested `build.rs` macOS Fixes

```rust
// libclang detection for macOS
if env::var("LIBCLANG_PATH").is_err() {
    for candidate in &[
        // Windows
        r"C:\Program Files\LLVM\bin",
        r"C:\Program Files (x86)\LLVM\bin",
        r"C:\msys64\clang64\bin",
        r"C:\msys64\mingw64\bin",
        // macOS
        "/Library/Developer/CommandLineTools/usr/bin",
        "/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin",
        "/opt/homebrew/opt/llvm/bin",  // Apple Silicon Homebrew
        "/usr/local/opt/llvm/bin",      // Intel Homebrew
    ] { ... }
}

// FFmpeg features per platform
let ffmpeg_features = if target_os == "windows" {
    "ffmpeg[core,avcodec,avformat,swscale,swresample,vpx,dav1d,aom,nvcodec,amf,qsv]"
} else if target_os == "macos" {
    "ffmpeg[core,avcodec,avformat,swscale,swresample,vpx,dav1d,aom,videotoolbox]"
} else {  // linux
    "ffmpeg[core,avcodec,avformat,swscale,swresample,vpx,dav1d,aom,vaapi,vdpau]"
};

// Triplet per platform
let triplet = match (target_os.as_str(), target_arch.as_str()) {
    ("windows", _) => "x64-windows-static",
    ("macos", "aarch64") => "arm64-osx",
    ("macos", _) => "x64-osx",
    ("linux", "aarch64") => "arm64-linux",
    ("linux", _) => "x64-linux",
    _ => panic!("Unsupported target: {}-{}", target_os, target_arch),
};

// macOS framework linking
if target_os == "macos" {
    println!("cargo:rustc-link-lib=framework=CoreFoundation");
    println!("cargo:rustc-link-lib=framework=CoreVideo");
    println!("cargo:rustc-link-lib=framework=CoreMedia");
    println!("cargo:rustc-link-lib=framework=VideoToolbox");
    println!("cargo:rustc-link-lib=framework=AudioToolbox");
    println!("cargo:rustc-link-lib=framework=Security");
    println!("cargo:rustc-link-lib=framework=AppKit");
    println!("cargo:rustc-link-lib=framework=Metal");        // For Metal hwaccel
    println!("cargo:rustc-link-lib=iconv");
    println!("cargo:rustc-link-lib=bz2");
    println!("cargo:rustc-link-lib=z");
    println!("cargo:rustc-link-lib=lzma");
    println!("cargo:rustc-link-lib=zstd");
}
```

---

*End of Report*