fn main() {
    println!("cargo:rerun-if-changed=src/mac_capture_common.h");
    println!("cargo:rerun-if-changed=src/mac_sck_audio.h");
    println!("cargo:rerun-if-changed=src/mac_sck_filter.h");
    println!("cargo:rerun-if-changed=src/mac_sck_bridge.m");
    println!("cargo:rerun-if-changed=src/mac_sck_sources.m");
    println!("cargo:rerun-if-changed=src/mac_vision_bridge.m");
    println!("cargo:rerun-if-changed=src/mac_mouse_bridge.m");
    println!("cargo:rerun-if-changed=src/mac_display_bridge.h");
    println!("cargo:rerun-if-changed=src/mac_display_bridge.m");
    println!("cargo:rerun-if-changed=src/mac_ax_bridge.m");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new()
            .file("src/mac_sck_bridge.m")
            .file("src/mac_sck_sources.m")
            .file("src/mac_vision_bridge.m")
            .file("src/mac_mouse_bridge.m")
            .file("src/mac_display_bridge.m")
            .file("src/mac_ax_bridge.m")
            .flag("-fobjc-arc")
            .flag("-Wno-deprecated-declarations")
            .compile("lumen_mac_capture_bridge");

        for fw in [
            "AppKit",
            "ApplicationServices",
            "CoreGraphics",
            "CoreMedia",
            "CoreText",
            "CoreVideo",
            "Foundation",
            "ScreenCaptureKit",
            "Vision",
        ] {
            println!("cargo:rustc-link-lib=framework={fw}");
        }
    }
}
