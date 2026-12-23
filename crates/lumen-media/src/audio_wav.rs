//! Crash-safe streaming PCM16 WAV writer, header repair, and stateful linear
//! resampler (private helper module re-exported through [`crate::audio_capture`]).

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WavWriteSummary {
    pub path: PathBuf,
    pub sample_rate: u32,
    pub channels: u16,
    pub total_frames: u64,
    pub duration_us: i64,
}

fn write_wav_header(w: &mut impl Write, sr: u32, ch: u16, data_bytes: u32) -> std::io::Result<()> {
    let block_align = ch * 2;
    let byte_rate = sr * u32::from(block_align);
    w.write_all(b"RIFF")?;
    w.write_all(&36_u32.saturating_add(data_bytes).to_le_bytes())?;
    w.write_all(b"WAVEfmt ")?;
    w.write_all(&16_u32.to_le_bytes())?;
    w.write_all(&1_u16.to_le_bytes())?;
    w.write_all(&ch.to_le_bytes())?;
    w.write_all(&sr.to_le_bytes())?;
    w.write_all(&byte_rate.to_le_bytes())?;
    w.write_all(&block_align.to_le_bytes())?;
    w.write_all(&16_u16.to_le_bytes())?;
    w.write_all(b"data")?;
    w.write_all(&data_bytes.to_le_bytes())
}

fn patch_wav_sizes(file: &mut File, data_bytes: u64) -> std::io::Result<()> {
    let data_u32 = data_bytes.min(u32::MAX as u64 - 36) as u32;
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&(36 + data_u32).to_le_bytes())?;
    file.seek(SeekFrom::Start(40))?;
    file.write_all(&data_u32.to_le_bytes())?;
    file.seek(SeekFrom::End(0))?;
    file.sync_all()
}

/// Crash-safe streaming PCM16 RIFF/WAVE writer with periodic header patching.
pub struct WavStreamWriter {
    inner: BufWriter<File>,
    path: PathBuf,
    sample_rate: u32,
    channels: u16,
    data_bytes: u64,
}

impl WavStreamWriter {
    pub fn create(path: &Path, sample_rate: u32, channels: u16) -> std::io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let ch = channels.max(1);
        let file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .read(true)
            .open(path)?;
        let mut inner = BufWriter::new(file);
        write_wav_header(&mut inner, sample_rate, ch, 0)?;
        inner.flush()?;
        Ok(Self {
            inner,
            path: path.to_path_buf(),
            sample_rate,
            channels: ch,
            data_bytes: 0,
        })
    }

    pub fn write_i16(&mut self, samples: &[i16]) -> std::io::Result<()> {
        if samples.is_empty() {
            return Ok(());
        }
        #[cfg(target_endian = "little")]
        {
            // SAFETY: i16 slice memory on little-endian targets is already LE PCM bytes.
            let bytes = unsafe {
                std::slice::from_raw_parts(samples.as_ptr() as *const u8, samples.len() * 2)
            };
            self.inner.write_all(bytes)?;
        }
        #[cfg(not(target_endian = "little"))]
        for &s in samples {
            self.inner.write_all(&s.to_le_bytes())?;
        }
        self.data_bytes += (samples.len() * 2) as u64;
        Ok(())
    }

    pub fn flush_header(&mut self) -> std::io::Result<()> {
        self.inner.flush()?;
        patch_wav_sizes(self.inner.get_mut(), self.data_bytes)
    }

    pub fn finalize(mut self) -> std::io::Result<WavWriteSummary> {
        self.flush_header()?;
        let total_frames = self.data_bytes / (2 * u64::from(self.channels));
        let duration_us = (total_frames as i64 * 1_000_000) / i64::from(self.sample_rate.max(1));
        Ok(WavWriteSummary {
            path: self.path,
            sample_rate: self.sample_rate,
            channels: self.channels,
            total_frames,
            duration_us,
        })
    }
}

/// Repairs a WAV file left with unpatched RIFF/data sizes after a hard crash.
pub fn repair_wav_header(path: &Path) -> std::io::Result<Option<WavWriteSummary>> {
    if !path.exists() {
        return Ok(None);
    }
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let file_len = file.metadata()?.len();
    if file_len <= 44 {
        return Ok(None);
    }
    let mut hdr = [0_u8; 44];
    file.read_exact(&mut hdr)?;
    if &hdr[0..4] != b"RIFF" || &hdr[8..12] != b"WAVE" || &hdr[12..16] != b"fmt " {
        return Ok(None);
    }
    let format = u16::from_le_bytes([hdr[20], hdr[21]]);
    let channels = u16::from_le_bytes([hdr[22], hdr[23]]);
    let sample_rate = u32::from_le_bytes([hdr[24], hdr[25], hdr[26], hdr[27]]);
    let bits = u16::from_le_bytes([hdr[34], hdr[35]]);
    if format != 1 || bits != 16 || channels == 0 || sample_rate == 0 {
        return Ok(None);
    }
    let frame_bytes = 2 * u64::from(channels);
    let raw_data = file_len - 44;
    let aligned_data = (raw_data / frame_bytes) * frame_bytes;
    if aligned_data == 0 {
        return Ok(None);
    }
    if aligned_data != raw_data {
        file.set_len(44 + aligned_data)?;
    }
    patch_wav_sizes(&mut file, aligned_data)?;
    let total_frames = aligned_data / frame_bytes;
    let duration_us = (total_frames as i64 * 1_000_000) / i64::from(sample_rate);
    Ok(Some(WavWriteSummary {
        path: path.to_path_buf(),
        sample_rate,
        channels,
        total_frames,
        duration_us,
    }))
}

