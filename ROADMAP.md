# NukeAV Roadmap

Where NukeAV is heading after the 5.1.x line. This is a priorities document,
not a promise of dates: items move when someone implements and verifies them.
Status values: **Planned**, **Researching**, **Help wanted**, **Done**.

The comparison columns below reflect the public product pages of
[AfterCodecs](https://www.autokroma.com/AfterCodecs) (exporter) and
[Influx](https://www.autokroma.com/Influx) (importer) as of December 2026.

## Where NukeAV is behind today (honest gap table)

| Capability | NukeAV | AfterCodecs / Influx | Status |
| :--- | :--- | :--- | :--- |
| ProRes export (422 LT/HQ, 4444, XQ) | Yes (`prores_ks`, 6 profiles, MOV, shipped in `v5.1.3+`) | AfterCodecs: yes (8 profiles) | Done (4444 alpha planned) |
| HAP export (HAP, HAP Q, alpha) | Import only | AfterCodecs: yes (4 codecs) | Planned |
| 4:2:2 / 4:4:4 H.264/H.265, x264 RGB & CRF 0 lossless | 4:4:4 + CRF 0 lossless (`libx264`/`libx265`/`libaom-av1`, `v5.2.0`) | AfterCodecs: yes | Done (4:2:2 / RGB planned) |
| Audio-only export (`.flac` / `.opus` / `.ogg`) | Yes (`NukS`, `v5.2.0`) | AfterCodecs: yes | Done |
| Odd resolution guard (`4:2:0`) | Yes (validation + encoder guard, `v5.2.0`) | Handled | Done |
| Multi-render markers (batch export per marker) | No | AfterCodecs: yes | Researching |
| Export each audio track as its own file | No | AfterCodecs: yes | Researching |
| macOS signing / notarization | Manual `xattr` de-quarantine | Commercial signed builds | Help wanted |
| Linux / Wine support | Via [PremiereNux](https://github.com/BuggingDev/PremiereNux) (`v5.1.4` pinned) | Windows / macOS only | Done (community integration) |
| Commercial support | Community (GitHub) | Paid support | Ongoing |

Where NukeAV is already ahead: it is free and open source (GPLv3),
combines import **and** export in one plugin, and exports AV1 / VP9 / VP8 /
GIF / WebP (including WebM alpha) with NVENC / AMF / QSV / VideoToolbox or
SVT-AV1 / libaom / libvpx - codecs neither paid alternative exports.

## Prioritized work

### P1 - Codec parity (highest user value)

#### 1. ProRes export - Done (released in `v5.1.3+`)
- **Why:** the most requested delivery codec for editing/archival; AfterCodecs
  sells this exact feature (including on Windows).
- **What was done:** `prores_ks` enabled in `build.rs` (verified
  `CONFIG_PRORES_KS_ENCODER=1` in the pinned FFmpeg 9.1 build), new
  `NukP` exporter with the MOV family only, profile dropdown
  (422 Proxy/LT/422/HQ/4444/4444 XQ) mapped to the encoder's private
  `profile` option, `yuv422p10le`/`yuv444p10le` negotiation, extension and
  container validation.
- **Remaining:** Premiere-side verification with real footage, and 4444
  alpha (`yuva444p10le`, currently rejected explicitly).
- **Verified:** ignored integration test
  `prores_export_roundtrip_with_real_ffmpeg` encodes two frames and probes
  the MOV (`codec_id == AV_CODEC_ID_PRORES`).

#### 2. `v5.2.0` quick wins (zero new dependencies) - Done
- **4:4:4 + `CRF 0` lossless:** implemented for H.264 (`libx264`), HEVC (`libx265`), and AV1 (`libaom-av1`).
- **Odd resolution guard (`4:2:0`):** enforced in `exSelValidateOutputSettings` and `FFmpegEncoder::new`.
- **Audio-only export (`.flac` / `.opus` / `.ogg`):** added dedicated `Audio Only (Nuke)` (`NukS`) exporter.
- **Issue templates & CI smoke tests:** added `.github/ISSUE_TEMPLATE/` and real-FFmpeg ignored smoke tests in `rust.yml`.

#### 2. HAP export
- **Why:** HAP is the standard for fast playback of high-resolution
  intermediate footage; we already import it.
- **Scope:** the `hap` encoder is a single FFmpeg encoder whose `format`
  option selects HAP / HAP alpha / HAP Q; enable it plus the vcpkg
  `snappy` feature, then add a `NukP`-style MOV exporter variant.
- **Acceptance criteria:** exported HAP/HAP Q/HAP alpha files round-trip
  through NukeAV's own importer and play in Premiere.
- **Notes:** verified from the FFmpeg 9.1 sources that
  `hap_encoder_deps="libsnappy"` and the current vcpkg build passes
  `--disable-libsnappy`, so the encoder is compiled out today.
- **Effort:** M

#### 3. 4:2:2 / 4:4:4 chroma (and x264 RGB)
- **Why:** needed for compositing, keying, UV/alpha passes and broadcast.
- **Scope:** add a chroma-subsampling choice for H.264/H.265, extend
  `sws_getContext` target formats (`yuv422p(10le)`, `yuv444p(10le)`), update
  profile guards (VP9 already refuses 4:2:0-incompatible profiles) and
  hardware-encoder fallbacks (most HW encoders are 4:2:0 only).
- **Acceptance criteria:** x264 High 4:2:2 / 4:4:4 and x265 Main 4:2:2 / 4:4:4
  outputs decode cleanly; selecting 4:2:2 with an HW encoder falls back to
  software or reports a clear error.
- **Effort:** M-L

### P2 - Workflow features

#### 4. Multi-render markers
- **Why:** batch-export ranges of a sequence in one pass (AfterCodecs feature).
- **Scope:** research how the host drives per-marker renders. Note: the 26.0
  SDK headers contain no `MultiRender` symbol, so the mechanism must be
  traced from the host behaviour and the SDK docs in `sdk/` before design.
- **Acceptance criteria:** a sequence with N markers produces N files named
  from the marker comments; documented in the README.
- **Effort:** L (research-heavy)

#### 5. Per-track audio export
- **Why:** OBS-style multi-track recordings and stem delivery.
- **Scope:** determine whether the host requests separate audio files or the
  exporter must create multiple audio streams; implement and document.
- **Acceptance criteria:** a 3-track source yields 3 audio files (or streams)
  matching the source tracks.
- **Effort:** M-L

### P3 - Compatibility and trust

#### 6. macOS signing and notarization
- **Why:** users currently have to run `xattr -rd com.apple.quarantine`.
- **Scope:** Developer ID signing + notarization in the release workflow
  (requires an Apple certificate in CI secrets).
- **Acceptance criteria:** the macOS bundle installs without Gatekeeper
  warnings on a clean machine.
- **Effort:** S-M (mostly CI/secrets)

#### 7. Project maturity & ecosystem
- Keep a regular release cadence with green CI on Windows and macOS (all reported bugs in Issues #2–#5 resolved as of `v5.1.4`).
- Never overwrite or delete the `v5.1.4` release asset — it is SHA-256-pinned by [PremiereNux](https://github.com/BuggingDev/PremiereNux) (`PR #8` pending to add opt-in `--latest`).
- Optional CI/DX improvements: run real-FFmpeg smoke tests in `.github/workflows/rust.yml` before release publish, and add a local `scripts/preflight.ps1`.
- Issue templates that ask for `NukeAV_debug.log` + `ffprobe` output (the release-visible diagnostics added in the 5.1.x line make reports actionable).
- Growing test coverage for every fixed bug (no fix without a regression test).
- Distribution & discoverability: `krzemienski/awesome-video` PR open; revisit `rust-unofficial/awesome-rust` once past 50 stars or 2,000 downloads.
- Sponsorship (Ko-fi / BMC) funds codec, CI and hardware testing time.

## Non-goals

- Supporting Adobe hosts older than 2024 - NukeAV targets 2024-2027+.
- Hijacking Adobe's native `.mp4`/`.mov` H.264/HEVC importer by default
  (`override_mp4`/`override_mov` stay opt-in).
- Shipping a proprietary or paid tier - NukeAV stays GPLv3.
- Bundling Adobe's SDK headers (proprietary; users supply them, see README).

## Contributing

Pick any item, open an issue first to agree on the design, and read the
`adobe-sdk-contract-check`, `rust-deep-review` and `rust-verify-gate` skills
if you work with an agent. Every change must keep `cargo test`, clippy with
`-D warnings`, and the real Windows/macOS release builds green.
