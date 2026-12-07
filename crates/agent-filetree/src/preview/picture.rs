//! Pictures in the preview: PNG and JPEG files, decoded within limits and scaled down to fit.

use std::fmt;
use std::io::{BufRead, Seek};

use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};

use super::Content;

/// The largest picture file the preview decodes: 50 MiB.
pub const MAX_PICTURE_BYTES: u64 = 50 * 1024 * 1024;
/// The most pixels a picture the preview decodes may have: 50 MP.
pub const MAX_PICTURE_PIXELS: u64 = 50_000_000;
/// The longest side a decoded picture keeps; a larger one is scaled down to fit.
const MAX_SHOWN_SIDE: u32 = 1024;

/// A decoded PNG or JPEG, turned upright, scaled down to fit 1024×1024, and its full size.
#[derive(Clone, PartialEq)]
pub struct Picture {
    /// The pixels shown, scaled down to fit 1024×1024.
    pub image: DynamicImage,
    /// The picture's own width, after orientation and before scaling.
    pub width: u32,
    /// The picture's own height, after orientation and before scaling.
    pub height: u32,
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Picture")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("shown", &(self.image.width(), self.image.height()))
            .finish_non_exhaustive()
    }
}

/// Why a picture is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Oversize {
    /// The file's length, over [`MAX_PICTURE_BYTES`].
    Bytes(u64),
    /// The header's size, over [`MAX_PICTURE_PIXELS`].
    Pixels { width: u32, height: u32 },
}

/// The format of a file starting with `start` when it is a PNG or a JPEG.
pub(super) fn sniff(start: &[u8]) -> Option<ImageFormat> {
    match image::guess_format(start) {
        Ok(format @ (ImageFormat::Png | ImageFormat::Jpeg)) => Some(format),
        _ => None,
    }
}

