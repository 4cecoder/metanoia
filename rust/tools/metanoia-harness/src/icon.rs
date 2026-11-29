//! Metanoia app icon: a blue rounded square with a white Greek capital delta.
//!
//! Port of the legacy `tools/gen_icon.py`. The pixel rules match it exactly; the
//! goldens are SHA-256 digests of the RGBA pixels that Python produced for each
//! iconset size. Unlike the Python version this writes the `.icns` container
//! itself, so no macOS `iconutil` is needed and the command runs on every OS.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use flate2::write::ZlibEncoder;
use flate2::{Compression, Crc};

use crate::{HarnessError, Result};

/// Default background colour, as in the legacy script (`0x1A6CF5`).
pub const DEFAULT_COLOR: u32 = 0x1A6CF5;
/// Default output, relative to the repository root.
pub const DEFAULT_OUTPUT: &str = "assets/Metanoia.icns";

/// One icon image: its pixel size and the `.icns` element type that carries it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IconSlot {
    pub px: u32,
    pub ostype: &'static str,
}

/// The sizes the legacy script wrote, mapped to the `.icns` element types that
/// `iconutil` uses for the same iconset names.
pub const SLOTS: &[IconSlot] = &[
    IconSlot {
        px: 16,
        ostype: "icp4",
    }, // icon_16x16
    IconSlot {
        px: 32,
        ostype: "icp5",
    }, // icon_32x32
    IconSlot {
        px: 32,
        ostype: "ic11",
    }, // icon_16x16@2x
    IconSlot {
        px: 64,
        ostype: "ic12",
    }, // icon_32x32@2x
    IconSlot {
        px: 128,
        ostype: "ic07",
    }, // icon_128x128
    IconSlot {
        px: 256,
        ostype: "ic08",
    }, // icon_256x256
    IconSlot {
        px: 256,
        ostype: "ic13",
    }, // icon_128x128@2x
    IconSlot {
        px: 512,
        ostype: "ic09",
    }, // icon_512x512
    IconSlot {
        px: 512,
        ostype: "ic14",
    }, // icon_256x256@2x
    IconSlot {
        px: 1024,
        ostype: "ic10",
    }, // icon_512x512@2x
];

/// Renders the icon as tightly packed RGBA, `px * px * 4` bytes, row-major.
pub fn render_rgba(px: u32, bg: u32) -> Vec<u8> {
    let w = f64::from(px);
    let h = f64::from(px);
    let bg_rgb = [(bg >> 16) as u8, (bg >> 8) as u8, bg as u8];

    let radius = w.min(h) * 0.18;
    let cx = w / 2.0;
    let cy = h * 0.15;
    let tri = [(cx, cy), (cx - w * 0.3, h * 0.85), (cx + w * 0.3, h * 0.85)];
    // Python's int() truncates; all values here are non-negative.
    let rect_top = (h * 0.62) as i64;
    let rect_bottom = (h * 0.70) as i64;
    let rect_left = (cx - w * 0.17) as i64;
    let rect_right = (cx + w * 0.17) as i64;

    let size = px as usize;
    let mut out = Vec::with_capacity(size * size * 4);
    for y in 0..px {
        for x in 0..px {
            let (xf, yf) = (f64::from(x), f64::from(y));
            let dx_r = f64::from(x.min(px - x));
            let dy_r = f64::from(y.min(px - y));
            let is_corner = dx_r <= radius && dy_r <= radius;
            let in_rounded =
                !is_corner || (dx_r - radius).powi(2) + (dy_r - radius).powi(2) <= radius.powi(2);
            if !in_rounded {
                out.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }

            let d1 = sign(xf, yf, tri[0], tri[1]);
            let d2 = sign(xf, yf, tri[1], tri[2]);
            let d3 = sign(xf, yf, tri[2], tri[0]);
            let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
            let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
            let inside_tri = !(neg && pos);

            let (xi, yi) = (i64::from(x), i64::from(y));
            let in_rect =
                rect_left <= xi && xi <= rect_right && rect_top <= yi && yi <= rect_bottom;

            if inside_tri && !in_rect {
                out.extend_from_slice(&[255, 255, 255, 255]);
            } else {
                out.extend_from_slice(&[bg_rgb[0], bg_rgb[1], bg_rgb[2], 255]);
            }
        }
    }
    out
}

