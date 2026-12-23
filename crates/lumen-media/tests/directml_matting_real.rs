//! Real Windows ML + DirectML GPU test for `WinMlDirectMlMatting` (M4 slice ②).
//! Synthesizes a minimal spec-valid ONNX protobuf (`ReduceMean(axes=[1], keepdims=1)`
//! on `[1, 3, 16, 16]` float input → `[1, 1, 16, 16]` float output) and executes it.

#![cfg(windows)]

use lumen_media::{DecodedFrame, FallbackOvalMatting, PortraitMatteSeam, WinMlDirectMlMatting};

fn push_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(((v as u8) & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn push_tag(out: &mut Vec<u8>, field: u32, wire: u8) {
    push_varint(out, u64::from((field << 3) | u32::from(wire)));
}

fn push_varint_field(out: &mut Vec<u8>, field: u32, v: u64) {
    push_tag(out, field, 0);
    push_varint(out, v);
}

fn push_bytes_field(out: &mut Vec<u8>, field: u32, bytes: &[u8]) {
    push_tag(out, field, 2);
    push_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

fn push_str_field(out: &mut Vec<u8>, field: u32, s: &str) {
    push_bytes_field(out, field, s.as_bytes());
}

fn value_info_float_tensor(name: &str, dims: &[u64]) -> Vec<u8> {
    let mut shape = Vec::new();
    for &d in dims {
        let mut dim = Vec::new();
        push_varint_field(&mut dim, 1, d);
        push_bytes_field(&mut shape, 1, &dim);
    }
    let mut tensor_type = Vec::new();
    push_varint_field(&mut tensor_type, 1, 1); // FLOAT
    push_bytes_field(&mut tensor_type, 2, &shape);

    let mut type_proto = Vec::new();
    push_bytes_field(&mut type_proto, 1, &tensor_type);

    let mut vi = Vec::new();
    push_str_field(&mut vi, 1, name);
    push_bytes_field(&mut vi, 2, &type_proto);
    vi
}

fn build_reduce_mean_onnx() -> Vec<u8> {
    // AttributeProto: axes = [1] (INTS = 7)
    let mut axes_attr = Vec::new();
    push_str_field(&mut axes_attr, 1, "axes");
    push_varint_field(&mut axes_attr, 8, 1);
    push_varint_field(&mut axes_attr, 20, 7);

    // AttributeProto: keepdims = 1 (INT = 2)
    let mut keep_attr = Vec::new();
    push_str_field(&mut keep_attr, 1, "keepdims");
    push_varint_field(&mut keep_attr, 3, 1);
    push_varint_field(&mut keep_attr, 20, 2);

    let mut node = Vec::new();
    push_str_field(&mut node, 1, "input");
    push_str_field(&mut node, 2, "output");
    push_str_field(&mut node, 4, "ReduceMean");
    push_bytes_field(&mut node, 5, &axes_attr);
    push_bytes_field(&mut node, 5, &keep_attr);

    let mut graph = Vec::new();
    push_bytes_field(&mut graph, 1, &node);
    push_str_field(&mut graph, 2, "luma_matte");
    push_bytes_field(
        &mut graph,
        11,
        &value_info_float_tensor("input", &[1, 3, 16, 16]),
    );
    push_bytes_field(
        &mut graph,
        12,
        &value_info_float_tensor("output", &[1, 1, 16, 16]),
    );

    let mut opset = Vec::new();
    push_varint_field(&mut opset, 2, 13);

    let mut model = Vec::new();
    push_varint_field(&mut model, 1, 7); // ir_version = 7
    push_bytes_field(&mut model, 7, &graph);
    push_bytes_field(&mut model, 8, &opset);
    model
}

fn half_split_nv12(width: u32, height: u32) -> DecodedFrame {
    let mut y = vec![24_u8; (width * height) as usize];
    for row in 0..height {
        for col in 0..(width / 2) {
            y[(row * width + col) as usize] = 220;
        }
    }
    let uv = vec![128_u8; (width * (height / 2)) as usize];
    DecodedFrame {
        width,
        height,
        y,
        y_stride: width,
        uv,
        uv_stride: width,
        pts_us: 0,
    }
}

#[test]
fn directml_winml_evaluates_synthesized_onnx_model() {
    let dir = tempfile::tempdir().unwrap();
    let model_path = dir.path().join("reduce_mean.onnx");
    std::fs::write(&model_path, build_reduce_mean_onnx()).unwrap();

    let engine = match WinMlDirectMlMatting::load(&model_path) {
        Ok(engine) => engine,
        Err(err) if std::env::var("CI").is_ok() => {
            eprintln!("[skip] WinML DirectML unavailable on CI runner: {err}");
            return;
        }
        Err(err) => panic!("load WinML ONNX model: {err}"),
    };
    assert!(
        engine.backend_id().starts_with("winml-"),
        "unexpected backend: {}",
        engine.backend_id()
    );
    let matte = engine
        .compute_matte(&half_split_nv12(32, 32))
        .expect("evaluate ONNX matte");
    assert_eq!((matte.width, matte.height), (16, 16));

    let alpha = matte.alpha.as_slice();
    let left_avg: f32 = (0..16)
        .flat_map(|y| (0..8).map(move |x| f32::from(alpha[y * 16 + x])))
        .sum::<f32>()
        / (16.0 * 8.0);
    let right_avg: f32 = (0..16)
        .flat_map(|y| (8..16).map(move |x| f32::from(alpha[y * 16 + x])))
        .sum::<f32>()
        / (16.0 * 8.0);
    assert!(left_avg > 200.0, "left bright half matte avg={left_avg:.1}");
    assert!(right_avg < 40.0, "right dark half matte avg={right_avg:.1}");
}

#[test]
fn fallback_oval_matting_keeps_center_and_hides_corners() {
    let frame = half_split_nv12(128, 128);
    let matte = FallbackOvalMatting.compute_matte(&frame).unwrap();
    let center = matte.alpha[(matte.height / 2 * matte.width + matte.width / 2) as usize];
    let corner = matte.alpha[0];
    assert!(center > 220, "expected opaque center, got {center}");
    assert!(corner < 30, "expected transparent corner, got {corner}");
}
