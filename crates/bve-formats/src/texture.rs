//! Texture loading and exact RGB colour-key alpha processing.
//!
//! openBVE content commonly marks one colour in a texture as transparent (for
//! example pure black on a cut-out tree sprite). This module decodes texture
//! files with the `image` crate into a GPU-ready RGBA8 buffer and applies an
//! **exact** 8-bit RGB colour key, producing a separate cutout mask alongside
//! the alpha channel for renderers that prefer alpha testing or a mask texture.
//!
//! # Layout and invariants
//!
//! * [`TextureImage::rgba`] is always `width * height * 4` bytes in
//!   top-left-origin, row-major order: red, green, blue, alpha per pixel.
//! * [`TextureImage::cutout_mask`] is `width * height` bytes in the same pixel
//!   order: `255` for opaque pixels and `0` for keyed pixels.
//! * The buffers are contiguous and tightly packed. No renderer-specific
//!   packing, stride padding, vertical flip, or coordinate conversion is
//!   performed, so the bytes can be uploaded to the GPU as-is.
//!
//! # Exact colour-key rule
//!
//! A pixel is keyed only when its decoded red, green and blue channels equal
//! [`ColorKey::red`], [`ColorKey::green`] and [`ColorKey::blue`] byte for
//! byte. The comparison is exact: there is no tolerance and no colour-space
//! conversion. The source alpha channel is not part of the comparison and is
//! ignored. Every matching pixel has its alpha set to `0`; every other pixel
//! keeps its RGB **and** alpha bytes unchanged. Consequently a black key does
//! not match near-black pixels such as `(1, 0, 0)`, and a key of
//! `(255, 0, 255)` does not match `(254, 0, 255)`.
//!
//! Existing alpha (for example soft transparency in a PNG or the 1-bit
//! transparency of a GIF) is preserved for non-keyed pixels, so keying does
//! not flatten alpha. A pixel that already has alpha `0` still counts as a
//! match when its RGB equals the key.
//!
//! Applying the same key more than once is idempotent: the alpha channel and
//! cutout mask are unchanged, and the number of RGB matches is reported
//! again. Replacing one key with a different key is not supported: alpha is
//! not reversible, and applying a new key rebuilds the mask from the current
//! RGB bytes (previously keyed pixels remain alpha `0` but are no longer
//! marked in the mask unless they also match the new key).
//!
//! # Animated GIFs
//!
//! A GIF file loads its **first frame** only. Animated textures are not
//! played back, and the decoded image uses the GIF logical screen dimensions
//! with the first frame composited into it.

use std::path::Path;

use image::{DynamicImage, ImageReader};

use crate::error::{FormatError, Result};

/// Path reported by [`decode_texture`] diagnostics when no file path exists.
const IN_MEMORY_PATH: &str = "<memory>";

/// An exact 8-bit RGB colour key used to cut pixels out of a texture.
///
/// Matching is byte-for-byte on the red, green and blue channels and ignores
/// alpha. See the [module documentation](self) for the exact-key rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColorKey {
    /// Red channel value that marks a pixel as keyed.
    pub red: u8,
    /// Green channel value that marks a pixel as keyed.
    pub green: u8,
    /// Blue channel value that marks a pixel as keyed.
    pub blue: u8,
}

impl ColorKey {
    /// Creates a colour key from its red, green and blue channel values.
    #[must_use]
    pub const fn new(red: u8, green: u8, blue: u8) -> Self {
        Self { red, green, blue }
    }

    /// Returns `true` when `rgb` equals this key on all three channels.
    ///
    /// The alpha channel is not part of the comparison.
    #[must_use]
    pub const fn matches_rgb(self, rgb: [u8; 3]) -> bool {
        self.red == rgb[0] && self.green == rgb[1] && self.blue == rgb[2]
    }
}

impl From<[u8; 3]> for ColorKey {
    fn from(rgb: [u8; 3]) -> Self {
        Self::new(rgb[0], rgb[1], rgb[2])
    }
}

