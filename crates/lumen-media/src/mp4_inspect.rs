//! Pure cross-platform ISO BMFF (MP4) structural inspection helpers.
//!
//! Used by both Windows Media Foundation and macOS VideoToolbox pipelines
//! (and `LgplFfmpegRemuxer`) with zero OS dependencies.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Parsed ISO BMFF box header within a byte slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BoxSpan {
    kind: [u8; 4],
    offset: usize,
    header_size: usize,
    size: usize,
}

fn parse_box_spans(bytes: &[u8], start: usize, end: usize) -> Vec<BoxSpan> {
    let mut out = Vec::new();
    let mut offset = start;
    while offset + 8 <= end {
        let raw = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap_or([0; 4]));
        let kind: [u8; 4] = bytes[offset + 4..offset + 8].try_into().unwrap_or([0; 4]);
        let (header_size, size) = match raw {
            0 => (8usize, end - offset),
            1 if offset + 16 <= end => {
                let ext =
                    u64::from_be_bytes(bytes[offset + 8..offset + 16].try_into().unwrap_or([0; 8]));
                match usize::try_from(ext) {
                    Ok(n) if n >= 16 => (16usize, n),
                    _ => break,
                }
            }
            s if s >= 8 => (8usize, s as usize),
            _ => break,
        };
        if offset.saturating_add(size) > end {
            break;
        }
        out.push(BoxSpan {
            kind,
            offset,
            header_size,
            size,
        });
        offset += size;
    }
    out
}

/// Parses ISO BMFF boxes within `bytes[start..end]`: `(type, offset, size)` in order.
pub(crate) fn parse_boxes(bytes: &[u8], start: usize, end: usize) -> Vec<([u8; 4], usize, u32)> {
    parse_box_spans(bytes, start, end)
        .into_iter()
        .map(|b| (b.kind, b.offset, u32::try_from(b.size).unwrap_or(u32::MAX)))
        .collect()
}

/// Parses the top-level ISO BMFF boxes of an MP4 file: `(type, offset, size)` in order.
pub fn mp4_top_level_boxes(bytes: &[u8]) -> Vec<([u8; 4], usize, u32)> {
    parse_boxes(bytes, 0, bytes.len())
}

fn mvhd_timescale_and_duration(bytes: &[u8], mvhd: BoxSpan) -> Option<(u64, u64)> {
    let payload = mvhd.offset.checked_add(mvhd.header_size)?;
    let be = |rel: std::ops::Range<usize>| -> Option<u64> {
        let start = payload.checked_add(rel.start)?;
        let end = payload.checked_add(rel.end)?;
        let v = bytes.get(start..end)?;
        match v.len() {
            4 => Some(u64::from(u32::from_be_bytes(v.try_into().ok()?))),
            8 => Some(u64::from_be_bytes(v.try_into().ok()?)),
            _ => None,
        }
    };
    let version = *bytes.get(payload)?;
    let (timescale, duration) = if version == 1 {
        (be(20..24)?, be(24..32)?)
    } else {
        (be(12..16)?, be(16..20)?)
    };
    (timescale > 0).then_some((timescale, duration))
}

fn locate_mvhd(bytes: &[u8]) -> Option<BoxSpan> {
    let moov = parse_box_spans(bytes, 0, bytes.len())
        .into_iter()
        .find(|b| &b.kind == b"moov")?;
    parse_box_spans(
        bytes,
        moov.offset + moov.header_size,
        moov.offset + moov.size,
    )
    .into_iter()
    .find(|b| &b.kind == b"mvhd")
}

/// Presentation duration declared by the `mvhd` box, in whole microseconds
/// derived with integer arithmetic (TimeUs 铁律: no f64 seconds on the path).
pub fn mp4_duration_us(bytes: &[u8]) -> Option<i64> {
    let (timescale, duration) = mvhd_timescale_and_duration(bytes, locate_mvhd(bytes)?)?;
    let us = (duration as u128)
        .checked_mul(1_000_000)?
        .checked_div(timescale as u128)?;
    i64::try_from(us).ok()
}

/// Streaming `mvhd` duration lookup from disk in microseconds.
pub fn mp4_duration_us_file(path: &Path) -> Option<i64> {
    mp4_duration_us(&read_moov_box(path)?)
}

/// Presentation duration declared by the `mvhd` box, in seconds (v0 and v1 boxes,
/// including 64-bit extended box headers).
pub fn mp4_duration_seconds(bytes: &[u8]) -> Option<f64> {
    mvhd_timescale_and_duration(bytes, locate_mvhd(bytes)?).map(|(t, d)| d as f64 / t as f64)
}

