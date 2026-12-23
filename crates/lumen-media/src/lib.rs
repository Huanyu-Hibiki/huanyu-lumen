//! `lumen-media` — media engine for `huanyu-lumen`.
//!
//! Decision T1 / T5: hardware codecs go through OS frameworks only (Media Foundation on
//! Windows, VideoToolbox on macOS); no GPL codecs. This crate owns the [`VideoEncoder`]
//! seam, the [`FrameDecoder`] + [`PlaybackEngine`] playback core (P0), the
//! [`AudioClock`] master playback clock, the SSIM export gate metric, and the
//! colour math the GPU composer expects (NV12, BT.709 limited range).

pub mod audio;
pub mod audio_capture;
mod audio_wav;
pub mod camera;
pub mod color;
pub mod decoder;
pub mod encoder;
pub mod engine;
pub mod engine_worker;
pub mod gif_export;
pub mod matting;
#[cfg(windows)]
pub mod mf;
#[cfg(windows)]
pub mod mf_audio;
pub mod remux;
pub mod ssim;
pub mod wav;

pub use audio::{AudioClock, AudioError};
pub use audio_capture::{
    AudioCaptureError, AudioCaptureReport, AudioTrackKind, CAPTURE_SAMPLE_RATE, LinearResampler,
    WasapiAudioCapture, WavStreamWriter, WavWriteSummary, repair_wav_header,
};
pub use camera::{
    CameraDeviceInfo, CameraError, CameraFrame, CameraInfo, CameraSource, SyntheticCameraSource,
};
#[cfg(windows)]
pub use camera::{MfCameraSource, list_cameras};
pub use decoder::{DecodedFrame, DecoderError, DecoderInfo, FrameDecoder, open_decoder};
pub use encoder::{EncoderConfig, EncoderError, NullEncoder, VideoEncoder};
pub use engine::{
    CACHE_FRAMES, EngineError, EngineStats, FrameHandle, PlaybackEngine, SeekOutcome,
};
pub use gif_export::{
    GifExportConfig, LgplFfmpegGifExporter, build_palette_gif_args, resolve_lgpl_ffmpeg_binary,
};
#[cfg(windows)]
pub use matting::WinMlDirectMlMatting;
pub use matting::{
    AlphaMatte, FallbackOvalMatting, MattingError, PortraitMatteSeam, default_matting_model_path,
    nv12_to_nchw_rgb, open_default_matting,
};
#[cfg(windows)]
pub use mf::{WinMfEncoder, mp4_duration_seconds, mp4_top_level_boxes};
#[cfg(windows)]
pub use mf_audio::{AudioEncoderConfig, mp4_has_audio_track};
#[cfg(windows)]
pub use remux::MfStreamCopyRemuxer;
pub use remux::{LgplFfmpegRemuxer, Mp4Remuxer, RemuxError, RemuxReport, verify_lgpl_buildconf};
pub use ssim::{SsimError, ssim};
pub use wav::{PcmMono, WavError, parse_pcm_mono};