/// Edge function of the delta triangle (same formula as the Python `_sign`).
fn sign(px: f64, py: f64, a: (f64, f64), b: (f64, f64)) -> f64 {
    (px - b.0) * (a.1 - b.1) - (a.0 - b.0) * (py - b.1)
}

/// Encodes RGBA pixels as a PNG (8-bit, colour type 6).
pub fn encode_png(px: u32, rgba: &[u8]) -> Result<Vec<u8>> {
    let stride = px as usize * 4;
    let mut raw = Vec::with_capacity((stride + 1) * px as usize);
    for row in rgba.chunks(stride) {
        raw.push(0); // filter type: none
        raw.extend_from_slice(row);
    }
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(&raw).map_err(|e| io_err("png deflate", e))?;
    let idat = enc.finish().map_err(|e| io_err("png deflate", e))?;

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&px.to_be_bytes());
    ihdr.extend_from_slice(&px.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    png_chunk(&mut out, b"IHDR", &ihdr);
    png_chunk(&mut out, b"IDAT", &idat);
    png_chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut crc = Crc::new();
    crc.update(kind);
    crc.update(data);
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc.sum().to_be_bytes());
}

/// Builds the whole `.icns` file: header plus one PNG element per slot.
pub fn build_icns(bg: u32) -> Result<Vec<u8>> {
    let mut elements = Vec::new();
    for slot in SLOTS {
        let png = encode_png(slot.px, &render_rgba(slot.px, bg))?;
        elements.push((slot.ostype, png));
    }
    let total: usize = 8 + elements.iter().map(|(_, png)| 8 + png.len()).sum::<usize>();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"icns");
    out.extend_from_slice(&(total as u32).to_be_bytes());
    for (ostype, png) in &elements {
        out.extend_from_slice(ostype.as_bytes());
        out.extend_from_slice(&((png.len() + 8) as u32).to_be_bytes());
        out.extend_from_slice(png);
    }
    Ok(out)
}

/// Writes the icon to `output` (relative paths resolve against `repo_root`).
pub fn write_icon(repo_root: &Path, output: &Path, bg: u32) -> Result<PathBuf> {
    let path = if output.is_absolute() {
        output.to_path_buf()
    } else {
        repo_root.join(output)
    };
    let bytes = build_icns(bg)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| io_err(&dir.display().to_string(), e))?;
    }
    std::fs::write(&path, bytes).map_err(|e| io_err(&path.display().to_string(), e))?;
    Ok(path)
}

/// Parses `0x1A6CF5` or `1A6CF5` (case-insensitive) into an RGB value.
pub fn parse_hex_color(text: &str) -> std::result::Result<u32, String> {
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    if digits.len() != 6 {
        return Err(format!("colour `{text}` must be six hex digits"));
    }
    u32::from_str_radix(digits, 16).map_err(|_| format!("colour `{text}` is not hex"))
}

