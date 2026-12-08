use crate::ffmpeg_ffi::*;
use std::sync::{Arc, Mutex, Condvar};
use std::sync::mpsc::Sender;
use std::collections::{HashSet, VecDeque};
use std::thread::JoinHandle;

#[derive(Clone)]
pub struct CachedFrame {
    pub frame_number: i32,
    pub frame: *mut AVFrame,
}
unsafe impl Send for CachedFrame {}
unsafe impl Sync for CachedFrame {}

pub struct FFmpegContext {
    pub format_ctx: *mut AVFormatContext,
    pub codec_ctx: *mut AVCodecContext,
    pub frame: *mut AVFrame,
    pub packet: *mut AVPacket,
    // Separate demuxer context + packet for audio: sharing one AVFormatContext
    // between the video worker and the audio path made av_read_frame interleave
    // and silently discard video packets (missing frames), and audio seeks
    // dragged the shared demuxer away mid-decode.
    pub audio_format_ctx: *mut AVFormatContext,
    pub audio_packet: *mut AVPacket,
    pub audio_codec_ctx: *mut AVCodecContext,
    pub audio_frame: *mut AVFrame,
    pub swr_ctx: *mut SwrContext,
}
unsafe impl Send for FFmpegContext {}
unsafe impl Sync for FFmpegContext {}

pub struct CacheState {
    pub frame_cache: VecDeque<CachedFrame>,
    pub decoding_in_progress: HashSet<i32>,
}

/// Select the video/audio stream for the host's `streamIdx`.
///
/// `streamIdx` is an index within each media type; attached pictures (cover
/// art) are never exposed as video streams. Falls back to the first stream of
/// each type when the requested index does not exist.
pub unsafe fn select_streams(fmt_ctx: *mut AVFormatContext, stream_idx: i32) -> (i32, i32) {
    let mut videos = Vec::new();
    let mut audios = Vec::new();
    for i in 0..(*fmt_ctx).nb_streams {
        let stream = *(*fmt_ctx).streams.add(i as usize);
        let codecpar = (*stream).codecpar;
        match (*codecpar).codec_type {
            AVMEDIA_TYPE_VIDEO
                if ((*stream).disposition as u32 & AV_DISPOSITION_ATTACHED_PIC) == 0 =>
            {
                videos.push(i as i32)
            }
            AVMEDIA_TYPE_AUDIO => audios.push(i as i32),
            _ => {}
        }
    }

    let idx = stream_idx.max(0) as usize;
    let video = videos.get(idx).or_else(|| videos.first()).copied().unwrap_or(-1);
    let audio = audios.get(idx).or_else(|| audios.first()).copied().unwrap_or(-1);
    (video, audio)
}

pub enum WorkerCommand {
    DecodeVideoFrame(i32),
    Terminate,
}

#[derive(PartialEq, Eq, Clone, Copy)]
pub struct SwsParams {
    pub src_w: i32,
    pub src_h: i32,
    pub src_fmt: i32,
    pub dst_w: i32,
    pub dst_h: i32,
    pub dst_fmt: i32,
}

pub struct CachedSws {
    pub ctx: *mut SwsContext,
    pub params: SwsParams,
}
unsafe impl Send for CachedSws {}
unsafe impl Sync for CachedSws {}

/// Mutable audio decode state, owned behind a Mutex so importer callbacks
/// only ever hold a shared reference to ImporterData.
pub struct AudioBufferState {
    pub buffer: Vec<Vec<f32>>,
    pub start_sample: i64,
    pub needs_first_pts: bool,
}

/// State shared between the synchronous importer instance and any async
/// importer created from it. The async importer owns an `Arc` clone, so it
/// stays valid after the host closes the synchronous file instance (the SDK
/// explicitly requires async private data not to link to the standard
/// importer).
pub struct ImporterShared {
    pub ffmpeg: Arc<Mutex<FFmpegContext>>,
    pub video_stream_idx: i32,
    pub audio_stream_idx: i32,
    /// Channel count reported to the host in imGetInfo8.
    pub audio_channels: i32,

    // Threading and Cache
    pub cache: Arc<(Mutex<CacheState>, Condvar)>,
    pub worker_tx: Sender<WorkerCommand>,
    pub worker_thread: Mutex<Option<JoinHandle<()>>>,

    pub audio: Mutex<AudioBufferState>,
    pub hw_device_ctx: *mut AVBufferRef,
    pub last_decoded_frame: Mutex<i32>,
    pub temp_bgra64_buffer: Mutex<Vec<u16>>,
    pub sws_cache: Mutex<Option<CachedSws>>,
}
unsafe impl Send for ImporterShared {}
unsafe impl Sync for ImporterShared {}

/// Per-file instance data owned by the host.
pub struct ImporterData {
    pub shared: Arc<ImporterShared>,
}

impl Drop for ImporterShared {
    fn drop(&mut self) {
        // Stop background thread
        let _ = self.worker_tx.send(WorkerCommand::Terminate);
        if let Some(handle) = self
            .worker_thread
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = handle.join();
        }

        unsafe {
            // Free the cache frames
            let cache_guard = self.cache.0.lock().unwrap_or_else(|e| e.into_inner());
            for f in &cache_guard.frame_cache {
                let mut frame_ptr = f.frame;
                if !frame_ptr.is_null() {
                    av_frame_free(&mut frame_ptr);
                }
            }

            if !self.hw_device_ctx.is_null() {
                av_buffer_unref(&mut self.hw_device_ctx);
            }

            let mut sws_guard = self.sws_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = sws_guard.take()
                && !cached.ctx.is_null() {
                    sws_freeContext(cached.ctx);
                }

            // Free context struct itself
            let mut ffmpeg = self.ffmpeg.lock().unwrap_or_else(|e| e.into_inner());
            if !ffmpeg.packet.is_null() {
                av_packet_free(&mut ffmpeg.packet);
            }
            if !ffmpeg.audio_packet.is_null() {
                av_packet_free(&mut ffmpeg.audio_packet);
            }
            if !ffmpeg.frame.is_null() {
                av_frame_free(&mut ffmpeg.frame);
            }
            if !ffmpeg.codec_ctx.is_null() {
                avcodec_free_context(&mut ffmpeg.codec_ctx);
            }
            if !ffmpeg.audio_frame.is_null() {
                av_frame_free(&mut ffmpeg.audio_frame);
            }
            if !ffmpeg.audio_codec_ctx.is_null() {
                avcodec_free_context(&mut ffmpeg.audio_codec_ctx);
            }
            if !ffmpeg.swr_ctx.is_null() {
                swr_free(&mut ffmpeg.swr_ctx);
            }
            if !ffmpeg.format_ctx.is_null() {
                avformat_close_input(&mut ffmpeg.format_ctx);
            }
            if !ffmpeg.audio_format_ctx.is_null() {
                avformat_close_input(&mut ffmpeg.audio_format_ctx);
            }
        }
    }
}