/// Returns `true` if the MP4 container declares at least one `soun` track
/// under `moov/trak/mdia/hdlr`.
pub fn mp4_has_audio_track(bytes: &[u8]) -> bool {
    let Some(moov) = parse_box_spans(bytes, 0, bytes.len())
        .into_iter()
        .find(|b| &b.kind == b"moov")
    else {
        return false;
    };
    let moov_end = moov.offset.saturating_add(moov.size).min(bytes.len());
    for trak in parse_box_spans(bytes, moov.offset + moov.header_size, moov_end) {
        if &trak.kind != b"trak" {
            continue;
        }
        let trak_end = trak.offset.saturating_add(trak.size).min(moov_end);
        let Some(mdia) = parse_box_spans(bytes, trak.offset + trak.header_size, trak_end)
            .into_iter()
            .find(|b| &b.kind == b"mdia")
        else {
            continue;
        };
        let mdia_end = mdia.offset.saturating_add(mdia.size).min(trak_end);
        for hdlr in parse_box_spans(bytes, mdia.offset + mdia.header_size, mdia_end) {
            if &hdlr.kind != b"hdlr" {
                continue;
            }
            let hdlr_end = hdlr.offset.saturating_add(hdlr.size).min(mdia_end);
            let hdlr_type_start = hdlr.offset + hdlr.header_size + 8;
            if hdlr_type_start + 4 <= hdlr_end
                && &bytes[hdlr_type_start..hdlr_type_start + 4] == b"soun"
            {
                return true;
            }
        }
    }
    false
}

/// Reads only the top-level `moov` box from disk by seeking past `mdat` and
/// other boxes, avoiding multi-GB full-file reads on long recordings.
fn read_moov_box(path: &Path) -> Option<Vec<u8>> {
    const MAX_MOOV_BYTES: u64 = 128 * 1024 * 1024;
    let mut f = File::open(path).ok()?;
    let file_len = f.metadata().ok()?.len();
    let mut offset = 0_u64;
    let mut hdr = [0_u8; 16];
    while offset + 8 <= file_len {
        f.seek(SeekFrom::Start(offset)).ok()?;
        f.read_exact(&mut hdr[..8]).ok()?;
        let raw = u32::from_be_bytes(hdr[0..4].try_into().ok()?);
        let kind: [u8; 4] = hdr[4..8].try_into().ok()?;
        let size: u64 = match raw {
            0 => file_len.saturating_sub(offset),
            1 => {
                if offset + 16 > file_len {
                    return None;
                }
                f.read_exact(&mut hdr[8..16]).ok()?;
                let ext = u64::from_be_bytes(hdr[8..16].try_into().ok()?);
                if ext < 16 {
                    return None;
                }
                ext
            }
            s if s >= 8 => u64::from(s),
            _ => return None,
        };
        if offset.checked_add(size)? > file_len {
            return None;
        }
        if &kind == b"moov" {
            if size > MAX_MOOV_BYTES {
                return None;
            }
            let mut buf = vec![0_u8; usize::try_from(size).ok()?];
            f.seek(SeekFrom::Start(offset)).ok()?;
            f.read_exact(&mut buf).ok()?;
            return Some(buf);
        }
        offset = offset.checked_add(size)?;
    }
    None
}

/// Streaming `mvhd` duration lookup from disk (skips `mdat`, safe on multi-GB MP4s).
pub fn mp4_duration_seconds_file(path: &Path) -> Option<f64> {
    let moov = read_moov_box(path)?;
    mp4_duration_seconds(&moov)
}

/// Streaming audio-track check from disk (skips `mdat`, safe on multi-GB MP4s).
pub fn mp4_has_audio_track_file(path: &Path) -> bool {
    read_moov_box(path).is_some_and(|moov| mp4_has_audio_track(&moov))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mp4_duration_reads_extended_64bit_moov_box() {
        let mut mvhd = vec![0_u8; 32];
        mvhd[0..4].copy_from_slice(&32_u32.to_be_bytes());
        mvhd[4..8].copy_from_slice(b"mvhd");
        mvhd[20..24].copy_from_slice(&1000_u32.to_be_bytes());
        mvhd[24..28].copy_from_slice(&2500_u32.to_be_bytes());

        let moov_size = (16 + mvhd.len()) as u64;
        let mut file = Vec::new();
        file.extend_from_slice(&1_u32.to_be_bytes());
        file.extend_from_slice(b"moov");
        file.extend_from_slice(&moov_size.to_be_bytes());
        file.extend_from_slice(&mvhd);

        let dur = mp4_duration_seconds(&file).expect("parse extended-header moov");
        assert!((dur - 2.5).abs() < 1e-6, "got {dur}");

        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), &file).unwrap();
        let file_dur = mp4_duration_seconds_file(tmp.path()).expect("streaming file duration");
        assert!((file_dur - 2.5).abs() < 1e-6, "got {file_dur}");
        assert_eq!(mp4_duration_us(&file), Some(2_500_000));
        assert_eq!(mp4_duration_us_file(tmp.path()), Some(2_500_000));
    }

    #[test]
    fn duration_microseconds_stay_exact_for_audio_like_timescales() {
        let mut mvhd = vec![0_u8; 32];
        mvhd[0..4].copy_from_slice(&32_u32.to_be_bytes());
        mvhd[4..8].copy_from_slice(b"mvhd");
        mvhd[20..24].copy_from_slice(&44_100_u32.to_be_bytes());
        // mvhd v0: 32-bit duration at 24..28.
        let ticks: u32 = 44_100 * 3600 + 12_345;
        mvhd[24..28].copy_from_slice(&ticks.to_be_bytes());
        let mut file = Vec::new();
        file.extend_from_slice(&1_u32.to_be_bytes());
        file.extend_from_slice(b"moov");
        file.extend_from_slice(&((16 + mvhd.len()) as u64).to_be_bytes());
        file.extend_from_slice(&mvhd);
        assert_eq!(
            mp4_duration_us(&file),
            Some((u64::from(ticks) * 1_000_000 / 44_100) as i64)
        );
    }
}