/// A decoded texture in GPU-ready form plus its colour-key cutout state.
///
/// `rgba` and `cutout_mask` use the same top-left-origin, row-major pixel
/// order. Both buffers are tightly packed, so they can be uploaded directly
/// without stride or row-flip conversion.
///
/// Values returned by [`load_texture`], [`load_texture_with_key`] and
/// [`decode_texture`] uphold all layout invariants documented on the
/// [module](self) level. The fields are public for renderer integration; code
/// that constructs a `TextureImage` manually is responsible for keeping
/// `rgba.len() == width * height * 4` and `cutout_mask.len() == width * height`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextureImage {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Contiguous top-left-origin, row-major RGBA8 bytes
    /// (`width * height * 4` entries).
    pub rgba: Vec<u8>,
    /// Colour key most recently applied to this image, if any.
    pub color_key: Option<ColorKey>,
    /// Per-pixel cutout mask in the same order as [`TextureImage::rgba`]:
    /// `255` for opaque pixels and `0` for pixels matched by the colour key.
    pub cutout_mask: Vec<u8>,
    /// `true` when at least one pixel matched the applied colour key;
    /// `false` when no key was supplied or the key matched nothing.
    pub uses_cutout: bool,
}

impl TextureImage {
    /// Returns the RGBA bytes at pixel `(x, y)`, or `None` when the coordinate
    /// is outside the image or the RGBA buffer is too short.
    ///
    /// Coordinates are zero-based and measured from the top-left corner:
    /// `x` increases to the right and `y` increases downward.
    #[must_use]
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let row = usize::try_from(y).ok()?;
        let column = usize::try_from(x).ok()?;
        let width = usize::try_from(self.width).ok()?;
        let offset = row
            .checked_mul(width)?
            .checked_add(column)?
            .checked_mul(4)?;
        let end = offset.checked_add(4)?;
        let pixel = self.rgba.get(offset..end)?;
        Some([pixel[0], pixel[1], pixel[2], pixel[3]])
    }

    /// Returns whether at least one pixel of this image is keyed.
    ///
    /// This is the [`uses_cutout`](Self::uses_cutout) flag, which is updated
    /// by [`apply_color_key`](Self::apply_color_key).
    #[must_use]
    pub fn has_cutout(&self) -> bool {
        self.uses_cutout
    }

    /// Applies an exact RGB colour key and reports how many pixels matched.
    ///
    /// Every pixel whose RGB bytes equal `key` (regardless of its current
    /// alpha) gets alpha `0`; all other pixels are left byte-for-byte
    /// unchanged. [`cutout_mask`](Self::cutout_mask) is rebuilt from the
    /// current RGB bytes (`0` for matches, `255` elsewhere),
    /// [`uses_cutout`](Self::uses_cutout) becomes `true` only when at least
    /// one pixel matched, and [`color_key`](Self::color_key) records `key`.
    ///
    /// Applying the same key again changes nothing and reports the same
    /// number of matches, because matching ignores alpha. Applying a
    /// different key rebuilds the mask from scratch; it cannot restore pixels
    /// keyed by the previous key to opaque.
    ///
    /// # Errors
    ///
    /// Returns [`FormatError::InvalidData`] when
    /// `rgba.len() != width * height * 4` (including when the dimensions are
    /// too large to address), because no meaningful mask can be built for
    /// such a buffer.
    pub fn apply_color_key(&mut self, key: ColorKey) -> Result<usize> {
        let Some(expected_len) = checked_rgba_len(self.width, self.height) else {
            return Err(FormatError::invalid_data(format!(
                "texture dimensions {}x{} overflow the address space",
                self.width, self.height
            )));
        };
        if self.rgba.len() != expected_len {
            return Err(FormatError::invalid_data(format!(
                "texture RGBA buffer has {} bytes but {}x{} requires {expected_len}",
                self.rgba.len(),
                self.width,
                self.height
            )));
        }

        let matched = apply_color_key_rgba(&mut self.rgba, key)?;
        let mut cutout_mask = vec![255_u8; expected_len / 4];
        for (mask, pixel) in cutout_mask.iter_mut().zip(self.rgba.chunks_exact(4)) {
            if key.matches_rgb([pixel[0], pixel[1], pixel[2]]) {
                *mask = 0;
            }
        }

        self.cutout_mask = cutout_mask;
        self.color_key = Some(key);
        self.uses_cutout = matched > 0;
        Ok(matched)
    }
}

