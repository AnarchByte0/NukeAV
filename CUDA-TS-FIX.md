# Experimental Windows CUDA / MPEG-TS seek fix

Based on AnarchByte0/NukeAV v5.3.0. Original authorship and the GPLv3 license,
including its Adobe SDK linking exception, are retained in LICENSE.

## Changes

- Choose CUDA before D3D11VA when the selected decoder advertises device-context support.
- Reserve eight extra CUDA surfaces and log the actual decoded-frame backend.
- Preroll MPEG-TS timestamp seeks by five seconds so HEVC reference frames can be decoded.
- Seek to the beginning by byte offset for early TS requests; extend preroll on overshoot.
- Clear retained previous-frame state on seeks to avoid using a frame from an unrelated position.
- Add a standalone worker regression runner using the same decode worker as the plugin.

The original failure was reproduced with requests returning later frames (for example,
request 0 returned frame 102), followed by repeated decode failures in Premiere.

## Verified and unverified

Windows x64 MSVC build succeeded with user-supplied Premiere Pro 27 SDK headers and
FFmpeg 9.1 shared libraries. The actual CUDA decode worker completed 1,555 requests
with zero missing requested frames on one 1080p50 HEVC TS recording. This covers
1,500 sequential requests and 40 large forward/backward jumps, plus 15 regression
positions. This is a targeted test, not a complete compatibility or fidelity suite.

Premiere loaded the CUDA plugin and reported CUDA/NVDEC. The later TS-seek fix was
installed; full interactive timeline playback after that replacement has NOT yet
been verified. Hardware fallback after a mid-stream decoding error is not implemented.

## Formats

Video routing includes H.264/HEVC, AV1, VP8/VP9, MPEG-1/2/4, ProRes, DNxHD,
FFV1 and other codecs listed in src/utils/importer.rs. A codec also needs a
decoder in the linked FFmpeg build and a supported container/profile.

MP4/MOV H.264 and HEVC are normally left to Adobe. The optional
override_mp4=true and override_mov=true configuration settings change that routing.
CUDA support is codec-, profile-, GPU- and driver-dependent; it does not accelerate
every supported codec. Audio decoding uses the CPU.

Standalone audio extensions registered by this plugin include FLAC, Opus/Ogg/OGA,
MKA, AC3/EAC3 and DTS/DTSHD. Embedded audio is decoded through FFmpeg, including
AAC, MP3, FLAC, Opus, Vorbis, ALAC and PCM when the linked build provides them.
Standalone MP3/WAV/AAC/M4A extensions are not explicitly registered by this plugin;
do not interpret FFmpeg decoder availability as proof of plugin file routing.
Multichannel audio is downmixed to stereo by default; audio_passthrough=true
requests the original channel count. These other formats and multichannel paths
have not been validated by this patch's HEVC video regression test.

## Build and test

Follow the upstream build instructions, use a fresh dedicated vcpkg build tree,
and supply your own Adobe SDK. The SDK and user media are not included.

For an existing matching FFmpeg SDK, set SKIP_FFMPEG_BUILD=1 and FFMPEG_INCLUDE_DIR
to its include directory. This links the libraries in its sibling lib directory.
Use the same FFmpeg release for headers, import libraries and runtime DLLs.
Run from an x64 Visual Studio developer environment with Rust MSVC and libclang.

    cargo build --release --target x86_64-pc-windows-msvc
    cargo run --release --bin worker_check -- path/to/long-hevc.ts --stress

The stress fixture needs at least 15,000 frames. The default shorter test still
requires frame 7,315. Use "software" as the second argument to compare CPU decode.
Make matching FFmpeg DLLs available on PATH when running the test executable.

A shared-library build needs its matching runtime DLLs as well as NukeAV.prm.
Copying only the PRM is insufficient. Close Premiere before replacement, back up
the existing plugin outside Adobe's scanned plugin folders, install one copy,
and set force_software_decode=false in the NukeAV config to enable hardware.

No redistributable binary bundle is provided here: this branch publishes source.
The tested local shared build used external FFmpeg binaries; a public bundle needs
its corresponding source and dependency-license materials assembled separately.