/// Stateful linear resampler + channel mapper (interleaved f32 → PCM16).
pub struct LinearResampler {
    src_rate: u32,
    src_channels: usize,
    dst_rate: u32,
    dst_channels: usize,
    step: f64,
    phase: f64,
    prev: [f32; 2],
    has_prev: bool,
}

impl LinearResampler {
    pub fn new(src_rate: u32, src_channels: u16, dst_rate: u32, dst_channels: u16) -> Self {
        let sr = src_rate.max(1);
        let dr = dst_rate.max(1);
        Self {
            src_rate: sr,
            src_channels: usize::from(src_channels.max(1)),
            dst_rate: dr,
            dst_channels: usize::from(dst_channels.max(1)),
            step: f64::from(sr) / f64::from(dr),
            phase: 0.0,
            prev: [0.0; 2],
            has_prev: false,
        }
    }

    pub fn process(&mut self, interleaved_f32: &[f32], out: &mut Vec<i16>) {
        let frames = interleaved_f32.len() / self.src_channels;
        if frames == 0 {
            return;
        }
        let (src_ch, dst_ch) = (self.src_channels, self.dst_channels);
        if self.src_rate == self.dst_rate {
            for f in 0..frames {
                let start = f * src_ch;
                emit_sample(
                    collapse_frame(&interleaved_f32[start..start + src_ch], dst_ch),
                    dst_ch,
                    out,
                );
            }
            return;
        }
        let get = |idx: usize| -> [f32; 2] {
            let start = idx * src_ch;
            collapse_frame(&interleaved_f32[start..start + src_ch], dst_ch)
        };
        if !self.has_prev {
            self.prev = get(0);
            self.has_prev = true;
        }
        let frames_f = frames as f64;
        while self.phase < frames_f {
            let base = self.phase.floor() as isize;
            let frac = (self.phase - base as f64) as f32;
            let a = if base <= 0 {
                self.prev
            } else {
                get((base - 1) as usize)
            };
            let b = get((base.max(0) as usize).min(frames - 1));
            emit_sample(
                [a[0] + (b[0] - a[0]) * frac, a[1] + (b[1] - a[1]) * frac],
                dst_ch,
                out,
            );
            self.phase += self.step;
        }
        self.phase -= frames_f;
        self.prev = get(frames - 1);
    }
}

fn collapse_frame(frame: &[f32], dst_channels: usize) -> [f32; 2] {
    if dst_channels == 1 {
        let sum: f32 = frame.iter().copied().sum();
        let mono = sum / frame.len().max(1) as f32;
        [mono, mono]
    } else {
        let l = frame[0];
        let r = if frame.len() >= 2 { frame[1] } else { l };
        [l, r]
    }
}

fn emit_sample(sample: [f32; 2], dst_channels: usize, out: &mut Vec<i16>) {
    let to_i16 = |v: f32| (v.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
    out.push(to_i16(sample[0]));
    if dst_channels >= 2 {
        out.push(to_i16(sample[1]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_44k1_to_48k_preserves_duration_and_continuity() {
        let mut r = LinearResampler::new(44_100, 2, 48_000, 1);
        let mut out = Vec::new();
        for chunk_idx in 0..10 {
            let mut input = Vec::with_capacity(4_410 * 2);
            for i in 0..4_410 {
                let n = (chunk_idx * 4_410 + i) as f32 / 44_100.0;
                let v = (std::f32::consts::TAU * 440.0 * n).sin() * 0.5;
                input.push(v);
                input.push(v);
            }
            r.process(&input, &mut out);
        }
        assert!(
            (out.len() as i64 - 48_000).abs() <= 4,
            "expected ~48000 samples, got {}",
            out.len()
        );
        let max_jump = out
            .windows(2)
            .map(|w| (i32::from(w[1]) - i32::from(w[0])).abs())
            .max()
            .unwrap();
        assert!(max_jump < 2_500, "unexpected discontinuity: {max_jump}");
    }

    #[test]
    fn wav_stream_writer_roundtrips_and_repairs_truncated_crash() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mic.wav");
        let mut w = WavStreamWriter::create(&path, 48_000, 1).unwrap();
        let samples: Vec<i16> = (0..4_800).map(|i| ((i % 100) * 100) as i16).collect();
        w.write_i16(&samples).unwrap();
        w.inner.flush().unwrap();
        drop(w);
        let mut f = OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(&[0xab]).unwrap();
        drop(f);

        let repaired = repair_wav_header(&path).unwrap().expect("header repaired");
        assert_eq!(repaired.total_frames, 4_800);
        assert_eq!(repaired.duration_us, 100_000);
        let parsed = crate::parse_pcm_mono(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(parsed.sample_rate, 48_000);
        assert_eq!(parsed.samples.len(), 4_800);
    }
}
