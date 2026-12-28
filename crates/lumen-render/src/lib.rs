//! `lumen-render` — unified wgpu WGSL [`FrameComposer`] + [`SurfaceHost`] seam.
//!
//! Architecture §4 seam table: one shader graph serves both live preview
//! surfaces (Windows host: M1-1 slice 3; macOS `CAMetalLayer`: M3+) and
//! offscreen export / golden-image regression ([`OffscreenHeadlessHost`]),
//! so that 预览 ≡ 导出 (§6.2). All dependencies point towards `lumen-ir`;
//! OS windowing stays in the host adapters, never in the composer.

mod color;
pub(crate) mod composer;
mod export_nv12;
#[cfg(target_os = "macos")]
mod host_macos;
#[cfg(target_os = "macos")]
mod host_macos_observer;
#[cfg(target_os = "macos")]
mod host_macos_rect;
#[cfg(target_os = "macos")]
mod host_macos_slot;
mod host_offscreen;
#[cfg(windows)]
mod host_windows;
mod subtitle;
mod subtitle_draw;
mod uniforms;
mod zero_copy_dx12;

pub use composer::FrameComposer;
pub use export_nv12::OffscreenNv12Pipeline;
#[cfg(target_os = "macos")]
pub use host_macos::{
    MacMetalSurfaceHost, MacPreviewSlotHandle, dom_slot_to_appkit_rect, place_mac_slot_on_main,
    reapply_mac_slot_on_main, set_mac_slot_hidden_on_main,
};
pub use host_offscreen::OffscreenHeadlessHost;
#[cfg(windows)]
pub use host_windows::{WinPreviewSurfaceHost, place_child_slot, set_child_slot_visible};
pub use zero_copy_dx12::SharedNv12Textures;

pub use lumen_ir::{
    AnnotationKind, Canvas, CursorStyle, EvaluatedSubtitle, PipCorner, PipLayout, TimeUs,
    ViewportCrop,
};

/// Active subtitle cue + spoken word index evaluated by `lumen-ir`.
pub type SubtitleOverlay = EvaluatedSubtitle;

/// Active Tier 2 annotation overlay evaluated by `lumen-ir` (§6.2 pass 5).
pub type AnnotationOverlay = lumen_ir::EvaluatedAnnotation;

#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("no compatible GPU adapter found")]
    NoGpuAdapter,
    #[error("failed to request GPU device: {0}")]
    DeviceRequest(String),
    #[error("GPU operation failed: {0}")]
    Gpu(String),
    #[error("invalid background: {0}")]
    InvalidBackground(String),
    #[error("invalid video frame: {0}")]
    InvalidVideo(String),
    #[error("window operation failed: {0}")]
    Window(String),
    #[error("not supported by this host: {0}")]
    Unsupported(String),
}

/// One decoded NV12 frame ready for GPU upload (§6.2: Y plane `R8Unorm` +
/// interleaved UV plane `Rg8Unorm`, half resolution). Strides exist because
/// both CPU decoders and this crate's uploads must honour 256-byte row
/// alignment; rows may be padded beyond `width`.
pub struct Nv12Frame<'a> {
    /// Luma plane width in texels.
    pub width: u32,
    /// Luma plane height in texels (chroma planes are width/2 × height/2).
    pub height: u32,
    /// Luma plane bytes, row stride `y_stride` (≥ width, multiple of 256).
    pub y: &'a [u8],
    pub y_stride: u32,
    /// Interleaved Cb,Cr plane bytes, row stride `uv_stride` (multiple of 256).
    pub uv: &'a [u8],
    pub uv_stride: u32,
}

/// Resolved spring-camera state fed to the composer for this frame
/// (§6.2 pass 2). Playback-time smoothing towards the IR Zoom Cue is the
/// caller's job; the composer consumes already-resolved values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomState {
    pub center_x: f32,
    pub center_y: f32,
    pub scale: f32,
}

impl Default for ZoomState {
    fn default() -> Self {
        Self {
            center_x: 0.5,
            center_y: 0.5,
            scale: 1.0,
        }
    }
}

/// 8-bit single-channel alpha matte for webcam AI cutout (§6.2 pass 4).
pub struct AlphaMatteFrame<'a> {
    pub width: u32,
    pub height: u32,
    pub alpha: &'a [u8],
}

/// Everything one composed frame needs (§6.2 pass sequence inputs).
pub struct FrameInput<'a> {
    pub canvas: &'a Canvas,
    /// `None` composes the stage background only (no decoded frame yet).
    pub video: Option<Nv12Frame<'a>>,
    pub zoom: ZoomState,
    /// Optional explicit reframed viewport crop (overrides `zoom` derivation when set).
    pub viewport: Option<ViewportCrop>,
    /// Composited cursor (§6.2 pass 3); drawn on top of the card.
    pub cursor: Option<CursorOverlay>,
    /// Webcam PiP (§6.2 pass 4); corner resolved via `lumen-ir` avoidance.
    pub webcam: Option<WebcamOverlay>,
    /// Real camera NV12 frame; when `None`, draws placeholder colour.
    pub camera_video: Option<Nv12Frame<'a>>,
    /// Optional foreground alpha matte applied over `camera_video`.
    pub camera_matte: Option<AlphaMatteFrame<'a>>,
    /// Tier 2 local redaction / highlight / arrow annotations (§6.2 pass 5).
    pub annotations: &'a [AnnotationOverlay],
    /// Burned-in subtitle cue + active word highlight (§6.2 pass 6).
    pub subtitle: Option<SubtitleOverlay>,
}

/// Composited cursor overlay for one frame (§6.2 pass 3). `u`/`v` are
/// *source* UV coordinates; the composer maps them through the spring
/// camera into card space. Trajectory smoothing already happened upstream
/// (`CursorStyle.smoothing` is informational here).
pub struct CursorOverlay {
    pub u: f32,
    pub v: f32,
    pub style: CursorStyle,
    /// Click ripple progress 0→1; `None` = no recent click.
    pub ripple: Option<f32>,
}

/// Webcam PiP request for one frame (§6.2 pass 4). The composer resolves
/// the corner through `lumen-ir` `solve_webcam_corner` (hysteresis + scoring).
pub struct WebcamOverlay {
    pub preferred: PipCorner,
    /// How long the preferred corner has been obstructed (µs).
    pub dwell_us: TimeUs,
    pub layout: PipLayout,
    pub mirror: bool,
    pub circular: bool,
    pub split_top: bool,
}

/// Platform surface binding seam (§4): surface creation, resize sync and —
/// for offscreen hosts — pixel readback, hidden behind one contract.
///
/// Real adapters: [`OffscreenHeadlessHost`] (golden images / export),
/// Windows live preview host (M1-1 slice 3), `MacMetalSurfaceHost` (M3+).
pub trait SurfaceHost {
    /// Physical pixel size of the host target.
    fn size(&self) -> (u32, u32);

    fn resize(&mut self, width: u32, height: u32);

    /// Compose one frame from [`FrameInput`] onto this host's target
    /// through the shared [`FrameComposer`] shader graph.
    fn render_frame(
        &mut self,
        composer: &mut FrameComposer,
        input: &FrameInput,
    ) -> Result<(), RenderError>;

    /// Tightly packed RGBA8 (sRGB-encoded) snapshot of the last composed frame.
    /// Live preview hosts may reject this; offscreen hosts must implement it.
    fn readback_rgba(&mut self) -> Result<Vec<u8>, RenderError>;
}
