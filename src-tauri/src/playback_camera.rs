//! Optional live camera frame & AI portrait matte cache for `render_loop`.

use std::path::PathBuf;

use lumen_media::{
    AlphaMatte, DecodedFrame, FrameDecoder, PortraitMatteSeam, open_decoder, open_default_matting,
};

#[derive(Default)]
pub(crate) struct LiveCameraState {
    bound_generation: u64,
    camera_path: Option<PathBuf>,
    decoder: Option<Box<dyn FrameDecoder>>,
    last_frame: Option<DecodedFrame>,
    matte_engine: Option<Box<dyn PortraitMatteSeam>>,
    last_matte_pts: Option<i64>,
    last_matte: Option<AlphaMatte>,
}

impl LiveCameraState {
    pub(crate) fn sync_project(&mut self, generation: u64, path: Option<PathBuf>) {
        if self.bound_generation == generation && self.camera_path == path {
            return;
        }
        self.bound_generation = generation;
        self.camera_path = path.clone();
        self.decoder = path.and_then(|p| p.is_file().then(|| open_decoder(&p).ok()).flatten());
        self.last_frame = None;
        self.last_matte_pts = None;
        self.last_matte = None;
    }

    pub(crate) fn sample(
        &mut self,
        source_us: i64,
        cutout: bool,
    ) -> (Option<&DecodedFrame>, Option<&AlphaMatte>) {
        let Some(dec) = self.decoder.as_mut() else {
            return (None, None);
        };
        let need_seek = match &self.last_frame {
            None => true,
            Some(prev) => source_us < prev.pts_us - 20_000 || source_us - prev.pts_us > 1_500_000,
        };
        if need_seek {
            if let Ok(frame) = dec.seek_and_read(source_us) {
                self.last_frame = Some(frame);
            }
        }
        while let Some(prev) = &self.last_frame {
            if prev.pts_us >= source_us - 20_000 {
                break;
            }
            match dec.read_sequential() {
                Ok(Some(next)) => self.last_frame = Some(next),
                _ => break,
            }
        }
        let Some(frame) = self.last_frame.as_ref() else {
            return (None, None);
        };
        if cutout {
            if self.last_matte_pts != Some(frame.pts_us) || self.last_matte.is_none() {
                let eng = self.matte_engine.get_or_insert_with(open_default_matting);
                self.last_matte = eng.compute_matte(frame).ok();
                self.last_matte_pts = Some(frame.pts_us);
            }
            (Some(frame), self.last_matte.as_ref())
        } else {
            (Some(frame), None)
        }
    }
}

pub(crate) fn placeholder_canvas() -> lumen_ir::Canvas {
    lumen_ir::Canvas {
        width: 1920,
        height: 1080,
        fps: 60,
        aspect: "16:9".into(),
        background: lumen_ir::Background {
            kind: lumen_ir::BackgroundKind::Gradient,
            angle_deg: 135,
            stops: vec!["#131b2e".into(), "#090d17".into()],
        },
        padding_ratio: 0.06,
        corner_radius_px: 16.0,
        shadow_intensity: 0.35,
    }
}
