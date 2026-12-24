fn main() {
    println!("cargo:rerun-if-changed=src/mac_vt_common.h");
    println!("cargo:rerun-if-changed=src/mac_vt_encoder_bridge.m");
    println!("cargo:rerun-if-changed=src/mac_vt_decode_bridge.m");
    println!("cargo:rerun-if-changed=src/mac_avf_remux_bridge.m");
    println!("cargo:rerun-if-changed=src/mac_camera_bridge.m");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new()
            .file("src/mac_vt_encoder_bridge.m")
            .file("src/mac_vt_decode_bridge.m")
            .file("src/mac_avf_remux_bridge.m")
            .file("src/mac_camera_bridge.m")
            .flag("-fobjc-arc")
            .flag("-Wno-deprecated-declarations")
            .compile("lumen_mac_vt_bridge");

        for fw in [
            "AVFoundation",
            "AudioToolbox",
            "CoreMedia",
            "CoreVideo",
            "Foundation",
            "VideoToolbox",
        ] {
            println!("cargo:rustc-link-lib=framework={fw}");
        }
    }
}
