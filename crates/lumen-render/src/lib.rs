//! `lumen-render` — unified wgpu WGSL [`FrameComposer`] + [`SurfaceHost`] seam.
//!
//! Architecture §4 seam table: one shader graph serves both live preview
//! surfaces (Windows host: M1-1 slice 3; macOS `CAMetalLayer`: M3+) and
//! offscreen export / golden-image regression ([`OffscreenHeadlessHost`]),
//! so that 预览 ≡ 导出 (§6.2). All dependencies point towards `lumen-ir`;
//! OS windowing stays in the host adapters, never in the composer.

mod composer;
mod host_offscreen;

pub use composer::FrameComposer;
pub use host_offscreen::OffscreenHeadlessHost;

use lumen_ir::Canvas;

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
    #[error("not supported by this host: {0}")]
    Unsupported(String),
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

    /// Compose one frame from `canvas` state onto this host's target
    /// through the shared [`FrameComposer`] shader graph.
    fn render_frame(
        &mut self,
        composer: &mut FrameComposer,
        canvas: &Canvas,
    ) -> Result<(), RenderError>;

    /// Tightly packed RGBA8 (sRGB-encoded) snapshot of the last composed frame.
    /// Live preview hosts may reject this; offscreen hosts must implement it.
    fn readback_rgba(&mut self) -> Result<Vec<u8>, RenderError>;
}
