//! Portrait background cutout seam (`PortraitMatteSeam`, M4 slice ②).
//!
//! On Windows, [`WinMlDirectMlMatting`] runs local ONNX models through the
//! inbox `Windows.AI.MachineLearning` + DirectML runtime (zero new crates).
//! When no `.onnx` model is installed, [`FallbackOvalMatting`] provides a
//! deterministic soft oval matte so toggling `cutout` never crashes.

use std::path::PathBuf;

use thiserror::Error;

use crate::decoder::DecodedFrame;

#[derive(Debug, Error)]
pub enum MattingError {
    #[error("matting model load: {0}")]
    ModelLoad(String),
    #[error("matting inference: {0}")]
    Inference(String),
    #[error("matting unsupported: {0}")]
    Unsupported(String),
}

/// 8-bit single-channel foreground alpha matte (`alpha.len() == width * height`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlphaMatte {
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
}

/// Platform portrait-segmentation seam.
pub trait PortraitMatteSeam: Send + Sync {
    fn backend_id(&self) -> &'static str;
    fn compute_matte(&self, nv12: &DecodedFrame) -> Result<AlphaMatte, MattingError>;
}

/// Default local model path (`LUMEN_MATTING_MODEL` or `%LOCALAPPDATA%/huanyu-lumen/models/portrait_matting.onnx`).
pub fn default_matting_model_path() -> PathBuf {
    if let Ok(p) = std::env::var("LUMEN_MATTING_MODEL")
        && !p.trim().is_empty()
    {
        return PathBuf::from(p);
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA")
        && !local.trim().is_empty()
    {
        return PathBuf::from(local)
            .join("huanyu-lumen")
            .join("models")
            .join("portrait_matting.onnx");
    }
    PathBuf::from("portrait_matting.onnx")
}

/// Samples an NV12 frame into a `[1, 3, dst_h, dst_w]` NCHW float32 RGB tensor (`0.0..=1.0`).
pub fn nv12_to_nchw_rgb(frame: &DecodedFrame, dst_w: u32, dst_h: u32) -> Vec<f32> {
    let dw = dst_w.max(1) as usize;
    let dh = dst_h.max(1) as usize;
    let plane = dw * dh;
    let mut out = vec![0.0_f32; plane * 3];
    if frame.width == 0 || frame.height == 0 {
        return out;
    }
    let sw = frame.width as usize;
    let sh = frame.height as usize;
    let ys = frame.y_stride as usize;
    let uvs = frame.uv_stride as usize;
    for dy in 0..dh {
        let sy = (dy * sh / dh).min(sh.saturating_sub(1));
        for dx in 0..dw {
            let sx = (dx * sw / dw).min(sw.saturating_sub(1));
            let y_raw = frame.y.get(sy * ys + sx).copied().unwrap_or(16);
            let uv_idx = (sy / 2) * uvs + (sx / 2) * 2;
            let cb_raw = frame.uv.get(uv_idx).copied().unwrap_or(128);
            let cr_raw = frame.uv.get(uv_idx + 1).copied().unwrap_or(128);

            let y = (f32::from(y_raw) - 16.0) / 219.0;
            let cb = (f32::from(cb_raw) - 128.0) / 224.0;
            let cr = (f32::from(cr_raw) - 128.0) / 224.0;
            let r = (y + 1.5748 * cr).clamp(0.0, 1.0);
            let g = (y - 0.1873 * cb - 0.4681 * cr).clamp(0.0, 1.0);
            let b = (y + 1.8556 * cb).clamp(0.0, 1.0);
            let idx = dy * dw + dx;
            out[idx] = r;
            out[plane + idx] = g;
            out[plane * 2 + idx] = b;
        }
    }
    out
}

/// Deterministic soft oval portrait matte used when no ONNX model is installed.
#[derive(Debug, Default, Clone, Copy)]
pub struct FallbackOvalMatting;

impl PortraitMatteSeam for FallbackOvalMatting {
    fn backend_id(&self) -> &'static str {
        "fallback-oval"
    }

    fn compute_matte(&self, nv12: &DecodedFrame) -> Result<AlphaMatte, MattingError> {
        let w = 64_u32.min(nv12.width.max(1));
        let h = 64_u32.min(nv12.height.max(1));
        let mut alpha = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            let ny = ((y as f32 + 0.5) / h as f32 - 0.48) / 0.46;
            for x in 0..w {
                let nx = ((x as f32 + 0.5) / w as f32 - 0.50) / 0.40;
                let r = (nx * nx + ny * ny).sqrt();
                let t = ((1.05 - r) / 0.25).clamp(0.0, 1.0);
                let smooth = t * t * (3.0 - 2.0 * t);
                alpha.push((smooth * 255.0).round() as u8);
            }
        }
        Ok(AlphaMatte {
            width: w,
            height: h,
            alpha,
        })
    }
}

