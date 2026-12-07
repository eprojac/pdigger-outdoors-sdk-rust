//! The unit's pictures ([`Picture`](pdigger_outdoors_sdk::Picture), JPEG) as egui images, and made unreadable.

use egui::{Color32, ColorImage};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

/// A JPEG as an egui image; `None` when the bytes are no JPEG that can be read.
///
/// ```
/// let picture = pdigger_outdoors_viz::picture::decode(b"not a picture");
/// assert!(picture.is_none());
/// ```
pub fn decode(jpeg: &[u8]) -> Option<ColorImage> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
    let rgb = decoder.decode().ok()?;
    let info = decoder.info()?;
    let size = [usize::from(info.width), usize::from(info.height)];
    (rgb.len() == size[0] * size[1] * 3).then(|| ColorImage::from_rgb(size, &rgb))
}

/// The image in square blocks of `block` pixels, each the mean of its pixels: no number plate, face or name can be read in
/// it. For pictures that are shown to others (the deck's rule: blocks of 14 pixels in a picture 1280 wide are enough for a
/// number plate). A block of 0 or 1 gives the image as it is.
pub fn blocks(image: &ColorImage, block: usize) -> ColorImage {
    let [w, h] = image.size;
    let block = block.max(1);
    let mut out = image.clone();
    for y0 in (0..h).step_by(block) {
        for x0 in (0..w).step_by(block) {
            let (x1, y1) = (x0.saturating_add(block).min(w), y0.saturating_add(block).min(h));
            let mean = mean((y0..y1).flat_map(|y| &image.pixels[y * w + x0..y * w + x1]));
            for y in y0..y1 {
                out.pixels[y * w + x0..y * w + x1].fill(mean);
            }
        }
    }
    out
}

/// The mean of some pixels (of none: transparent black).
fn mean<'a>(pixels: impl Iterator<Item = &'a Color32>) -> Color32 {
    let (mut sum, mut n) = ([0u64; 4], 0u64);
    for p in pixels {
        sum.iter_mut().zip(p.to_array()).for_each(|(s, c)| *s += u64::from(c));
        n += 1;
    }
    let [r, g, b, a] = sum.map(|s| ((s + n / 2) / n.max(1)) as u8);
    Color32::from_rgba_premultiplied(r, g, b, a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/../../fixtures/api/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn a_jpeg_of_the_unit_reads() {
        let image = decode(&fixture("stream-picture.jpg")).unwrap();
        assert_eq!(image.size, [16, 9]);
        assert!(image.pixels.iter().all(|p| p.a() == 255));
        assert!(decode(&[]).is_none());
        assert!(decode(&fixture("visit.json")).is_none());
    }

    #[test]
    fn blocks_hide_the_details() {
        let pixels = (0..12).map(|i| Color32::from_gray(i * 20)).collect();
        let image = ColorImage::new([4, 3], pixels);
        let hidden = blocks(&image, 2);
        // the first block holds 0, 20, 80 and 100: their mean is 50
        assert_eq!(hidden.pixels[0], Color32::from_gray(50));
        assert_eq!(hidden.pixels[5], Color32::from_gray(50));
        // the last row is cut: blocks of two pixels, 160 and 180, then 200 and 220
        assert_eq!(hidden.pixels[8], Color32::from_gray(170));
        assert_eq!(hidden.pixels[11], Color32::from_gray(210));
        assert_eq!(blocks(&image, 0), image);
        assert_eq!(blocks(&image, usize::MAX).pixels[0], Color32::from_gray(110));
    }

    #[test]
    fn a_mean_of_many_pixels() {
        let white = Color32::from_rgba_premultiplied(255, 255, 255, 255);
        assert_eq!(mean(std::iter::repeat_n(&white, 17_000_000)), white);
        assert_eq!(mean(std::iter::empty()), Color32::TRANSPARENT);
    }
}
