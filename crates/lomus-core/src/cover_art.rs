use crate::audio::CoverArtData;
use crate::error::CoreError;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

/// Maximum accepted cover art file size (25 MiB).
pub const MAX_COVER_ART_BYTES: usize = 25 * 1024 * 1024;

/// Pixel dimensions parsed from an encoded image header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageDimensions {
    pub width: u32,
    pub height: u32,
}

/// Sniffs the canonical MIME type from image magic bytes (`PNG`, `JPEG`, `WebP`, `GIF`).
pub fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        Some("image/jpeg")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

/// Parses pixel `(width, height)` from a `PNG`, `JPEG`, `GIF`, or `WebP` header without decoding pixels.
pub fn parse_image_dimensions(bytes: &[u8]) -> Option<ImageDimensions> {
    match sniff_image_mime(bytes)? {
        "image/png" => parse_png_dimensions(bytes),
        "image/gif" => parse_gif_dimensions(bytes),
        "image/jpeg" => parse_jpeg_dimensions(bytes),
        "image/webp" => parse_webp_dimensions(bytes),
        _ => None,
    }
}

/// Parses pixel `(width, height)` from an image file on disk using a 64 KiB fast header read
/// and falling back up to [`MAX_COVER_ART_BYTES`] when metadata blocks precede JPEG SOF markers.
pub fn read_image_dimensions_from_file(path: &Path) -> Option<ImageDimensions> {
    const FAST_HEADER_BYTES: u64 = 64 * 1024;
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.by_ref()
        .take(FAST_HEADER_BYTES)
        .read_to_end(&mut buf)
        .ok()?;
    if let Some(d) = parse_image_dimensions(&buf) {
        return Some(d);
    }
    let remaining = (MAX_COVER_ART_BYTES as u64).saturating_sub(buf.len() as u64);
    if remaining == 0 || (buf.len() as u64) < FAST_HEADER_BYTES {
        return None;
    }
    file.take(remaining).read_to_end(&mut buf).ok()?;
    parse_image_dimensions(&buf)
}

/// Validates raw image bytes and constructs a content-addressed [`CoverArtData`].
pub fn cover_art_from_bytes(bytes: Vec<u8>) -> Result<CoverArtData, CoreError> {
    if bytes.is_empty() {
        return Err(CoreError::InvalidArgument(
            "Cover Art image file is empty".to_string(),
        ));
    }
    if bytes.len() > MAX_COVER_ART_BYTES {
        return Err(CoreError::InvalidArgument(format!(
            "Cover Art image exceeds {} MiB limit",
            MAX_COVER_ART_BYTES / (1024 * 1024)
        )));
    }
    let Some(mime_type) = sniff_image_mime(&bytes) else {
        return Err(CoreError::InvalidArgument(
            "Unsupported Cover Art format (expected PNG, JPEG, WebP, or GIF)".to_string(),
        ));
    };
    let art_hash = hex::encode(Sha256::digest(&bytes));
    Ok(CoverArtData {
        art_hash,
        mime_type: mime_type.to_string(),
        bytes,
    })
}

/// Reads an image file from disk (with size guard) and constructs [`CoverArtData`].
pub fn cover_art_from_file(path: &Path) -> Result<CoverArtData, CoreError> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(CoreError::InvalidArgument(format!(
            "Cover Art path is not a file: {}",
            path.display()
        )));
    }
    if meta.len() > MAX_COVER_ART_BYTES as u64 {
        return Err(CoreError::InvalidArgument(format!(
            "Cover Art image exceeds {} MiB limit",
            MAX_COVER_ART_BYTES / (1024 * 1024)
        )));
    }
    let bytes = std::fs::read(path)?;
    cover_art_from_bytes(bytes)
}

fn parse_png_dimensions(bytes: &[u8]) -> Option<ImageDimensions> {
    // 8-byte signature + 4-byte length + "IHDR" + 4-byte width + 4-byte height
    if bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    if width == 0 || height == 0 {
        return None;
    }
    Some(ImageDimensions { width, height })
}

fn parse_gif_dimensions(bytes: &[u8]) -> Option<ImageDimensions> {
    if bytes.len() < 10 {
        return None;
    }
    let width = u16::from_le_bytes(bytes[6..8].try_into().ok()?) as u32;
    let height = u16::from_le_bytes(bytes[8..10].try_into().ok()?) as u32;
    if width == 0 || height == 0 {
        return None;
    }
    Some(ImageDimensions { width, height })
}