fn io_err(what: &str, source: std::io::Error) -> HarnessError {
    HarnessError::Other(format!("icon: {what}: {source}"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use sha2::{Digest, Sha256};

    fn digest(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Goldens: SHA-256 of the RGBA pixels from `tools/gen_icon.py` (run once, offline,
    /// with python3 stdlib, background 0x1A6CF5).
    const GOLDENS: &[(u32, &str)] = &[
        (
            16,
            "234db61579763fa01fbdc72d8166e649bc4c033cadc35a6c63b3eb19c505a75e",
        ),
        (
            32,
            "5b011c36d69936524ad7813cad1f00ddec4e9827b7eb95f672bc1f97b5290c1d",
        ),
        (
            64,
            "12762c2528f3b734ef6c359cb43f5df470c0e192616c2839424b131521121864",
        ),
        (
            128,
            "fef37f1e214f6853d9246c7ddb16cb5bad713f888a0d1322176f3f741f2757d6",
        ),
        (
            256,
            "39210a829c8114f670b9a7280885d853563844d96f5170559f77e2f576d0ab11",
        ),
        (
            512,
            "24bacc50f1714dd642276d240c73ce8bee57e0f33ce3542da3465d212e927424",
        ),
        (
            1024,
            "7ade698833ae6868c1c7c3b86cf54aecaeba78bb89035c0b0c3cf9ddf87c5671",
        ),
    ];

    #[test]
    fn pixels_match_the_python_goldens() {
        for (px, want) in GOLDENS {
            let rgba = render_rgba(*px, DEFAULT_COLOR);
            assert_eq!(rgba.len(), (*px as usize) * (*px as usize) * 4, "size {px}");
            assert_eq!(digest(&rgba), *want, "pixel digest for {px}px");
        }
    }

    #[test]
    fn every_slot_size_has_a_golden() {
        for slot in SLOTS {
            assert!(
                GOLDENS.iter().any(|(px, _)| *px == slot.px),
                "no golden for {}px ({})",
                slot.px,
                slot.ostype
            );
        }
    }

    #[test]
    fn png_round_trips_the_pixels() {
        let px = 32;
        let rgba = render_rgba(px, DEFAULT_COLOR);
        let png = encode_png(px, &rgba).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        // IHDR starts right after the signature: length 13, then "IHDR", width, height.
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(&png[16..20], &px.to_be_bytes());
        assert_eq!(&png[20..24], &px.to_be_bytes());
        // The file ends with an empty IEND chunk: length 0, type, CRC of the type.
        let end = png.len() - 12;
        assert_eq!(&png[end + 4..end + 8], b"IEND");
        assert_eq!(&png[end..end + 4], &0u32.to_be_bytes());
        // The stream decodes back to the rendered pixels (a PNG-level round trip).
        assert_eq!(decode_png_rgba(&png), rgba);
    }

    /// Minimal decoder for the encoder's own output (unfiltered 8-bit RGBA, one IDAT).
    fn decode_png_rgba(png: &[u8]) -> Vec<u8> {
        use std::io::Read as _;
        let mut at = 8;
        let mut idat = Vec::new();
        while at < png.len() {
            let len = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
            if &png[at + 4..at + 8] == b"IDAT" {
                idat.extend_from_slice(&png[at + 8..at + 8 + len]);
            }
            at += 12 + len;
        }
        let mut raw = Vec::new();
        flate2::read::ZlibDecoder::new(&idat[..])
            .read_to_end(&mut raw)
            .unwrap();
        raw.chunks(1 + 32 * 4)
            .flat_map(|row| row[1..].to_vec())
            .collect()
    }

    #[test]
    fn icns_container_lists_every_slot_in_order() {
        let icns = build_icns(DEFAULT_COLOR).unwrap();
        assert_eq!(&icns[..4], b"icns");
        let total = u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize;
        assert_eq!(total, icns.len());
        let mut at = 8;
        let mut types = Vec::new();
        while at < icns.len() {
            let len = u32::from_be_bytes(icns[at + 4..at + 8].try_into().unwrap()) as usize;
            types.push(String::from_utf8_lossy(&icns[at..at + 4]).to_string());
            assert_eq!(&icns[at + 8..at + 16], b"\x89PNG\r\n\x1a\n");
            at += len;
        }
        let want: Vec<&str> = SLOTS.iter().map(|s| s.ostype).collect();
        assert_eq!(types, want);
    }

    #[test]
    fn colour_flag_accepts_both_hex_spellings() {
        assert_eq!(parse_hex_color("0x1A6CF5").unwrap(), DEFAULT_COLOR);
        assert_eq!(parse_hex_color("1a6cf5").unwrap(), DEFAULT_COLOR);
        assert!(parse_hex_color("blue").is_err());
        assert!(parse_hex_color("1A6CF").is_err());
    }

    #[test]
    fn corners_are_transparent_and_centre_band_is_blue() {
        let px = 64;
        let rgba = render_rgba(px, DEFAULT_COLOR);
        assert_eq!(&rgba[..4], &[0, 0, 0, 0], "corner pixel is transparent");
        let idx = |x: usize, y: usize| (y * px as usize + x) * 4;
        // Inside the crossbar cut-out the background shows through.
        let cut = idx(32, 42);
        assert_eq!(&rgba[cut..cut + 4], &[0x1A, 0x6C, 0xF5, 255]);
    }
}