#[cfg(windows)]
mod winml {
    use std::path::Path;
    use std::sync::Mutex;

    use windows::AI::MachineLearning::{
        LearningModel, LearningModelBinding, LearningModelDevice, LearningModelDeviceKind,
        LearningModelSession, TensorFeatureDescriptor, TensorFloat,
    };
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
    use windows::core::{HSTRING, Interface};

    use super::{AlphaMatte, MattingError, PortraitMatteSeam, nv12_to_nchw_rgb};
    use crate::decoder::DecodedFrame;

    // SAFETY: WinML sessions are free-threaded agile WinRT objects initialized
    // under MTA; all evaluations are serialized by the outer `Mutex`.
    struct SessionBox(LearningModelSession);
    unsafe impl Send for SessionBox {}

    pub struct WinMlDirectMlMatting {
        session: Mutex<SessionBox>,
        input_name: HSTRING,
        output_name: HSTRING,
        width: u32,
        height: u32,
        backend: &'static str,
    }

    fn ensure_winrt_mta() -> Result<(), MattingError> {
        // SAFETY: per-thread WinRT init; RPC_E_CHANGED_MODE means already initialized.
        let res = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        match res {
            Ok(()) => Ok(()),
            Err(e) if e.code() == RPC_E_CHANGED_MODE => Ok(()),
            Err(e) => Err(MattingError::ModelLoad(format!("RoInitialize: {e}"))),
        }
    }

    impl WinMlDirectMlMatting {
        pub fn load(model_path: &Path) -> Result<Self, MattingError> {
            ensure_winrt_mta()?;
            let path_h = HSTRING::from(model_path.as_os_str());
            let model = LearningModel::LoadFromFilePath(&path_h)
                .map_err(|e| MattingError::ModelLoad(format!("LoadFromFilePath: {e}")))?;
            let (device, backend) = match LearningModelDevice::Create(
                LearningModelDeviceKind::DirectXHighPerformance,
            ) {
                Ok(d) => (d, "winml-directml"),
                Err(_) => (
                    LearningModelDevice::Create(LearningModelDeviceKind::Default)
                        .map_err(|e| MattingError::ModelLoad(format!("device: {e}")))?,
                    "winml-default",
                ),
            };
            let inputs = model
                .InputFeatures()
                .map_err(|e| MattingError::ModelLoad(format!("InputFeatures: {e}")))?;
            let outputs = model
                .OutputFeatures()
                .map_err(|e| MattingError::ModelLoad(format!("OutputFeatures: {e}")))?;
            if inputs.Size().unwrap_or(0) == 0 || outputs.Size().unwrap_or(0) == 0 {
                return Err(MattingError::ModelLoad(
                    "ONNX model must expose >= 1 input and >= 1 output".into(),
                ));
            }
            let in_desc = inputs
                .GetAt(0)
                .map_err(|e| MattingError::ModelLoad(format!("InputFeatures[0]: {e}")))?;
            let out_desc = outputs
                .GetAt(0)
                .map_err(|e| MattingError::ModelLoad(format!("OutputFeatures[0]: {e}")))?;
            let input_name = in_desc
                .Name()
                .map_err(|e| MattingError::ModelLoad(format!("input Name: {e}")))?;
            let output_name = out_desc
                .Name()
                .map_err(|e| MattingError::ModelLoad(format!("output Name: {e}")))?;

            let (mut width, mut height) = (256_u32, 256_u32);
            if let Ok(tensor_desc) = in_desc.cast::<TensorFeatureDescriptor>()
                && let Ok(shape) = tensor_desc.Shape()
                && shape.Size().unwrap_or(0) >= 4
            {
                let h = shape.GetAt(2).unwrap_or(-1);
                let w = shape.GetAt(3).unwrap_or(-1);
                if h > 0 && w > 0 {
                    height = h as u32;
                    width = w as u32;
                }
            }

            let session = LearningModelSession::CreateFromModelOnDevice(&model, &device)
                .map_err(|e| MattingError::ModelLoad(format!("CreateFromModelOnDevice: {e}")))?;
            Ok(Self {
                session: Mutex::new(SessionBox(session)),
                input_name,
                output_name,
                width,
                height,
                backend,
            })
        }
    }

