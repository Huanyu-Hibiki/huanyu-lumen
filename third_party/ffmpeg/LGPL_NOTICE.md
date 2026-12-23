# FFmpeg Strict-LGPL Dynamic Linking Notice

`huanyu-lumen` itself is licensed under **AGPL-3.0-only** (see `LICENSE`), and all Rust/frontend dependencies obey the permissive allowlist enforced by `cargo deny check` (ADR-0005 / ADR-0009).

FFmpeg is **not** statically linked into `huanyu-lumen` and is **not** bundled by default in Windows source builds. When an external FFmpeg binary is used (for optional strict-LGPL concat remuxing or palette-optimized GIF export), the following policy strictly applies:

## 1. Binary Resolution & Replaceability (LGPL-3.0 §4(d))

Users may supply or replace the dynamic FFmpeg executable at any time without rebuilding `huanyu-lumen`:

1. Set the environment variable `LUMEN_FFMPEG_BIN` to the full path of your LGPL-compiled `ffmpeg` executable; **or**
2. Place your dynamic LGPL build under `third_party/ffmpeg/bin/ffmpeg.exe` (Windows) / `third_party/ffmpeg/bin/ffmpeg` (macOS); **or**
3. Provide an LGPL-compiled `ffmpeg` on `PATH`.

## 2. Hard LGPL Compliance Gates

Every FFmpeg build used with `huanyu-lumen` MUST be configured strictly under LGPL (no GPL/nonfree components):

- Forbidden enabled flags / encoders: `--enable-gpl`, `--enable-nonfree`, `libx264`, `libx265`.
- Negative flags (e.g., `--disable-gpl`, `--disable-nonfree`, `--disable-libx264`, `--disable-libx265`) are allowed.
- **CI Gate**: When bundling FFmpeg, commit `ffmpeg -buildconf` output to `third_party/ffmpeg/buildconf.txt`; `cargo xtask check-guardrails` enforces rule `ffmpeg-lgpl-only`.
- **Runtime Gate**: `LgplFfmpegRemuxer` and `LgplFfmpegGifExporter` execute `<ffmpeg> -buildconf` and validate it via `verify_lgpl_buildconf` before running any operation. Any GPL/nonfree build is rejected immediately.

## 3. Native OS Codec Default

Video encoding and MP4 muxing/remuxing on Windows default to native **Windows Media Foundation** (`H.264` hardware/software MFT + `AAC-LC` MFT + compressed stream-copy remux). FFmpeg is required only for optional palette-optimized GIF export or explicit external stream-copy remuxing.
