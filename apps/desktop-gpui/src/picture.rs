//! Turns the images of messages into pictures that fit the screen and the memory.

use gpui::RenderImage;
use image::{
    AnimationDecoder, Delay, DynamicImage, Frame, ImageDecoder, ImageError, ImageFormat,
    ImageReader, RgbaImage,
    codecs::{gif::GifDecoder, webp::WebPDecoder},
    imageops::{FilterType, resize},
};
use std::io::Cursor;

/// An animation that needs more memory shows only its first frame.
const MAX_ANIMATION_BYTES: usize = 32 * 1024 * 1024;

/// Decodes an image and scales it down to fit the bounds, in physical pixels.
pub fn decode(
    bytes: &[u8],
    media_type: &str,
    bounds: (u32, u32),
) -> Result<RenderImage, ImageError> {
    let content = Cursor::new(bytes);
    let frames = match media_type {
        "image/gif" => animation(GifDecoder::new(content)?, bounds)?,
        "image/webp" => {
            let decoder = WebPDecoder::new(content)?;
            if decoder.has_animation() {
                animation(decoder, bounds)?
            } else {
                still(decoder, bounds)?
            }
        }
        "image/png" => still(reader(content, ImageFormat::Png)?, bounds)?,
        _ => still(reader(content, ImageFormat::Jpeg)?, bounds)?,
    };
    Ok(RenderImage::new(frames))
}

/// Packs an uncompressed bitmap, which clients do not preview, into a PNG file.
pub fn png_from_bitmap(bitmap: &[u8]) -> Result<Vec<u8>, ImageError> {
    let mut png = Cursor::new(Vec::new());
    image::load_from_memory_with_format(bitmap, ImageFormat::Bmp)?
        .write_to(&mut png, ImageFormat::Png)?;
    Ok(png.into_inner())
}

fn reader(content: Cursor<&[u8]>, format: ImageFormat) -> Result<impl ImageDecoder, ImageError> {
    ImageReader::with_format(content, format).into_decoder()
}

fn still(mut decoder: impl ImageDecoder, bounds: (u32, u32)) -> Result<Vec<Frame>, ImageError> {
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(vec![frame(
        &image.into_rgba8(),
        Delay::from_numer_denom_ms(0, 1),
        bounds,
    )])
}

fn animation<'a>(
    decoder: impl AnimationDecoder<'a>,
    bounds: (u32, u32),
) -> Result<Vec<Frame>, ImageError> {
    let mut frames = Vec::new();
    let mut size = 0;
    for next in decoder.into_frames() {
        let next = next?;
        let next = frame(next.buffer(), next.delay(), bounds);
        size += next.buffer().len();
        if size > MAX_ANIMATION_BYTES && !frames.is_empty() {
            frames.truncate(1);
            break;
        }
        frames.push(next);
    }
    Ok(frames)
}

/// Scales one frame and orders its colours as the renderer reads them.
fn frame(image: &RgbaImage, delay: Delay, bounds: (u32, u32)) -> Frame {
    let (width, height) = fit(image.dimensions(), bounds);
    let mut image = if (width, height) == image.dimensions() {
        image.clone()
    } else {
        resize(image, width, height, FilterType::Triangle)
    };
    for pixel in image.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Frame::from_parts(image, 0, 0, delay)
}

/// Returns the largest size with the same shape that fits the bounds, without enlarging.
pub fn fit((width, height): (u32, u32), (max_width, max_height): (u32, u32)) -> (u32, u32) {
    if width <= max_width && height <= max_height {
        return (width, height);
    }
    let scaled = |side: u32, limit: u32, other: u32| {
        let side = u64::from(side) * u64::from(limit) / u64::from(other.max(1));
        u32::try_from(side).unwrap_or(limit).max(1)
    };
    if u64::from(width) * u64::from(max_height) >= u64::from(height) * u64::from(max_width) {
        (max_width, scaled(height, max_width, width))
    } else {
        (scaled(width, max_height, height), max_height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, codecs::gif::GifEncoder};

    #[test]
    fn a_picture_keeps_its_shape_and_never_grows() {
        for (size, expected) in [
            ((100, 50), (100, 50)),
            ((720, 600), (360, 300)),
            ((4000, 1000), (360, 90)),
            ((1000, 4000), (75, 300)),
            ((40_000, 1), (360, 1)),
        ] {
            assert_eq!(fit(size, (360, 300)), expected, "size {size:?}");
        }
    }

    #[test]
    fn an_image_is_scaled_and_reordered_for_the_renderer() {
        let mut png = Vec::new();
        RgbaImage::from_pixel(800, 400, Rgba([1, 2, 3, 255]))
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        let picture = decode(&png, "image/png", (200, 200)).unwrap();
        assert_eq!(picture.size(0), gpui::size(200.into(), 100.into()));
        assert_eq!(&picture.as_bytes(0).unwrap()[..4], &[3, 2, 1, 255]);
        assert!(decode(&png[..40], "image/png", (200, 200)).is_err());
    }

    #[test]
    fn a_bitmap_becomes_a_png_with_the_same_pixels() {
        let picture = RgbaImage::from_fn(3, 2, |x, y| Rgba([x as u8, y as u8, 9, 255]));
        let mut bitmap = Cursor::new(Vec::new());
        picture.write_to(&mut bitmap, ImageFormat::Bmp).unwrap();
        let png = png_from_bitmap(bitmap.get_ref()).unwrap();
        let packed = image::load_from_memory_with_format(&png, ImageFormat::Png).unwrap();
        assert_eq!(packed.into_rgba8(), picture);
        assert!(png_from_bitmap(b"BM").is_err());
    }

    fn gif(side: u32, count: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = GifEncoder::new(&mut bytes);
        for _ in 0..count {
            encoder
                .encode_frame(Frame::new(RgbaImage::new(side, side)))
                .unwrap();
        }
        drop(encoder);
        bytes
    }

    #[test]
    fn a_long_animation_shows_only_its_first_frame() {
        let short = decode(&gif(8, 3), "image/gif", (100, 100)).unwrap();
        assert_eq!(short.frame_count(), 3);
        // Each frame takes 4 MB in memory.
        let long = decode(&gif(1024, 9), "image/gif", (1024, 1024)).unwrap();
        assert_eq!(long.frame_count(), 1);
    }
}