    impl PortraitMatteSeam for WinMlDirectMlMatting {
        fn backend_id(&self) -> &'static str {
            self.backend
        }

        fn compute_matte(&self, nv12: &DecodedFrame) -> Result<AlphaMatte, MattingError> {
            ensure_winrt_mta()?;
            let nchw = nv12_to_nchw_rgb(nv12, self.width, self.height);
            let shape = [1_i64, 3, i64::from(self.height), i64::from(self.width)];
            let tensor = TensorFloat::CreateFromShapeArrayAndDataArray(&shape, &nchw)
                .map_err(|e| MattingError::Inference(format!("TensorFloat: {e}")))?;

            let guard = self
                .session
                .lock()
                .map_err(|_| MattingError::Inference("session lock poisoned".into()))?;
            let binding = LearningModelBinding::CreateFromSession(&guard.0)
                .map_err(|e| MattingError::Inference(format!("CreateFromSession: {e}")))?;
            binding
                .Bind(&self.input_name, &tensor)
                .map_err(|e| MattingError::Inference(format!("Bind: {e}")))?;
            let result = guard
                .0
                .Evaluate(&binding, &HSTRING::new())
                .map_err(|e| MattingError::Inference(format!("Evaluate: {e}")))?;
            let outputs = result
                .Outputs()
                .map_err(|e| MattingError::Inference(format!("Outputs: {e}")))?;
            let raw = outputs
                .Lookup(&self.output_name)
                .map_err(|e| MattingError::Inference(format!("Lookup output: {e}")))?;
            let out_tensor: TensorFloat = raw
                .cast()
                .map_err(|e| MattingError::Inference(format!("cast TensorFloat: {e}")))?;
            let view = out_tensor
                .GetAsVectorView()
                .map_err(|e| MattingError::Inference(format!("GetAsVectorView: {e}")))?;
            let expected = (self.width * self.height) as usize;
            let count = (view.Size().unwrap_or(0) as usize).min(expected);
            let mut raw_floats = vec![0.0_f32; count];
            let copied = view.GetMany(0, &mut raw_floats).unwrap_or(0) as usize;
            let mut alpha = vec![0_u8; expected];
            for (slot, &v) in alpha.iter_mut().zip(raw_floats.iter().take(copied)) {
                *slot = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
            Ok(AlphaMatte {
                width: self.width,
                height: self.height,
                alpha,
            })
        }
    }
}

#[cfg(windows)]
pub use winml::WinMlDirectMlMatting;

/// Opens the local DirectML ONNX matting model if present, else falls back cleanly.
pub fn open_default_matting() -> Box<dyn PortraitMatteSeam> {
    #[cfg(windows)]
    {
        let path = default_matting_model_path();
        if path.is_file() {
            match WinMlDirectMlMatting::load(&path) {
                Ok(engine) => {
                    eprintln!(
                        "[lumen-media] loaded matting model {} ({})",
                        path.display(),
                        engine.backend_id()
                    );
                    return Box::new(engine);
                }
                Err(e) => eprintln!(
                    "[lumen-media] matting model {} failed ({e}), using oval fallback",
                    path.display()
                ),
            }
        }
    }
    Box::new(FallbackOvalMatting)
}