/// The picture `reader` holds: refused when `len` or its header's size is over the limits,
/// else decoded and scaled down to fit; `Binary` when it will not decode.
pub(super) fn load_picture<R: BufRead + Seek>(reader: R, format: ImageFormat, len: u64) -> Content {
    if len > MAX_PICTURE_BYTES {
        return Content::TooLarge(Oversize::Bytes(len));
    }
    let Ok(mut decoder) = ImageReader::with_format(reader, format).into_decoder() else {
        return Content::Binary { len };
    };
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MAX_PICTURE_PIXELS {
        return Content::TooLarge(Oversize::Pixels { width, height });
    }

    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    // ponytail: a decode cannot stop part-way, so a cancelled 50 MP JPEG holds the worker
    // about a second; decode on a thread of its own if previews ever lag the cursor.
    let Ok(mut image) = DynamicImage::from_decoder(decoder) else {
        return Content::Binary { len };
    };
    image.apply_orientation(orientation);
    let (width, height) = (image.width(), image.height());

    let image = if width > MAX_SHOWN_SIDE || height > MAX_SHOWN_SIDE {
        image.thumbnail(MAX_SHOWN_SIDE, MAX_SHOWN_SIDE)
    } else {
        image
    };
    Content::Picture(Picture {
        image,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use std::assert_matches;
    use std::io::Cursor;

    use image::{GenericImageView, Rgb, RgbImage};

    use super::*;

    fn two_tone(width: u32, height: u32) -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |_, y| {
            if y < height / 2 {
                Rgb([255, 0, 0])
            } else {
                Rgb([0, 0, 255])
            }
        }))
    }

    fn encode(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, format).unwrap();
        bytes.into_inner()
    }

    fn load(bytes: &[u8], format: ImageFormat, len: u64) -> Content {
        load_picture(Cursor::new(bytes), format, len)
    }

    fn load_whole(bytes: &[u8], format: ImageFormat) -> Content {
        load(bytes, format, u64::try_from(bytes.len()).unwrap())
    }

    #[test]
    fn sniffs_png_and_jpeg_only() {
        let image = two_tone(4, 4);
        assert_eq!(
            sniff(&encode(&image, ImageFormat::Png)),
            Some(ImageFormat::Png)
        );
        assert_eq!(
            sniff(&encode(&image, ImageFormat::Jpeg)),
            Some(ImageFormat::Jpeg)
        );
        assert_eq!(sniff(&[b"GIF89a".as_slice(), &[0; 16]].concat()), None);
        assert_eq!(sniff(b"hello\n"), None);
    }

    #[test]
    fn decodes_a_png_and_a_jpeg() {
        for format in [ImageFormat::Png, ImageFormat::Jpeg] {
            let bytes = encode(&two_tone(16, 16), format);
            let Content::Picture(picture) = load_whole(&bytes, format) else {
                panic!("{format:?} not a picture");
            };
            assert_eq!((picture.width, picture.height), (16, 16));
            assert_eq!(picture.image.dimensions(), (16, 16));
        }
    }

    #[test]
    fn turns_a_jpeg_upright_by_its_exif_orientation() {
        let tiff: &[u8] = &[
            b'M', b'M', 0, 42, 0, 0, 0, 8, // big-endian header, IFD0 at 8
            0, 1, // one entry
            0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, // Orientation = 6
            0, 0, 0, 0, // no next IFD
        ];
        let exif_segment_length = u16::try_from(2 + 6 + tiff.len()).unwrap().to_be_bytes();
        let jpeg = encode(&two_tone(32, 16), ImageFormat::Jpeg);
        let bytes = [
            &jpeg[..2],
            &[0xff, 0xe1],
            &exif_segment_length,
            b"Exif\0\0",
            tiff,
            &jpeg[2..],
        ]
        .concat();

        let Content::Picture(picture) = load_whole(&bytes, ImageFormat::Jpeg) else {
            panic!("not a picture");
        };
        assert_eq!((picture.width, picture.height), (16, 32));
        assert_eq!(picture.image.dimensions(), (16, 32));
    }

    #[test]
    fn scales_a_large_picture_down_to_fit() {
        let bytes = encode(&two_tone(2048, 16), ImageFormat::Png);
        let Content::Picture(picture) = load_whole(&bytes, ImageFormat::Png) else {
            panic!("not a picture");
        };
        assert_eq!((picture.width, picture.height), (2048, 16));
        assert_eq!(picture.image.dimensions(), (1024, 8));
    }

    #[test]
    fn refuses_a_picture_over_50_mp_by_its_header() {
        let mut bytes = encode(&two_tone(16, 16), ImageFormat::Jpeg);
        let start_of_frame = bytes
            .windows(2)
            .position(|w| w == [0xff, 0xc0])
            .expect("baseline SOF0");
        bytes[start_of_frame + 5..start_of_frame + 7].copy_from_slice(&7000u16.to_be_bytes());
        bytes[start_of_frame + 7..start_of_frame + 9].copy_from_slice(&8000u16.to_be_bytes());

        assert_eq!(
            load_whole(&bytes, ImageFormat::Jpeg),
            Content::TooLarge(Oversize::Pixels {
                width: 8000,
                height: 7000
            })
        );
    }

    #[test]
    fn refuses_a_file_over_50_mib_unread() {
        let bytes = encode(&two_tone(16, 16), ImageFormat::Png);

        assert_eq!(
            load(&bytes, ImageFormat::Png, MAX_PICTURE_BYTES + 1),
            Content::TooLarge(Oversize::Bytes(MAX_PICTURE_BYTES + 1))
        );
        assert_matches!(
            load(&bytes, ImageFormat::Png, MAX_PICTURE_BYTES),
            Content::Picture(_)
        );
    }

    #[test]
    fn a_picture_that_will_not_decode_shows_as_binary() {
        let bytes = [b"\x89PNG\r\n\x1a\n".as_slice(), &[0xab; 32]].concat();

        assert_eq!(
            load(&bytes, ImageFormat::Png, 40),
            Content::Binary { len: 40 }
        );
    }
}
