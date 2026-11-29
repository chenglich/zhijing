use base64::{engine::general_purpose::STANDARD, Engine};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use serde::Serialize;
use std::io::Cursor;

const MAX_SIDE: u32 = 1568;
const MAX_AREA: u64 = 1_150_000;
const MAX_SOURCE_AREA: u64 = 32_000_000;
const MAX_DECODE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Serialize)]
pub(super) struct EncodedImage {
    mime_type: &'static str,
    data: String,
    width: u32,
    height: u32,
}

pub(super) struct ImageResult {
    pub width: u32,
    pub height: u32,
    pub format: &'static str,
    pub image: Option<EncodedImage>,
}

pub(super) fn prepare(bytes: &[u8], encode: bool) -> Result<ImageResult, ()> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| ())?;
    let format = match reader.format() {
        Some(ImageFormat::Png) => "png",
        Some(ImageFormat::Jpeg) => "jpeg",
        Some(ImageFormat::Bmp) => "bmp",
        Some(ImageFormat::WebP) => "webp",
        _ => return Err(()),
    };
    let mut limits = Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| ())?;
    let (width, height) = decoder.dimensions();
    if width == 0
        || height == 0
        || u64::from(width) * u64::from(height) > MAX_SOURCE_AREA
        || decoder.total_bytes() > MAX_DECODE_BYTES
    {
        return Err(());
    }
    let orientation = decoder.orientation().map_err(|_| ())?;
    let swaps = matches!(
        orientation,
        image::metadata::Orientation::Rotate90
            | image::metadata::Orientation::Rotate270
            | image::metadata::Orientation::Rotate90FlipH
            | image::metadata::Orientation::Rotate270FlipH
    );
    let (width, height) = if swaps {
        (height, width)
    } else {
        (width, height)
    };
    if !encode {
        return Ok(ImageResult {
            width,
            height,
            format,
            image: None,
        });
    }
    let mut pixels = DynamicImage::from_decoder(decoder).map_err(|_| ())?;
    pixels.apply_orientation(orientation);
    let scale = (MAX_SIDE as f64 / width.max(height) as f64)
        .min((MAX_AREA as f64 / (u64::from(width) * u64::from(height)) as f64).sqrt())
        .min(1.0);
    let out_width = ((width as f64 * scale).floor() as u32).max(1);
    let out_height = ((height as f64 * scale).floor() as u32).max(1);
    if out_width.max(out_height) > MAX_SIDE
        || u64::from(out_width) * u64::from(out_height) > MAX_AREA
    {
        return Err(());
    }
    let pixels = pixels
        .resize_exact(out_width, out_height, image::imageops::FilterType::Triangle)
        .to_rgba8();
    let mut output = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(pixels)
        .write_to(&mut output, ImageFormat::Png)
        .map_err(|_| ())?;
    let output = output.into_inner();
    if output.len() > MAX_OUTPUT_BYTES {
        return Err(());
    }
    Ok(ImageResult {
        width,
        height,
        format,
        image: Some(EncodedImage {
            mime_type: "image/png",
            data: STANDARD.encode(output),
            width: out_width,
            height: out_height,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GenericImageView, ImageBuffer, Rgba};

    #[test]
    fn reencodes_and_resizes_pixels() {
        let source =
            DynamicImage::ImageRgba8(ImageBuffer::from_pixel(2000, 1000, Rgba([12, 45, 78, 100])));
        let mut bytes = Cursor::new(Vec::new());
        source.write_to(&mut bytes, ImageFormat::Png).unwrap();
        let result = prepare(&bytes.into_inner(), true).unwrap();
        let encoded = result.image.unwrap();
        assert!(
            encoded.width <= MAX_SIDE
                && u64::from(encoded.width) * u64::from(encoded.height) <= MAX_AREA
        );
        let decoded = image::load_from_memory(&STANDARD.decode(encoded.data).unwrap())
            .unwrap()
            .to_rgba8();
        assert_eq!(decoded.dimensions(), (encoded.width, encoded.height));
        assert_eq!(decoded.get_pixel(0, 0).0, [12, 45, 78, 100]);
    }

    #[test]
    fn strips_png_text_metadata() {
        let source = DynamicImage::ImageRgba8(ImageBuffer::from_pixel(2, 2, Rgba([1, 2, 3, 255])));
        let mut encoded = Cursor::new(Vec::new());
        source.write_to(&mut encoded, ImageFormat::Png).unwrap();
        let mut bytes = encoded.into_inner();
        let payload = b"tEXtprivate\0secret-location";
        let mut crc = !0u32;
        for byte in payload {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb88320 & (0u32.wrapping_sub(crc & 1)));
            }
        }
        let mut chunk = ((payload.len() - 4) as u32).to_be_bytes().to_vec();
        chunk.extend_from_slice(payload);
        chunk.extend_from_slice(&(!crc).to_be_bytes());
        let end = bytes.len() - 12;
        bytes.splice(end..end, chunk);
        let result = prepare(&bytes, true).unwrap();
        let output = STANDARD.decode(result.image.unwrap().data).unwrap();
        assert!(!output
            .windows(b"secret-location".len())
            .any(|part| part == b"secret-location"));
        assert!(image::load_from_memory(&output).is_ok());
    }

    #[test]
    fn honors_jpeg_exif_orientation() {
        let source =
            DynamicImage::ImageRgb8(ImageBuffer::from_pixel(3, 2, image::Rgb([9, 20, 30])));
        let mut encoded = Cursor::new(Vec::new());
        source.write_to(&mut encoded, ImageFormat::Jpeg).unwrap();
        let mut bytes = encoded.into_inner();
        let exif: &[u8] =
            b"Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let mut app1 = vec![0xff, 0xe1];
        app1.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
        app1.extend_from_slice(exif);
        bytes.splice(2..2, app1);
        let result = prepare(&bytes, true).unwrap();
        assert_eq!((result.width, result.height), (2, 3));
        let image = result.image.unwrap();
        assert_eq!((image.width, image.height), (2, 3));
        let output = STANDARD.decode(image.data).unwrap();
        assert!(!output.windows(4).any(|part| part == b"Exif"));
    }

    #[test]
    fn accepts_supported_raster_formats() {
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Bmp,
            ImageFormat::WebP,
        ] {
            let pixels =
                DynamicImage::ImageRgb8(ImageBuffer::from_pixel(3, 2, image::Rgb([20, 40, 60])));
            let mut source = Cursor::new(Vec::new());
            pixels.write_to(&mut source, format).unwrap();
            let prepared = prepare(&source.into_inner(), true).unwrap();
            let output = STANDARD.decode(prepared.image.unwrap().data).unwrap();
            assert_eq!(
                image::load_from_memory(&output).unwrap().dimensions(),
                (3, 2)
            );
        }
    }

    #[test]
    fn rejects_dimensions_above_the_decode_limit() {
        let pixels =
            DynamicImage::ImageRgb8(ImageBuffer::from_pixel(20_000, 1, image::Rgb([20, 40, 60])));
        let mut source = Cursor::new(Vec::new());
        pixels.write_to(&mut source, ImageFormat::Png).unwrap();
        assert!(prepare(&source.into_inner(), false).is_err());
    }

    #[test]
    fn rejects_invalid_and_unsupported_inputs() {
        assert!(prepare(b"not an image", true).is_err());
        assert!(prepare(b"GIF89a\x01\0\x01\0", true).is_err());
        assert!(prepare(b"\x89PNG\r\n\x1a\n", true).is_err());
    }
}