/// Applies an exact RGB colour key to a raw RGBA8 buffer and reports matches.
///
/// `rgba` must be a multiple of four bytes long, laid out as one
/// `[red, green, blue, alpha]` quadruple per pixel in any consistent pixel
/// order. A pixel matches when its red, green and blue bytes equal `key`
/// exactly; the original alpha byte is ignored. Matching pixels get alpha `0`
/// while their RGB bytes, and every byte of every non-matching pixel, stay
/// unchanged.
///
/// The function is idempotent: applying the same key twice leaves the buffer
/// unchanged after the first call and reports the same match count both
/// times.
///
/// # Errors
///
/// Returns [`FormatError::InvalidData`] when `rgba.len()` is not a multiple
/// of four.
pub fn apply_color_key_rgba(rgba: &mut [u8], key: ColorKey) -> Result<usize> {
    if rgba.len() % 4 != 0 {
        return Err(FormatError::invalid_data(format!(
            "RGBA buffer length {} is not a multiple of 4",
            rgba.len()
        )));
    }

    let mut matched = 0_usize;
    for pixel in rgba.chunks_exact_mut(4) {
        if key.matches_rgb([pixel[0], pixel[1], pixel[2]]) {
            pixel[3] = 0;
            matched += 1;
        }
    }
    Ok(matched)
}

/// Loads a texture from disk without applying a colour key.
///
/// The container format is detected from the file content first, falling back
/// to the path extension through `image`'s [`ImageReader`]. The image is
/// converted to RGBA8 and keeps its original dimensions in top-left-origin,
/// row-major order. GIF files contribute their first frame only. The returned
/// image has `cutout_mask` filled with `255`, `uses_cutout == false` and
/// `color_key == None`.
///
/// # Errors
///
/// Returns [`FormatError::Io`] when the file cannot be opened or read, and
/// [`FormatError::Texture`] when the bytes are not a supported or valid image
/// or decode to a zero-sized image.
pub fn load_texture(path: &Path) -> Result<TextureImage> {
    load_texture_with_key(path, None)
}

/// Loads a texture from disk and optionally applies an exact RGB colour key.
///
/// With `key == None` this is equivalent to [`load_texture`]. With
/// `Some(key)` the decoded RGBA8 image is passed through
/// [`TextureImage::apply_color_key`], so only pixels whose RGB bytes equal the
/// key exactly become transparent. GIF files contribute their first frame
/// only.
///
/// # Errors
///
/// Returns [`FormatError::Io`] when the file cannot be opened or read, and
/// [`FormatError::Texture`] when the bytes are not a supported or valid image
/// or decode to a zero-sized image.
pub fn load_texture_with_key(path: &Path, key: Option<ColorKey>) -> Result<TextureImage> {
    let io_error = |source| FormatError::Io {
        path: path.to_path_buf(),
        source,
    };
    let bytes = std::fs::read(path).map_err(io_error)?;
    let decoded = decode_image(&bytes, path)?;
    texture_from_dynamic(decoded, key, path)
}

/// Loads a texture and applies `(red, green, blue)` as its exact colour key.
///
/// This is a convenience wrapper around [`load_texture_with_key`] with
/// `Some(ColorKey::new(red, green, blue))`. It is the usual entry point for
/// openBVE `Transparent(R,G,B)` colour-key cutouts.
///
/// # Errors
///
/// Returns [`FormatError::Io`] when the file cannot be opened or read, and
/// [`FormatError::Texture`] when the bytes are not a supported or valid image
/// or decode to a zero-sized image.
pub fn load_texture_with_transparent(
    path: &Path,
    red: u8,
    green: u8,
    blue: u8,
) -> Result<TextureImage> {
    load_texture_with_key(path, Some(ColorKey::new(red, green, blue)))
}

/// Decodes a texture from in-memory bytes and optionally applies a colour key.
///
/// The format is guessed from the bytes (for example PNG, BMP, JPEG or GIF);
/// the result is RGBA8 in top-left-origin, row-major order with the decoded
/// dimensions preserved. GIF files contribute their first frame only. When
/// `key` is `None` the returned image has `cutout_mask` filled with `255`,
/// `uses_cutout == false` and `color_key == None`; otherwise the key is
/// applied exactly as described for [`TextureImage::apply_color_key`].
///
/// # Errors
///
/// Returns [`FormatError::Texture`] when the bytes are not a supported or
/// valid image or decode to a zero-sized image. Because there is no file
/// path, the diagnostic uses `<memory>` as its path; use
/// [`load_texture_with_key`] to obtain path-qualified diagnostics.
pub fn decode_texture(bytes: &[u8], key: Option<ColorKey>) -> Result<TextureImage> {
    let path = Path::new(IN_MEMORY_PATH);
    let decoded = decode_image(bytes, path)?;
    texture_from_dynamic(decoded, key, path)
}

