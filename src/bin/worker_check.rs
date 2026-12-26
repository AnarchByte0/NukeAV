#![allow(unsafe_op_in_unsafe_fn)]
use NukeAV::ffmpeg_ffi::*;
use NukeAV::importer::{types::*, image::worker_thread_loop, file::get_format};
use std::{ptr,ffi::CString,sync::{Arc,Mutex,Condvar,mpsc},collections::{VecDeque,HashSet},time::{Duration,Instant}};
fn main() { unsafe { run(); } }
unsafe fn run() {
 let args:Vec<String>=std::env::args().collect();
 let path=CString::new(args[1].as_str()).unwrap();
 let mut fmt=ptr::null_mut();
 assert_eq!(avformat_open_input(&mut fmt,path.as_ptr(),ptr::null_mut(),ptr::null_mut()),0);
 assert!(avformat_find_stream_info(fmt,ptr::null_mut())>=0);
 let mut codec=ptr::null();
 let idx=av_find_best_stream(fmt,AVMEDIA_TYPE_VIDEO,-1,-1,&mut codec,0);
 assert!(idx>=0);
 let stream=*(*fmt).streams.add(idx as usize);
 let ctx=avcodec_alloc_context3(codec);
 assert_eq!(avcodec_parameters_to_context(ctx,(*stream).codecpar),0);
 (*ctx).thread_type=FF_THREAD_SLICE as i32;
 if args.get(2).map(|s|s.as_str())!=Some("software") {
  let mut dev=ptr::null_mut();
  assert_eq!(av_hwdevice_ctx_create(&mut dev,AV_HWDEVICE_TYPE_CUDA,ptr::null(),ptr::null_mut(),0),0);
  (*ctx).hw_device_ctx=dev; (*ctx).get_format=Some(get_format); (*ctx).extra_hw_frames=8;
 }
 assert_eq!(avcodec_open2(ctx,codec,ptr::null_mut()),0);
 let ff=Arc::new(Mutex::new(FFmpegContext{format_ctx:fmt,codec_ctx:ctx,frame:av_frame_alloc(),packet:av_packet_alloc(),audio_format_ctx:ptr::null_mut(),audio_packet:ptr::null_mut(),audio_codec_ctx:ptr::null_mut(),audio_frame:ptr::null_mut(),swr_ctx:ptr::null_mut()}));
 let cache=Arc::new((Mutex::new(CacheState{frame_cache:VecDeque::new(),decoding_in_progress:HashSet::new()}),Condvar::new()));
 let (tx,rx)=mpsc::channel(); let c=cache.clone();
 let worker=std::thread::spawn(move||worker_thread_loop(ff,idx,c,rx));
 let mut failures=0;
 let mut frames=vec![0,1,2,20,100,101,108,111,500,510,7228,7270,7315,50,0];
 if args.iter().any(|s|s=="--stress") {frames.extend(0..1500); frames.extend((0..40).map(|i|(i*3571)%15000));}
 let total=frames.len(); let all_start=Instant::now();
 for n in frames {
  let start=Instant::now(); let mut guard=cache.0.lock().unwrap(); guard.decoding_in_progress.insert(n);
  tx.send(WorkerCommand::DecodeVideoFrame(n)).unwrap();
  while guard.decoding_in_progress.contains(&n) {
   let (g,t)=cache.1.wait_timeout(guard,Duration::from_secs(10)).unwrap(); guard=g;
   if t.timed_out(){eprintln!("TIMEOUT {n}");std::process::exit(2);}
  }
  let found=guard.frame_cache.iter().any(|f|f.frame_number==n);
  if !found || total<100 {println!("frame={n} ok={found} ms={} cache={:?}",start.elapsed().as_millis(),guard.frame_cache.iter().map(|f|f.frame_number).collect::<Vec<_>>());}
  if !found {failures+=1;}
 }
 tx.send(WorkerCommand::Terminate).unwrap();worker.join().unwrap();
 println!("requests={total} failures={failures} elapsed_ms={}",all_start.elapsed().as_millis());
 if failures>0{std::process::exit(1);}
}