fn parse_jpeg_dimensions(bytes: &[u8]) -> Option<ImageDimensions> {
    let mut i = 2;
    while i + 3 < bytes.len() {
        if bytes[i] != 0xFF {
            i += 1;
            continue;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let marker = bytes[i];
        i += 1;
        // Standalone markers (RST0..RST7, TEM, SOI, EOI) have no length field.
        if matches!(marker, 0x01 | 0xD0..=0xD9) {
            continue;
        }
        if i + 2 > bytes.len() {
            return None;
        }
        let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > bytes.len() {
            return None;
        }
        // Start Of Frame markers (baseline, extended sequential, progressive, etc.)
        if matches!(
            marker,
            0xC0 | 0xC1
                | 0xC2
                | 0xC3
                | 0xC5
                | 0xC6
                | 0xC7
                | 0xC9
                | 0xCA
                | 0xCB
                | 0xCD
                | 0xCE
                | 0xCF
        ) {
            if seg_len < 7 {
                return None;
            }
            let height = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
            let width = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
            if width == 0 || height == 0 {
                return None;
            }
            return Some(ImageDimensions { width, height });
        }
        i += seg_len;
    }
    None
}

fn parse_webp_dimensions(bytes: &[u8]) -> Option<ImageDimensions> {
    if bytes.len() < 30 {
        return None;
    }
    let chunk = &bytes[12..16];
    match chunk {
        b"VP8X" => {
            // Canvas width/height stored as 24-bit little-endian minus 1.
            let w = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]) + 1;
            let h = u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]) + 1;
            Some(ImageDimensions {
                width: w,
                height: h,
            })
        }
        b"VP8L" => {
            if bytes[20] != 0x2F || bytes.len() < 25 {
                return None;
            }
            let bits = u32::from_le_bytes(bytes[21..25].try_into().ok()?);
            let w = (bits & 0x3FFF) + 1;
            let h = ((bits >> 14) & 0x3FFF) + 1;
            Some(ImageDimensions {
                width: w,
                height: h,
            })
        }
        b"VP8 " => {
            // Keyframe start code 0x9D 0x01 0x2A at offset 23.
            if bytes[23..26] != [0x9D, 0x01, 0x2A] {
                return None;
            }
            let w = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF) as u32;
            let h = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF) as u32;
            if w == 0 || h == 0 {
                return None;
            }
            Some(ImageDimensions {
                width: w,
                height: h,
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_png(width: u32, height: u32) -> Vec<u8> {
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        out.extend_from_slice(&13u32.to_be_bytes());
        out.extend_from_slice(b"IHDR");
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&[8, 2, 0, 0, 0]);
        out
    }

    #[test]
    fn parses_png_jpeg_gif_webp_headers() {
        let png = minimal_png(600, 500);
        assert_eq!(sniff_image_mime(&png), Some("image/png"));
        assert_eq!(
            parse_image_dimensions(&png),
            Some(ImageDimensions {
                width: 600,
                height: 500
            })
        );

        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
        jpeg.extend_from_slice(&[
            0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x02, 0x80, 0x03, 0x20, 0x01, 0, 0, 0,
        ]);
        assert_eq!(sniff_image_mime(&jpeg), Some("image/jpeg"));
        assert_eq!(
            parse_image_dimensions(&jpeg),
            Some(ImageDimensions {
                width: 800,
                height: 640
            })
        );

        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&320u16.to_le_bytes());
        gif.extend_from_slice(&240u16.to_le_bytes());
        assert_eq!(sniff_image_mime(&gif), Some("image/gif"));
        assert_eq!(
            parse_image_dimensions(&gif),
            Some(ImageDimensions {
                width: 320,
                height: 240
            })
        );

        let mut webp = b"RIFF\x24\x00\x00\x00WEBPVP8X\x0A\x00\x00\x00\x00\x00\x00\x00".to_vec();
        webp.extend_from_slice(&[0xFF, 0x03, 0x00]); // 1024
        webp.extend_from_slice(&[0xFF, 0x02, 0x00]); // 768
        assert_eq!(sniff_image_mime(&webp), Some("image/webp"));
        assert_eq!(
            parse_image_dimensions(&webp),
            Some(ImageDimensions {
                width: 1024,
                height: 768
            })
        );
    }

    #[test]
    fn rejects_invalid_and_empty_cover_art() {
        assert!(cover_art_from_bytes(Vec::new()).is_err());
        assert!(cover_art_from_bytes(b"not an image".to_vec()).is_err());
        let data = cover_art_from_bytes(minimal_png(100, 100)).unwrap();
        assert_eq!(data.mime_type, "image/png");
        assert_eq!(data.art_hash.len(), 64);
    }
}