/// Converts a decoded `image` value into a [`TextureImage`], optionally keying.
fn texture_from_dynamic(
    image: DynamicImage,
    key: Option<ColorKey>,
    path: &Path,
) -> Result<TextureImage> {
    let width = image.width();
    let height = image.height();
    if width == 0 || height == 0 {
        return Err(FormatError::Texture {
            path: path.to_path_buf(),
            message: format!("decoded image has an invalid zero dimension ({width}x{height})"),
        });
    }

    let rgba = image.into_rgba8().into_raw();
    let Some(expected_len) = checked_rgba_len(width, height) else {
        return Err(FormatError::Texture {
            path: path.to_path_buf(),
            message: format!("image dimensions {width}x{height} are too large to address"),
        });
    };
    if rgba.len() != expected_len {
        return Err(FormatError::Texture {
            path: path.to_path_buf(),
            message: format!(
                "decoded RGBA buffer has {} bytes but {width}x{height} requires {expected_len}",
                rgba.len()
            ),
        });
    }

    let mut texture = TextureImage {
        width,
        height,
        rgba,
        color_key: None,
        cutout_mask: vec![255_u8; expected_len / 4],
        uses_cutout: false,
    };
    if let Some(key) = key {
        texture.apply_color_key(key)?;
    }
    Ok(texture)
}

/// Returns `width * height`, or `None` if that does not fit in `usize`.
fn checked_pixel_count(width: u32, height: u32) -> Option<usize> {
    let width = usize::try_from(width).ok()?;
    let height = usize::try_from(height).ok()?;
    width.checked_mul(height)
}

/// Returns the number of RGBA bytes needed for `width x height`, if addressable.
fn checked_rgba_len(width: u32, height: u32) -> Option<usize> {
    checked_pixel_count(width, height)?.checked_mul(4)
}

fn decode_image(bytes: &[u8], path: &Path) -> Result<DynamicImage> {
    let mut reader = ImageReader::new(std::io::Cursor::new(bytes));
    if let Ok(format) = image::ImageFormat::from_path(path) {
        reader.set_format(format);
    }
    let reader = reader
        .with_guessed_format()
        .map_err(|source| FormatError::Io {
            path: path.to_owned(),
            source,
        })?;
    reader.decode().or_else(|error| {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            if let Some(image) = recover_png(bytes) {
                return Ok(image);
            }
        }
        Err(FormatError::Texture {
            path: path.to_owned(),
            message: format!("failed to decode image: {error}"),
        })
    })
}

// Legacy authoring tools sometimes emitted invalid IDAT checksums. Retain
// decoder limits, require a complete frame and apply colour keys afterwards.
fn recover_png(bytes: &[u8]) -> Option<DynamicImage> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.ignore_checksums(true);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let size = reader.output_buffer_size()?;
    if size > 256 * 1024 * 1024 {
        return None;
    }
    let mut data = vec![0; size];
    let frame = reader.next_frame(&mut data).ok()?;
    data.truncate(frame.buffer_size());
    let (w, h) = (frame.width, frame.height);
    Some(match frame.color_type {
        png::ColorType::Rgb => DynamicImage::ImageRgb8(image::RgbImage::from_raw(w, h, data)?),
        png::ColorType::Rgba => DynamicImage::ImageRgba8(image::RgbaImage::from_raw(w, h, data)?),
        png::ColorType::Grayscale => {
            DynamicImage::ImageLuma8(image::GrayImage::from_raw(w, h, data)?)
        }
        png::ColorType::GrayscaleAlpha => {
            DynamicImage::ImageLumaA8(image::GrayAlphaImage::from_raw(w, h, data)?)
        }
        png::ColorType::Indexed => return None,
    })
}

#[test]
fn recovers_idat_crc_before_exact_keying() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_fn(2, 1, |x, _| image::Rgb([x as u8, 2, 3]))
        .write_to(&mut bytes, image::ImageFormat::Png)?;
    let mut data = bytes.into_inner();
    let id = data
        .windows(4)
        .position(|w| w == b"IDAT")
        .ok_or("missing IDAT")?;
    let length = u32::from_be_bytes(data[id - 4..id].try_into()?) as usize;
    data[id + 4 + length] ^= 1;
    assert!(image::load_from_memory(&data).is_err());
    let image = decode_texture(&data, Some(ColorKey::new(0, 2, 3)))?;
    assert_eq!(image.rgba, [0, 2, 3, 0, 1, 2, 3, 255]);
    Ok(())
}
