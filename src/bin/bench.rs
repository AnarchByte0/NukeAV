//! NukeAV decode benchmark: `cargo run --release --bin bench -- <input> [frames]`
//! Decodes up to N video frames with the stock FFmpeg pipeline (software
//! decode, no HW accel) and prints average ms/frame and FPS.

#![allow(warnings)]
#![allow(clippy::all)]
#![allow(non_upper_case_globals)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(dead_code)]
#![allow(unsafe_op_in_unsafe_fn)]

use std::ffi::CString;
use std::ptr;
use std::time::Instant;

// Depend on the plugin lib so its build-script link directives (vcpkg
// FFmpeg libs + transitive deps) also apply to this binary.
use NukeAV as _;



include!(concat!(env!("OUT_DIR"), "/ffmpeg_bindings.rs"));

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: bench <input_file> [frame_count]");
        std::process::exit(2);
    }
    let target_frames: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(300);
    let path = CString::new(args[1].as_str()).expect("invalid path");

    unsafe {
        let mut fmt_ctx: *mut AVFormatContext = ptr::null_mut();
        if avformat_open_input(&mut fmt_ctx, path.as_ptr(), ptr::null_mut(), ptr::null_mut()) != 0 {
            eprintln!("bench: failed to open {}", args[1]);
            std::process::exit(1);
        }
        if avformat_find_stream_info(fmt_ctx, ptr::null_mut()) < 0 {
            eprintln!("bench: failed to find stream info in {}", args[1]);
            std::process::exit(1);
        }

        let mut codec_ptr: *const AVCodec = ptr::null();
        let stream_idx = av_find_best_stream(
            fmt_ctx,
            AVMEDIA_TYPE_VIDEO,
            -1,
            -1,
            &mut codec_ptr,
            0,
        );
        if stream_idx < 0 || codec_ptr.is_null() {
            eprintln!("bench: no video stream found in {}", args[1]);
            std::process::exit(1);
        }
        let mut codec_ctx = avcodec_alloc_context3(codec_ptr);
        let stream = *(*fmt_ctx).streams.add(stream_idx as usize);
        if avcodec_parameters_to_context(codec_ctx, (*stream).codecpar) < 0
            || avcodec_open2(codec_ctx, codec_ptr, ptr::null_mut()) < 0
        {
            eprintln!("bench: failed to open decoder");
            std::process::exit(1);
        }

        let mut packet = av_packet_alloc();
        let mut frame = av_frame_alloc();
        let start = Instant::now();
        let mut decoded: usize = 0;
        let mut packets_read: usize = 0;
        let max_packets = target_frames.saturating_mul(1000).max(100_000);

        'outer: while decoded < target_frames && packets_read < max_packets {
            // Drain any frames the decoder already has buffered.
            loop {
                let ret = avcodec_receive_frame(codec_ctx, frame);
                if ret == 0 {
                    decoded += 1;
                    if decoded >= target_frames {
                        break 'outer;
                    }
                } else {
                    break;
                }
            }
            if av_read_frame(fmt_ctx, packet) < 0 {
                // Flush remaining decoder frames at EOF.
                avcodec_send_packet(codec_ctx, ptr::null());
                loop {
                    if avcodec_receive_frame(codec_ctx, frame) == 0 {
                        decoded += 1;
                        if decoded >= target_frames {
                            break 'outer;
                        }
                    } else {
                        break 'outer;
                    }
                }
            }
            packets_read += 1;
            if (*packet).stream_index == stream_idx {
                avcodec_send_packet(codec_ctx, packet);
            }
            av_packet_unref(packet);
        }
        let elapsed = start.elapsed();

        av_frame_free(&mut frame);
        av_packet_free(&mut packet);
        avcodec_free_context(&mut codec_ctx);
        avformat_close_input(&mut fmt_ctx);

        if decoded == 0 {
            eprintln!("bench: decoded 0 frames from {}", args[1]);
            std::process::exit(1);
        }
        let secs = elapsed.as_secs_f64();
        let ms_per_frame = elapsed.as_millis() as f64 / decoded as f64;
        let fps = decoded as f64 / secs;
        println!(
            "bench: {} frames decoded in {:.2}s -> {:.2} ms/frame ({:.1} FPS)",
            decoded, secs, ms_per_frame, fps
        );
    }
}
