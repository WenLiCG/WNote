//! Modified by QiNote, 2026-12-30. Bounded offline raster previews.

use crate::{MAX_FILE, MAX_SIDE};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use std::io::{BufRead, Cursor, Seek};

pub struct Decoded {
    pub rgba: image::RgbaImage,
    // Keep layout stable even if we use a smaller preview in a crowded view.
    pub width: u32,
    pub height: u32,
}

pub fn decode_bytes(bytes: &[u8]) -> Result<Decoded, String> {
    if bytes.len() as u64 > MAX_FILE {
        return Err("图片过大".into());
    }
    read(Cursor::new(bytes), MAX_SIDE)
}

pub(crate) fn read(input: impl BufRead + Seek, side: u32) -> Result<Decoded, String> {
    let mut reader = ImageReader::new(input)
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    if !matches!(
        reader.format(),
        Some(
            ImageFormat::Png
                | ImageFormat::Jpeg
                | ImageFormat::Gif
                | ImageFormat::WebP
                | ImageFormat::Bmp
        )
    ) {
        return Err("图片格式不支持".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(64 << 20);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 16 << 20 {
        return Err("图片像素数过大或无效".into());
    }
    limits
        .reserve(decoder.total_bytes())
        .map_err(|e| e.to_string())?;
    decoder.set_limits(limits).map_err(|e| e.to_string())?;
    let img = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    let side = side.clamp(1, MAX_SIDE);
    let img = if width.max(height) > side {
        img.thumbnail(side, side)
    } else {
        img
    };
    Ok(Decoded {
        rgba: img.into_rgba8(),
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_respects_budget_and_preserves_layout_dimensions() {
        let mut data = Cursor::new(Vec::new());
        image::RgbaImage::new(160, 80)
            .write_to(&mut data, ImageFormat::Png)
            .unwrap();
        data.set_position(0);
        let decoded = read(data, 64).unwrap();
        assert_eq!(decoded.rgba.dimensions(), (64, 32));
        assert_eq!((decoded.width, decoded.height), (160, 80));
        assert!(decode_bytes(b"<svg/>").is_err());
    }
}
