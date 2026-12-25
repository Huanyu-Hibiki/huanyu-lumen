//! `lumen-media` — media engine for `huanyu-lumen`.
//!
//! Decision T1 / T5: hardware codecs go through OS frameworks only (Media Foundation on
//! Windows, VideoToolbox on macOS); no GPL codecs. This crate owns the [`VideoEncoder`]
//! seam, the [`FrameDecoder`] + [`PlaybackEngine`] playback core (P0), the
//! [`AudioClock`] master playback clock, the SSIM export gate metric, and the
//! colour math the GPU composer expects (NV12, BT.709 limited range).

pub mod audio;
pub mod audio_capture;
pub mod audio_mix;
mod audio_wav;
pub mod camera;
pub mod color;
pub mod decoder;
mod decoder_meta;
pub mod encoder;
pub mod engine;
pub mod engine_worker;
pub mod gif_export;
#[cfg(target_os = "macos")]
pub mod mac_camera;
#[cfg(target_os = "macos")]
pub mod mac_vt;
#[cfg(target_os = "macos")]
mod mac_vt_decode;
pub mod matting;
#[cfg(windows)]
pub mod mf;
#[cfg(windows)]
pub mod mf_audio;
pub mod mp4_inspect;
pub mod remux;
pub mod ssim;
pub mod wav;

pub use audio::{AudioClock, AudioError};
pub use audio_capture::{
    AudioCaptureError, AudioCaptureReport, AudioTrackKind, CAPTURE_SAMPLE_RATE, LinearResampler,
    WasapiAudioCapture, WavStreamWriter, WavWriteSummary, repair_wav_header,
};
pub use audio_mix::{AudioMixClip, mix_clips_mono, mono_f32_to_stereo_s16};
pub use camera::{
    CameraDeviceInfo, CameraError, CameraFrame, CameraInfo, CameraSource, SyntheticCameraSource,
};
#[cfg(windows)]
pub use camera::{MfCameraSource, list_cameras};
pub use decoder::{DecodedFrame, DecoderError, DecoderInfo, FrameDecoder, open_decoder};
pub use encoder::{
    AudioEncoderConfig, EncoderConfig, EncoderError, NullEncoder, VideoEncoder, open_video_encoder,
    open_video_encoder_for,
};
pub use engine::{
    CACHE_FRAMES, EngineError, EngineStats, FrameHandle, PlaybackEngine, SeekOutcome,
};
pub use gif_export::{
    GifExportConfig, LgplFfmpegGifExporter, build_palette_gif_args, resolve_lgpl_ffmpeg_binary,
};
#[cfg(target_os = "macos")]
pub use mac_camera::{AvfCameraSource, camera_authorization_status, list_cameras};
#[cfg(target_os = "macos")]
pub use mac_vt::{MacAvfRemuxer, MacVtDecoder, MacVtEncoder};
#[cfg(windows)]
pub use matting::WinMlDirectMlMatting;
pub use matting::{
    AlphaMatte, FallbackOvalMatting, MattingError, PortraitMatteSeam, default_matting_model_path,
    nv12_to_nchw_rgb, open_default_matting,
};
#[cfg(windows)]
pub use mf::WinMfEncoder;
pub use mp4_inspect::{
    mp4_duration_seconds, mp4_duration_seconds_file, mp4_duration_us, mp4_duration_us_file,
    mp4_has_audio_track, mp4_has_audio_track_file, mp4_top_level_boxes,
};
#[cfg(windows)]
pub use remux::MfStreamCopyRemuxer;
pub use remux::{
    LgplFfmpegRemuxer, Mp4Remuxer, RemuxError, RemuxReport, open_default_remuxer,
    verify_lgpl_buildconf,
};
pub use ssim::{SsimError, ssim};
pub use wav::{PcmMono, WavError, parse_pcm_mono};

/// Opens the platform's default hardware camera source at `device_index`.
pub fn open_camera(device_index: usize) -> Result<Box<dyn CameraSource>, CameraError> {
    #[cfg(windows)]
    {
        Ok(Box::new(MfCameraSource::open(device_index)?))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(AvfCameraSource::open(device_index)?))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = device_index;
        Err(CameraError::NoDevice)
    }
}
