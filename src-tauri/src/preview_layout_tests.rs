use super::{fit_stage, slot_rect_to_source_uv, source_uv_to_slot_rect};

mod coord_tests {
    use super::{slot_rect_to_source_uv, source_uv_to_slot_rect};

    fn test_canvas() -> lumen_ir::Canvas {
        lumen_ir::Canvas {
            width: 1920,
            height: 1080,
            fps: 60,
            aspect: "16:9".into(),
            background: lumen_ir::Background {
                kind: lumen_ir::BackgroundKind::Gradient,
                angle_deg: 0,
                stops: vec!["#000".into(), "#000".into()],
            },
            padding_ratio: 0.06,
            corner_radius_px: 16.0,
            shadow_intensity: 0.0,
            framing_mode: None,
        }
    }

    #[test]
    fn inverts_padding_and_active_zoom() {
        let canvas = test_canvas();
        let mapped = slot_rect_to_source_uv(
            &canvas,
            16.0 / 9.0,
            "hidden",
            false,
            lumen_ir::ViewportCrop::IDENTITY,
            [0.06, 0.06, 0.88, 0.88],
            false,
        );
        assert!(mapped[0].abs() < 1e-4 && mapped[1].abs() < 1e-4);
        assert!((mapped[2] - 1.0).abs() < 1e-4 && (mapped[3] - 1.0).abs() < 1e-4);

        let zoomed = slot_rect_to_source_uv(
            &canvas,
            16.0 / 9.0,
            "hidden",
            false,
            lumen_ir::ViewportCrop {
                center_x: 0.5,
                center_y: 0.5,
                scale_x: 2.0,
                scale_y: 2.0,
            },
            [0.06, 0.06, 0.88, 0.88],
            false,
        );
        assert!((zoomed[0] - 0.25).abs() < 1e-4 && (zoomed[2] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn roundtrips_box_and_arrow_across_zooms_and_aspects() {
        let landscape = test_canvas();
        let portrait = lumen_ir::Canvas {
            width: 1080,
            height: 1920,
            aspect: "9:16".into(),
            framing_mode: Some(lumen_ir::FramingMode::SmartCrop),
            ..landscape.clone()
        };
        let square = lumen_ir::Canvas {
            width: 1080,
            height: 1080,
            aspect: "1:1".into(),
            framing_mode: Some(lumen_ir::FramingMode::SmartCrop),
            ..landscape.clone()
        };
        let cases = [
            (
                "16:9 zoomed",
                &landscape,
                "pip_auto_avoid",
                true,
                lumen_ir::EvaluatedZoom {
                    center_x: 0.45,
                    center_y: 0.52,
                    scale: 2.0,
                },
                [0.25, 0.30, 0.28, 0.22],
                false,
            ),
            (
                "16:9 zoomed arrow",
                &landscape,
                "hidden",
                false,
                lumen_ir::EvaluatedZoom {
                    center_x: 0.5,
                    center_y: 0.5,
                    scale: 1.5,
                },
                [0.20, 0.30, 0.72, 0.65],
                true,
            ),
            (
                "9:16 smart_crop box",
                &portrait,
                "hidden",
                false,
                lumen_ir::EvaluatedZoom {
                    center_x: 0.38,
                    center_y: 0.52,
                    scale: 1.25,
                },
                [0.20, 0.24, 0.42, 0.36],
                false,
            ),
            (
                "9:16 smart_crop arrow",
                &portrait,
                "hidden",
                false,
                lumen_ir::EvaluatedZoom {
                    center_x: 0.62,
                    center_y: 0.48,
                    scale: 1.4,
                },
                [0.18, 0.22, 0.78, 0.76],
                true,
            ),
            (
                "9:16 split_top box",
                &portrait,
                "split_top",
                true,
                lumen_ir::EvaluatedZoom {
                    center_x: 0.52,
                    center_y: 0.50,
                    scale: 1.2,
                },
                [0.18, 0.44, 0.52, 0.34],
                false,
            ),
            (
                "9:16 split_top arrow",
                &portrait,
                "split_top",
                true,
                lumen_ir::EvaluatedZoom {
                    center_x: 0.48,
                    center_y: 0.50,
                    scale: 1.35,
                },
                [0.16, 0.48, 0.80, 0.86],
                true,
            ),
            (
                "1:1 smart_crop box",
                &square,
                "pip_auto_avoid",
                true,
                lumen_ir::EvaluatedZoom {
                    center_x: 0.44,
                    center_y: 0.54,
                    scale: 1.3,
                },
                [0.20, 0.22, 0.45, 0.40],
                false,
            ),
            (
                "1:1 smart_crop arrow",
                &square,
                "pip_auto_avoid",
                true,
                lumen_ir::EvaluatedZoom {
                    center_x: 0.55,
                    center_y: 0.46,
                    scale: 1.6,
                },
                [0.20, 0.26, 0.76, 0.74],
                true,
            ),
        ];
        for (label, canvas, camera_layout, has_camera, zoom, slot_rect, is_arrow) in cases {
            let stage =
                lumen_ir::resolve_stage_layout(canvas, 16.0 / 9.0, camera_layout, has_camera);
            let viewport =
                lumen_ir::ViewportCrop::from_zoom_and_layout(zoom, canvas, 16.0 / 9.0, &stage);
            let src = slot_rect_to_source_uv(
                canvas,
                16.0 / 9.0,
                camera_layout,
                has_camera,
                viewport,
                slot_rect,
                is_arrow,
            );
            let back = source_uv_to_slot_rect(
                canvas,
                16.0 / 9.0,
                camera_layout,
                has_camera,
                viewport,
                src,
                is_arrow,
            );
            for i in 0..4 {
                assert!(
                    (back[i] - slot_rect[i]).abs() < 1e-4,
                    "{label} roundtrip mismatch idx={i}: got={} expected={}",
                    back[i],
                    slot_rect[i]
                );
            }
        }

        // Verify split_top top card edge (v = 0.35) aligns to the top edge of the source crop.
        let stage = lumen_ir::resolve_stage_layout(&portrait, 16.0 / 9.0, "split_top", true);
        let vp = lumen_ir::ViewportCrop::from_zoom_and_layout(
            lumen_ir::EvaluatedZoom::IDENTITY,
            &portrait,
            16.0 / 9.0,
            &stage,
        );
        let top_edge = slot_rect_to_source_uv(
            &portrait,
            16.0 / 9.0,
            "split_top",
            true,
            vp,
            [0.5, 0.35, 0.1, 0.1],
            false,
        );
        assert!(
            top_edge[1].abs() < 1e-4,
            "split_top v=0.35 should map to source top edge 0.0, got {}",
            top_edge[1]
        );
    }
}

mod golden {
    use super::fit_stage;

    /// Independent truth source: spike `App.tsx::fit()` semantics
    /// (`w = min(stage_w - margin, (stage_h - margin) * aspect)`, then
    /// `h = w / aspect`, both `Math.floor`d, clamped to minimums) with the
    /// hand-computed values below.
    const ASPECT_16_9: f64 = 16.0 / 9.0;

    #[test]
    fn wide_stage_height_bounds_the_fit() {
        // avail (1248, 788): w = min(1248, 788 × 16/9 = 1400.89) = 1248 → h = 702
        assert_eq!(
            fit_stage(1280.0, 820.0, ASPECT_16_9, 32.0, 160.0, 90.0),
            (1248.0, 702.0)
        );
    }

    #[test]
    fn narrow_stage_width_bounds_the_fit() {
        // avail (568, 788): w = 568 → h = 568 × 9/16 = 319.5 → floor 319
        assert_eq!(
            fit_stage(600.0, 820.0, ASPECT_16_9, 32.0, 160.0, 90.0),
            (568.0, 319.0)
        );
    }

    #[test]
    fn tiny_stage_clamps_to_minimums() {
        // avail (138, 68) → fit w = 120.89 < min 160 → clamp (160, 90)
        assert_eq!(
            fit_stage(170.0, 100.0, ASPECT_16_9, 32.0, 160.0, 90.0),
            (160.0, 90.0)
        );
    }

    #[test]
    fn exact_fit_has_no_letterbox() {
        // 4:3 stage exactly fitting a 4:3 stage with no margin.
        assert_eq!(
            fit_stage(1000.0, 750.0, 4.0 / 3.0, 0.0, 0.0, 0.0),
            (1000.0, 750.0)
        );
    }

    #[test]
    fn degenerate_stage_still_meets_minimums() {
        assert_eq!(
            fit_stage(50.0, 50.0, ASPECT_16_9, 32.0, 160.0, 90.0),
            (160.0, 90.0)
        );
    }
}
