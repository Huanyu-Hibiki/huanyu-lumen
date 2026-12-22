//! Stage geometry shared by the composer passes.

/// Aspect-fit card rect in UV space inside the padded stage box (§6.2 pass 2:
/// the card keeps the video aspect; 16:9-on-16:9 fills the padded box exactly).
pub(crate) fn card_rect_uv(
    target_w: u32,
    target_h: u32,
    padding_ratio: f32,
    video_aspect: f32,
) -> ([f32; 2], [f32; 2]) {
    let cw = target_w as f32;
    let ch = target_h as f32;
    let box_x = padding_ratio * cw;
    let box_y = padding_ratio * ch;
    let box_w = (1.0 - 2.0 * padding_ratio) * cw;
    let box_h = (1.0 - 2.0 * padding_ratio) * ch;
    let (w, h) = if video_aspect >= box_w / box_h {
        (box_w, box_w / video_aspect)
    } else {
        (box_h * video_aspect, box_h)
    };
    let x = box_x + (box_w - w) * 0.5;
    let y = box_y + (box_h - h) * 0.5;
    ([x / cw, y / ch], [w / cw, h / ch])
}
