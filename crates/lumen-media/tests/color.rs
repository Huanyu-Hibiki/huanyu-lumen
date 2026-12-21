//! RGB → NV12 colour conversion. Expected values are BT.709 limited-range literals
//! (Rec. ITU-R BT.709-6 table): black Y=16, white Y=235, red Y=63 Cb=102 Cr=240.

use lumen_media::color::rgb_to_nv12;

fn frame(width: usize, height: usize, rgb: [u8; 3]) -> Vec<u8> {
    rgb.iter()
        .copied()
        .cycle()
        .take(width * height * 3)
        .collect()
}

fn nv12(width: usize, height: usize, rgb: [u8; 3]) -> (u8, u8, u8) {
    let out = rgb_to_nv12(&frame(width, height, rgb), width, height);
    assert_eq!(
        out.len(),
        width * height * 3 / 2,
        "Y plane + half-size interleaved UV plane"
    );
    (out[0], out[width * height], out[width * height + 1])
}

#[test]
fn bt709_limited_range_reference_colours() {
    assert_eq!(nv12(2, 2, [0, 0, 0]), (16, 128, 128), "black");
    assert_eq!(nv12(2, 2, [255, 255, 255]), (235, 128, 128), "white");
    assert_eq!(nv12(2, 2, [255, 0, 0]), (63, 102, 240), "red");
    assert_eq!(nv12(2, 2, [0, 255, 0]), (173, 42, 26), "green");
    assert_eq!(nv12(2, 2, [0, 0, 255]), (32, 240, 118), "blue");
}

#[test]
fn chroma_is_the_average_of_each_2x2_block() {
    // Top row red, bottom row white: luma differs per row, chroma is the block average.
    let rgb: Vec<u8> = [[255u8, 0, 0], [255, 0, 0], [255, 255, 255], [255, 255, 255]]
        .iter()
        .flatten()
        .copied()
        .collect();
    let out = rgb_to_nv12(&rgb, 2, 2);
    assert_eq!(&out[0..4], &[63, 63, 235, 235]);
    // Cb = (102 + 128) / 2 = 115, Cr = (240 + 128) / 2 = 184.
    assert_eq!(&out[4..6], &[115, 184]);
}

#[test]
fn odd_dimensions_or_wrong_buffer_are_rejected() {
    assert!(std::panic::catch_unwind(|| rgb_to_nv12(&[0; 12], 3, 2)).is_err());
    assert!(std::panic::catch_unwind(|| rgb_to_nv12(&[0; 11], 2, 2)).is_err());
}
