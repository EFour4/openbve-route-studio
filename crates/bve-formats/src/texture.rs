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

use image::{DynamicImage, ImageFormat};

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
/// The decoder checks the file signature before trying the path extension.
/// It also recognizes legacy BMP and DDS headers and checks for TGA data
/// when no signature matches. The image is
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
    load_texture_diagnostic(path, key).map(|(img, _)| img)
}

/// Decodes a disk texture and reports any successful format override or
/// legacy repair. The same read supplies the decoder and the diagnostic.
///
/// # Errors
///
/// Returns the same file and image errors as [`load_texture_with_key`].
pub fn load_texture_diagnostic(
    path: &Path,
    key: Option<ColorKey>,
) -> Result<(TextureImage, Option<String>)> {
    let io_error = |source| FormatError::Io {
        path: path.to_path_buf(),
        source,
    };
    let bytes = std::fs::read(path).map_err(io_error)?;
    let (decoded, reason) = decode_image(&bytes, path)?;
    Ok((texture_from_dynamic(decoded, key, path)?, reason))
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
    let (decoded, _) = decode_image(bytes, path)?;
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

fn decode_image(bytes: &[u8], path: &Path) -> Result<(DynamicImage, Option<String>)> {
    let guessed = image::guess_format(bytes).ok();
    if guessed == Some(ImageFormat::Dds) {
        if let Some(decoded) = legacy_dds(bytes) {
            return Ok((decoded, Some("legacy DDS".into())));
        }
    }
    image::load_from_memory(bytes)
        .map(|image| {
            let reason = guessed
                .filter(|format| {
                    path != Path::new(IN_MEMORY_PATH)
                        && ImageFormat::from_path(path).ok() != Some(*format)
                })
                .map(|format| format!("magic bytes identify {format:?}"));
            (image, reason)
        })
        .or_else(|error| {
            let recovered = match guessed {
                Some(ImageFormat::Png) => recover_png(bytes),
                Some(ImageFormat::Bmp) => recover_bmp(bytes),
                _ => None,
            };
            if let Some(image) = recovered {
                return Ok((image, Some("legacy PNG/BMP repair".into())));
            }
            if let Ok(format) = ImageFormat::from_path(path) {
                if Some(format) != guessed {
                    if let Ok(image) = image::load_from_memory_with_format(bytes, format) {
                        return Ok((image, Some(format!("extension selected {format:?}"))));
                    }
                }
            }
            // TGA lacks a reliable signature. Restrict the last resort to plausible headers.
            if guessed.is_none()
                && bytes.len() >= 18
                && bytes[1] <= 1
                && matches!(bytes[2],1..=3|9..=11)
                && matches!(bytes[16], 8 | 15 | 16 | 24 | 32)
            {
                if let Ok(image) = image::load_from_memory_with_format(bytes, ImageFormat::Tga) {
                    return Ok((image, Some("TGA header".into())));
                }
            }
            Err(FormatError::Texture {
                path: path.to_owned(),
                message: format!("failed to decode image: {error}"),
            })
        })
}

fn word(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

// Keep image's paletted, bitfields, RLE and top-down decoders. Repair only
// inconsistent Windows DIB metadata, never rewrite the author's file.
fn recover_bmp(bytes: &[u8]) -> Option<DynamicImage> {
    let dib = word(bytes, 14)?;
    if !matches!(dib, 40 | 52 | 56 | 108 | 124) || bytes.len() < 54 {
        return None;
    }
    let bits = u16::from_le_bytes([bytes[28], bytes[29]]) as u32;
    let compression = word(bytes, 30)?;
    let mut fixed = bytes.to_vec();
    let mut first = 14 + dib;
    if matches!(bits, 1 | 4 | 8) {
        let count = word(bytes, 46)?;
        let limit = 1 << bits;
        let colors = if count == 0 { limit } else { count.min(limit) };
        fixed[46..50].copy_from_slice(&colors.to_le_bytes());
        first += 4 * colors;
    } else if compression == 3 && dib == 40 {
        first += 12
    }
    let mut offset = word(bytes, 10)?;
    if offset < first || offset as usize >= bytes.len() {
        offset = first
    }
    if matches!(compression, 0 | 3) {
        let row = word(bytes, 18)?
            .checked_mul(bits)?
            .div_ceil(32)
            .checked_mul(4)?;
        let size = row.checked_mul((word(bytes, 22)? as i32).unsigned_abs())?;
        let last = u32::try_from(bytes.len()).ok()?.checked_sub(size)?;
        if last < first {
            return None;
        }
        if offset > last || word(bytes, 10)? < first {
            offset = last
        }
        fixed[34..38].copy_from_slice(&size.to_le_bytes());
    }
    fixed[10..14].copy_from_slice(&offset.to_le_bytes());
    image::load_from_memory_with_format(&fixed, ImageFormat::Bmp).ok()
}

// Decode the top mip. The standard DXT decoder expects whole 4x4 blocks
// and emits RGB for BC1, so crop padding and restore transparent selectors.
fn legacy_dds(bytes: &[u8]) -> Option<DynamicImage> {
    if word(bytes, 4)? != 124 || word(bytes, 76)? != 32 {
        return None;
    }
    let (w, h) = (word(bytes, 16)?, word(bytes, 12)?);
    if w == 0 || h == 0 || checked_rgba_len(w, h)? > 256 * 1024 * 1024 {
        return None;
    }
    let flags = word(bytes, 80)?;
    if flags & 4 != 0 {
        let (start, bc1) = match bytes.get(84..88)? {
            b"DXT1" => (128, true),
            b"DXT3" | b"DXT5" => (128, false),
            b"DX10" => match word(bytes, 128)? {
                70..=72 => (148, true),
                73..=78 => (148, false),
                _ => return None,
            },
            _ => return None,
        };
        let (cols, rows) = (w.div_ceil(4), h.div_ceil(4));
        let len = (cols * rows) as usize * if bc1 { 8 } else { 16 };
        let mut padded = bytes.get(..start + len)?.to_vec();
        padded[12..16].copy_from_slice(&(rows * 4).to_le_bytes());
        padded[16..20].copy_from_slice(&(cols * 4).to_le_bytes());
        let mut img = image::load_from_memory_with_format(&padded, ImageFormat::Dds)
            .ok()?
            .into_rgba8();
        if bc1 {
            for (i, b) in padded[start..].chunks_exact(8).enumerate() {
                if u16::from_le_bytes([b[0], b[1]]) <= u16::from_le_bytes([b[2], b[3]]) {
                    let selectors = word(b, 4)?;
                    for j in 0..16 {
                        if (selectors >> (2 * j)) & 3 == 3 {
                            img.get_pixel_mut(
                                i as u32 % cols * 4 + j % 4,
                                i as u32 / cols * 4 + j / 4,
                            )[3] = 0;
                        }
                    }
                }
            }
        }
        return Some(DynamicImage::ImageRgba8(img).crop_imm(0, 0, w, h));
    }
    if flags & 0x40 == 0 {
        return None;
    }
    let size = match word(bytes, 88)? {
        16 => 2,
        24 => 3,
        32 => 4,
        _ => return None,
    };
    let masks = [
        word(bytes, 92)?,
        word(bytes, 96)?,
        word(bytes, 100)?,
        word(bytes, 104)?,
    ];
    let row = w as usize * size;
    let pitch = if word(bytes, 8)? & 8 != 0 {
        row.max(word(bytes, 20)? as usize)
    } else {
        row
    };
    let data = bytes.get(128..)?.get(..pitch.checked_mul(h as usize)?)?;
    let img = image::RgbaImage::from_fn(w, h, |x, y| {
        let i = y as usize * pitch + x as usize * size;
        let mut pixel = [0; 4];
        pixel[..size].copy_from_slice(&data[i..i + size]);
        let raw = u32::from_le_bytes(pixel);
        image::Rgba(masks.map(|mask| {
            if mask == 0 {
                return 255;
            }
            let shift = mask.trailing_zeros();
            let max = (mask >> shift) as u64;
            ((((raw & mask) >> shift) as u64 * 255 + max / 2) / max) as u8
        }))
    });
    Some(DynamicImage::ImageRgba8(img))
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

#[test]
fn magic_bmp_and_dds() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("legacy.png");
    for format in [
        ImageFormat::Jpeg,
        ImageFormat::Tiff,
        ImageFormat::Tga,
        ImageFormat::Bmp,
    ] {
        let mut data = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(4, 2, image::Rgb([255, 0, 0])).write_to(&mut data, format)?;
        let mut bytes = data.into_inner();
        if format == ImageFormat::Bmp {
            bytes[10..14].copy_from_slice(&999u32.to_le_bytes());
            bytes[22..26].copy_from_slice(&(-2i32).to_le_bytes());
            bytes[34..38].fill(255);
        }
        std::fs::write(&file, bytes)?;
        let (img, reason) = load_texture_diagnostic(&file, None)?;
        assert!(reason.is_some());
        assert_eq!((img.width, img.height), (4, 2));
        assert!(img.rgba[0] > 245);
    }
    let mut dds = vec![0; 144];
    dds[..4].copy_from_slice(b"DDS ");
    for (i, v) in [
        (4, 124u32),
        (8, 0x1007),
        (12, 1),
        (16, 1),
        (76, 32),
        (80, 0x41),
        (88, 32),
        (92, 0xff0000),
        (96, 0xff00),
        (100, 255),
        (104, 0xff000000),
        (108, 0x1000),
        (128, 0x80010203),
    ] {
        dds[i..i + 4].copy_from_slice(&v.to_le_bytes());
    }
    assert_eq!(decode_texture(&dds, None)?.rgba, [1, 2, 3, 128]);
    dds[80] = 4;
    for code in [b"DXT1", b"DXT3", b"DXT5"] {
        dds[84..88].copy_from_slice(code);
        dds[128..].fill(255);
        let img = decode_texture(&dds, None)?;
        assert_eq!(img.rgba.len(), 4);
        assert_eq!(img.rgba[3], if code == b"DXT1" { 0 } else { 255 });
    }
    Ok(())
}
