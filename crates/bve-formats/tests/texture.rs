//! Integration tests for texture decoding and exact RGB colour-key cutouts.

use std::fs;
use std::io::Cursor;
use std::path::Path;

use bve_formats::texture::{
    apply_color_key_rgba, decode_texture, load_texture, load_texture_with_key,
    load_texture_with_transparent, ColorKey, TextureImage,
};
use bve_formats::FormatError;
use image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
use image::{
    AnimationDecoder, Delay, Frame, GrayImage, ImageFormat, Luma, Rgb, RgbImage, RgbaImage,
};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// Builds an RGBA image from row-major, top-left-origin pixel quadruples.
fn rgba_image(width: u32, height: u32, pixels: &[[u8; 4]]) -> TestResult<RgbaImage> {
    let expected = usize::try_from(width)?
        .checked_mul(usize::try_from(height)?)
        .ok_or("texture dimensions overflow")?;
    if pixels.len() != expected {
        return Err(format!(
            "expected {expected} pixels for {width}x{height}, got {}",
            pixels.len()
        )
        .into());
    }
    match RgbaImage::from_raw(width, height, pixels.concat()) {
        Some(image) => Ok(image),
        None => Err("pixel buffer does not match the given dimensions".into()),
    }
}

/// Saves row-major pixel quadruples as a PNG file.
fn save_png(path: &Path, width: u32, height: u32, pixels: &[[u8; 4]]) -> TestResult {
    rgba_image(width, height, pixels)?.save(path)?;
    Ok(())
}

/// Encodes row-major pixel quadruples as an in-memory PNG.
fn png_bytes(width: u32, height: u32, pixels: &[[u8; 4]]) -> TestResult<Vec<u8>> {
    let image = rgba_image(width, height, pixels)?;
    let mut cursor = Cursor::new(Vec::new());
    image.write_to(&mut cursor, ImageFormat::Png)?;
    Ok(cursor.into_inner())
}

/// Writes one or more full-size frames as an animated GIF (first frame first).
fn save_gif_frames(path: &Path, frames: &[RgbaImage]) -> TestResult {
    let file = fs::File::create(path)?;
    let mut encoder = GifEncoder::new(file);
    encoder.set_repeat(Repeat::Infinite)?;
    for frame in frames {
        encoder.encode_frame(Frame::from_parts(
            frame.clone(),
            0,
            0,
            Delay::from_numer_denom_ms(100, 1),
        ))?;
    }
    drop(encoder);
    Ok(())
}

/// Asserts that a decoded opaque pixel is within `tolerance` of `expected`.
fn assert_rgb_close(pixel: [u8; 4], expected: [u8; 3], tolerance: u8) -> TestResult {
    assert_eq!(pixel[3], 255, "expected an opaque pixel");
    for (channel, (actual, expected)) in pixel[..3].iter().zip(expected.iter()).enumerate() {
        let difference = actual.abs_diff(*expected);
        if difference > tolerance {
            return Err(format!(
                "channel {channel}: decoded {actual} differs from expected {expected} by \
                 {difference} (tolerance {tolerance})"
            )
            .into());
        }
    }
    Ok(())
}

#[test]
fn color_key_construction_and_exact_matching() -> TestResult {
    let key = ColorKey::new(12, 34, 56);
    assert_eq!(key.red, 12);
    assert_eq!(key.green, 34);
    assert_eq!(key.blue, 56);
    assert_eq!(ColorKey::from([12, 34, 56]), key);

    assert!(key.matches_rgb([12, 34, 56]));
    assert!(
        !key.matches_rgb([11, 34, 56]),
        "red near-miss must not match"
    );
    assert!(
        !key.matches_rgb([12, 33, 56]),
        "green near-miss must not match"
    );
    assert!(
        !key.matches_rgb([12, 34, 55]),
        "blue near-miss must not match"
    );
    assert!(!key.matches_rgb([56, 34, 12]), "channel order matters");

    let black = ColorKey::new(0, 0, 0);
    assert!(black.matches_rgb([0, 0, 0]));
    assert!(!black.matches_rgb([1, 0, 0]));
    assert!(!black.matches_rgb([0, 1, 0]));
    assert!(!black.matches_rgb([0, 0, 1]));

    let white = ColorKey::new(255, 255, 255);
    assert!(white.matches_rgb([255, 255, 255]));
    assert!(!white.matches_rgb([255, 255, 254]));
    assert!(!white.matches_rgb([254, 255, 255]));
    assert!(!white.matches_rgb([255, 254, 255]));
    Ok(())
}

#[test]
fn loads_png_with_alpha_and_top_left_row_major_layout() -> TestResult {
    let pixels = [
        [255, 0, 0, 255],
        [0, 255, 0, 128],
        [0, 0, 255, 64],
        [12, 34, 56, 0],
        [200, 100, 50, 200],
        [1, 2, 3, 4],
    ];
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("sample.png");
    save_png(&path, 3, 2, &pixels)?;

    let texture = load_texture(&path)?;
    assert_eq!((texture.width, texture.height), (3, 2));
    assert_eq!(texture.rgba, pixels.concat());
    assert_eq!(texture.cutout_mask, vec![255; 6]);
    assert_eq!(texture.color_key, None);
    assert!(!texture.uses_cutout);
    assert!(!texture.has_cutout());

    // Top-left origin: row 0 then row 1, left to right.
    assert_eq!(texture.pixel(0, 0), Some([255, 0, 0, 255]));
    assert_eq!(texture.pixel(1, 0), Some([0, 255, 0, 128]));
    assert_eq!(
        texture.pixel(2, 0),
        Some([0, 0, 255, 64]),
        "PNG alpha preserved"
    );
    assert_eq!(
        texture.pixel(0, 1),
        Some([12, 34, 56, 0]),
        "fully transparent PNG pixel preserved"
    );
    assert_eq!(texture.pixel(1, 1), Some([200, 100, 50, 200]));
    assert_eq!(texture.pixel(2, 1), Some([1, 2, 3, 4]));

    // Out-of-bounds coordinates return None.
    assert_eq!(texture.pixel(3, 0), None);
    assert_eq!(texture.pixel(0, 2), None);
    assert_eq!(texture.pixel(3, 2), None);
    assert_eq!(texture.pixel(u32::MAX, 0), None);
    assert_eq!(texture.pixel(0, u32::MAX), None);
    assert_eq!(texture.pixel(u32::MAX, u32::MAX), None);
    Ok(())
}

#[test]
fn loads_bmp_with_exact_pixels() -> TestResult {
    let pixels = [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [255, 255, 0, 255],
        [12, 34, 56, 255],
        [200, 150, 100, 255],
    ];
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("sample.bmp");
    rgba_image(3, 2, &pixels)?.save(&path)?;

    let texture = load_texture(&path)?;
    assert_eq!((texture.width, texture.height), (3, 2));
    assert_eq!(texture.rgba, pixels.concat());
    assert_eq!(texture.cutout_mask, vec![255; 6]);
    assert_eq!(texture.color_key, None);
    assert!(!texture.uses_cutout);
    assert_eq!(texture.pixel(0, 0), Some([255, 0, 0, 255]));
    assert_eq!(texture.pixel(2, 1), Some([200, 150, 100, 255]));
    Ok(())
}

#[test]
fn loads_single_frame_gif_with_exact_pixels() -> TestResult {
    let pixels = [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [255, 255, 0, 255],
        [0, 255, 255, 255],
        [12, 34, 56, 255],
    ];
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("sample.gif");
    save_gif_frames(&path, &[rgba_image(3, 2, &pixels)?])?;

    let texture = load_texture(&path)?;
    assert_eq!((texture.width, texture.height), (3, 2));
    assert_eq!(texture.rgba, pixels.concat());
    assert_eq!(texture.cutout_mask, vec![255; 6]);
    assert_eq!(texture.color_key, None);
    assert!(!texture.uses_cutout);
    assert_eq!(texture.pixel(0, 0), Some([255, 0, 0, 255]));
    assert_eq!(texture.pixel(2, 1), Some([12, 34, 56, 255]));
    Ok(())
}

#[test]
fn gif_transparency_is_preserved_for_non_keyed_pixels() -> TestResult {
    let pixels = [[255, 0, 0, 255], [0, 255, 0, 0], [0, 0, 255, 255]];
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("transparent.gif");
    save_gif_frames(&path, &[rgba_image(3, 1, &pixels)?])?;

    let mut texture = load_texture(&path)?;
    assert_eq!((texture.width, texture.height), (3, 1));
    assert_eq!(texture.pixel(0, 0), Some([255, 0, 0, 255]));
    assert_eq!(texture.pixel(2, 0), Some([0, 0, 255, 255]));
    let transparent = texture
        .pixel(1, 0)
        .ok_or("transparent GIF pixel must be in bounds")?;
    assert_eq!(transparent[3], 0, "GIF transparent index must stay alpha 0");
    assert_eq!(
        texture.cutout_mask,
        vec![255; 3],
        "source transparency must not be mistaken for a colour-key cutout"
    );
    assert!(!texture.uses_cutout);

    // Keying an unrelated colour must leave the GIF's own alpha untouched.
    let matched = texture.apply_color_key(ColorKey::new(255, 0, 0))?;
    assert_eq!(matched, 1);
    assert_eq!(texture.cutout_mask, vec![0, 255, 255]);
    assert_eq!(
        texture.pixel(1, 0).map(|pixel| pixel[3]),
        Some(0),
        "non-keyed GIF alpha stays 0"
    );
    assert_eq!(texture.pixel(2, 0), Some([0, 0, 255, 255]));
    assert!(texture.uses_cutout);
    Ok(())
}

#[test]
fn loads_only_the_first_frame_of_an_animated_gif() -> TestResult {
    let first = [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [255, 255, 0, 255],
    ];
    let second = [
        [10, 20, 30, 255],
        [40, 50, 60, 255],
        [70, 80, 90, 255],
        [100, 110, 120, 255],
    ];
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("animated.gif");
    save_gif_frames(
        &path,
        &[rgba_image(2, 2, &first)?, rgba_image(2, 2, &second)?],
    )?;

    // Confirm the generated file really carries two frames.
    let gif_bytes = fs::read(&path)?;
    let decoder = GifDecoder::new(Cursor::new(&gif_bytes))?;
    let frames = decoder.into_frames().collect_frames()?;
    assert_eq!(frames.len(), 2, "test GIF must contain two frames");

    let texture = load_texture(&path)?;
    assert_eq!((texture.width, texture.height), (2, 2));
    assert_eq!(texture.rgba, first.concat(), "first frame must win");
    assert_eq!(texture.cutout_mask, vec![255; 4]);
    assert!(!texture.uses_cutout);

    // In-memory decoding follows the same first-frame rule.
    let decoded = decode_texture(&gif_bytes, None)?;
    assert_eq!(decoded, texture);
    Ok(())
}

#[test]
fn loads_jpeg_with_dimensions_and_approximate_colours() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("photo.jpg");
    let rgb = RgbImage::from_fn(16, 8, |x, _| {
        if x < 8 {
            Rgb([200, 40, 20])
        } else {
            Rgb([20, 80, 200])
        }
    });
    rgb.save(&path)?;

    let texture = load_texture(&path)?;
    assert_eq!((texture.width, texture.height), (16, 8));
    assert_eq!(texture.rgba.len(), 16 * 8 * 4);
    assert!(
        texture.rgba.chunks_exact(4).all(|pixel| pixel[3] == 255),
        "JPEG has no alpha channel, so every decoded pixel must be opaque"
    );
    assert_eq!(texture.cutout_mask, vec![255; 16 * 8]);
    assert_eq!(texture.color_key, None);
    assert!(!texture.uses_cutout);

    // JPEG is lossy: compare against the source colours with a tolerance and
    // sample away from the block boundary.
    let left = texture
        .pixel(2, 4)
        .ok_or("left JPEG sample must be in bounds")?;
    assert_rgb_close(left, [200, 40, 20], 40)?;
    let right = texture
        .pixel(13, 4)
        .ok_or("right JPEG sample must be in bounds")?;
    assert_rgb_close(right, [20, 80, 200], 40)?;
    assert!(left[0] > left[2], "left block should remain reddish");
    assert!(right[2] > right[0], "right block should remain bluish");
    Ok(())
}

#[test]
fn converts_grayscale_png_to_rgba8() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("gray.png");
    let gray = GrayImage::from_fn(2, 1, |x, _| if x == 0 { Luma([0]) } else { Luma([200]) });
    gray.save(&path)?;

    let texture = load_texture(&path)?;
    assert_eq!((texture.width, texture.height), (2, 1));
    assert_eq!(texture.rgba, vec![0, 0, 0, 255, 200, 200, 200, 255]);
    assert_eq!(texture.cutout_mask, vec![255, 255]);
    assert!(!texture.uses_cutout);
    Ok(())
}

#[test]
fn load_texture_sniffs_content_before_extension() -> TestResult {
    let input = [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [9, 8, 7, 255],
    ];
    let dir = tempfile::tempdir()?;

    // A PNG whose extension is unknown still loads by magic-byte sniffing.
    let png_source = dir.path().join("source.png");
    save_png(&png_source, 2, 2, &input)?;
    let unknown_extension = dir.path().join("texture.dat");
    fs::copy(&png_source, &unknown_extension)?;
    let from_png = load_texture(&unknown_extension)?;
    assert_eq!(from_png.rgba, input.concat());

    // BMP bytes behind a misleading `.png` extension are still recognised.
    let bmp_source = dir.path().join("source.bmp");
    rgba_image(2, 2, &input)?.save(&bmp_source)?;
    let misleading_extension = dir.path().join("actually-a-bmp.png");
    fs::copy(&bmp_source, &misleading_extension)?;
    let from_bmp = load_texture(&misleading_extension)?;
    assert_eq!(from_bmp.rgba, input.concat());
    Ok(())
}

#[test]
fn exact_color_key_only_changes_matching_rgb_pixels() -> TestResult {
    let input: [[u8; 4]; 16] = [
        [255, 0, 255, 255],
        [255, 0, 255, 128],
        [255, 0, 255, 0],
        [255, 0, 255, 1],
        [254, 0, 255, 255],
        [255, 1, 255, 255],
        [255, 0, 254, 255],
        [255, 0, 254, 128],
        [255, 255, 255, 255],
        [255, 0, 0, 255],
        [0, 255, 255, 255],
        [0, 0, 0, 255],
        [0, 0, 0, 128],
        [128, 0, 128, 64],
        [255, 0, 254, 0],
        [0, 0, 0, 0],
    ];
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("keyed.png");
    save_png(&path, 4, 4, &input)?;

    let mut texture = load_texture(&path)?;
    assert_eq!(texture.rgba, input.concat());
    assert_eq!(texture.cutout_mask, vec![255; 16]);
    assert!(!texture.uses_cutout);

    let key = ColorKey::new(255, 0, 255);
    let matched = texture.apply_color_key(key)?;
    assert_eq!(
        matched, 4,
        "only the four exact magenta pixels should match"
    );
    assert_eq!(texture.color_key, Some(key));
    assert!(texture.uses_cutout);
    assert!(texture.has_cutout());

    for y in 0..4_u32 {
        for x in 0..4_u32 {
            let index = usize::try_from(y * 4 + x)?;
            let expected_alpha = if index < 4 { 0 } else { input[index][3] };
            assert_eq!(
                texture.pixel(x, y),
                Some([
                    input[index][0],
                    input[index][1],
                    input[index][2],
                    expected_alpha
                ]),
                "pixel ({x}, {y})"
            );
            assert_eq!(
                texture.cutout_mask[index],
                if index < 4 { 0 } else { 255 },
                "mask at ({x}, {y})"
            );
        }
    }

    // Exact matches with every original alpha value, including already
    // transparent pixels (matching ignores alpha).
    assert_eq!(texture.pixel(0, 0), Some([255, 0, 255, 0]));
    assert_eq!(texture.pixel(1, 0), Some([255, 0, 255, 0]));
    assert_eq!(texture.pixel(2, 0), Some([255, 0, 255, 0]));
    assert_eq!(texture.pixel(3, 0), Some([255, 0, 255, 0]));

    // Near misses along each channel keep their bytes, including alpha.
    assert_eq!(texture.pixel(0, 1), Some([254, 0, 255, 255]));
    assert_eq!(texture.pixel(1, 1), Some([255, 1, 255, 255]));
    assert_eq!(texture.pixel(2, 1), Some([255, 0, 254, 255]));
    assert_eq!(texture.pixel(3, 1), Some([255, 0, 254, 128]));
    assert_eq!(texture.pixel(0, 2), Some([255, 255, 255, 255]));
    assert_eq!(texture.pixel(1, 2), Some([255, 0, 0, 255]));
    assert_eq!(texture.pixel(2, 2), Some([0, 255, 255, 255]));
    assert_eq!(texture.pixel(3, 2), Some([0, 0, 0, 255]));
    assert_eq!(texture.pixel(0, 3), Some([0, 0, 0, 128]));
    assert_eq!(texture.pixel(1, 3), Some([128, 0, 128, 64]));
    assert_eq!(texture.pixel(2, 3), Some([255, 0, 254, 0]));
    assert_eq!(texture.pixel(3, 3), Some([0, 0, 0, 0]));
    Ok(())
}

#[test]
fn black_color_key_matches_only_pure_black() -> TestResult {
    let input = [
        [0, 0, 0, 255],
        [0, 0, 0, 64],
        [1, 0, 0, 255],
        [0, 1, 0, 255],
        [0, 0, 1, 255],
        [0, 0, 0, 0],
        [16, 16, 16, 255],
        [255, 255, 255, 255],
    ];
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("black-key.png");
    save_png(&path, 4, 2, &input)?;

    let mut texture = load_texture(&path)?;
    let key = ColorKey::new(0, 0, 0);
    let matched = texture.apply_color_key(key)?;
    assert_eq!(matched, 3, "only pure black pixels, never near-black ones");
    assert_eq!(texture.color_key, Some(key));
    assert!(texture.uses_cutout);
    assert!(texture.has_cutout());

    assert_eq!(texture.pixel(0, 0), Some([0, 0, 0, 0]));
    assert_eq!(
        texture.pixel(1, 0),
        Some([0, 0, 0, 0]),
        "alpha 64 becomes 0 when keyed"
    );
    assert_eq!(
        texture.pixel(2, 0),
        Some([1, 0, 0, 255]),
        "near-black red is untouched"
    );
    assert_eq!(
        texture.pixel(3, 0),
        Some([0, 1, 0, 255]),
        "near-black green is untouched"
    );
    assert_eq!(
        texture.pixel(0, 1),
        Some([0, 0, 1, 255]),
        "near-black blue is untouched"
    );
    assert_eq!(
        texture.pixel(1, 1),
        Some([0, 0, 0, 0]),
        "already-transparent black still matches"
    );
    assert_eq!(texture.pixel(2, 1), Some([16, 16, 16, 255]));
    assert_eq!(texture.pixel(3, 1), Some([255, 255, 255, 255]));

    assert_eq!(texture.cutout_mask, vec![0, 0, 255, 255, 255, 0, 255, 255]);
    Ok(())
}

#[test]
fn apply_color_key_rgba_matches_exact_rgb_and_ignores_alpha() -> TestResult {
    let original = [
        [10, 20, 30, 255],
        [10, 20, 30, 0],
        [10, 20, 31, 255],
        [11, 20, 30, 255],
        [10, 21, 30, 128],
        [10, 20, 30, 77],
    ];
    let key = ColorKey::new(10, 20, 30);
    let mut rgba = original.concat();

    let first = apply_color_key_rgba(&mut rgba, key)?;
    assert_eq!(first, 3);
    let expected = [
        [10, 20, 30, 0],
        [10, 20, 30, 0],
        [10, 20, 31, 255],
        [11, 20, 30, 255],
        [10, 21, 30, 128],
        [10, 20, 30, 0],
    ]
    .concat();
    assert_eq!(
        rgba, expected,
        "RGB bytes stay, keyed alpha becomes 0, others untouched"
    );

    // Applying the same key again is idempotent but still reports the matches.
    let second = apply_color_key_rgba(&mut rgba, key)?;
    assert_eq!(second, 3);
    assert_eq!(rgba, expected);
    Ok(())
}

#[test]
fn applying_the_same_color_key_twice_is_idempotent() -> TestResult {
    let input = [
        [255, 0, 255, 255],
        [255, 0, 255, 96],
        [254, 0, 255, 200],
        [0, 0, 0, 255],
    ];
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("twice.png");
    save_png(&path, 2, 2, &input)?;

    let mut texture = load_texture(&path)?;
    let key = ColorKey::new(255, 0, 255);
    let first = texture.apply_color_key(key)?;
    let after_first = texture.clone();
    let second = texture.apply_color_key(key)?;

    assert_eq!(first, 2);
    assert_eq!(
        second, 2,
        "matches are counted on RGB even after alpha became 0"
    );
    assert_eq!(
        texture, after_first,
        "second application must change nothing"
    );
    assert_eq!(texture.pixel(0, 0), Some([255, 0, 255, 0]));
    assert_eq!(texture.pixel(1, 0), Some([255, 0, 255, 0]));
    assert_eq!(texture.pixel(0, 1), Some([254, 0, 255, 200]));
    assert_eq!(texture.cutout_mask, vec![0, 0, 255, 255]);
    assert!(texture.uses_cutout);
    Ok(())
}

#[test]
fn load_texture_with_key_and_transparent_convenience() -> TestResult {
    let input = [
        [0, 255, 0, 255],
        [0, 255, 0, 50],
        [0, 255, 1, 255],
        [30, 40, 50, 77],
    ];
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("green-key.png");
    save_png(&path, 4, 1, &input)?;

    let plain = load_texture(&path)?;
    assert_eq!(plain.rgba, input.concat());
    assert_eq!(plain.color_key, None);
    assert!(!plain.uses_cutout);

    let key = ColorKey::new(0, 255, 0);
    let keyed = load_texture_with_key(&path, Some(key))?;
    assert_eq!((keyed.width, keyed.height), (4, 1));
    assert_eq!(keyed.pixel(0, 0), Some([0, 255, 0, 0]));
    assert_eq!(
        keyed.pixel(1, 0),
        Some([0, 255, 0, 0]),
        "semi-transparent match becomes alpha 0"
    );
    assert_eq!(
        keyed.pixel(2, 0),
        Some([0, 255, 1, 255]),
        "near miss keeps alpha and RGB"
    );
    assert_eq!(
        keyed.pixel(3, 0),
        Some([30, 40, 50, 77]),
        "unrelated pixel keeps alpha"
    );
    assert_eq!(keyed.cutout_mask, vec![0, 0, 255, 255]);
    assert!(keyed.uses_cutout);
    assert!(keyed.has_cutout());
    assert_eq!(keyed.color_key, Some(key));

    let mut manual = plain.clone();
    let matched = manual.apply_color_key(key)?;
    assert_eq!(matched, 2);
    assert_eq!(keyed, manual);

    let transparent = load_texture_with_transparent(&path, 0, 255, 0)?;
    assert_eq!(transparent, keyed);

    let no_key = load_texture_with_key(&path, None)?;
    assert_eq!(no_key, plain);
    assert_eq!(no_key.color_key, None);
    assert!(!no_key.uses_cutout);
    Ok(())
}

#[test]
fn no_match_color_key_leaves_cutout_flags_false() -> TestResult {
    let input = [
        [1, 2, 3, 255],
        [4, 5, 6, 128],
        [7, 8, 9, 0],
        [10, 11, 12, 255],
    ];
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("no-match.png");
    save_png(&path, 4, 1, &input)?;

    let plain = load_texture(&path)?;
    let key = ColorKey::new(200, 100, 50);
    let mut keyed = load_texture_with_key(&path, Some(key))?;

    assert_eq!(
        keyed.rgba,
        input.concat(),
        "no pixel may change without a match"
    );
    assert_eq!(keyed.cutout_mask, vec![255; 4]);
    assert!(!keyed.uses_cutout);
    assert!(!keyed.has_cutout());
    assert_eq!(
        keyed.color_key,
        Some(key),
        "the applied key is still recorded"
    );

    let matched = keyed.apply_color_key(key)?;
    assert_eq!(matched, 0);
    assert_eq!(keyed.rgba, plain.rgba);
    assert_eq!(keyed.cutout_mask, vec![255; 4]);
    assert!(!keyed.uses_cutout);
    assert!(!keyed.has_cutout());
    Ok(())
}

#[test]
fn apply_color_key_rebuilds_a_stale_mask_and_flags() -> TestResult {
    // A manually built texture with a deliberately stale mask: applying a
    // non-matching key must rebuild the mask and clear the cutout flags.
    let mut texture = TextureImage {
        width: 2,
        height: 1,
        rgba: vec![1, 2, 3, 255, 4, 5, 6, 255],
        color_key: None,
        cutout_mask: vec![0, 0],
        uses_cutout: true,
    };

    let no_match = ColorKey::new(9, 9, 9);
    let matched = texture.apply_color_key(no_match)?;
    assert_eq!(matched, 0);
    assert_eq!(texture.rgba, vec![1, 2, 3, 255, 4, 5, 6, 255]);
    assert_eq!(
        texture.cutout_mask,
        vec![255, 255],
        "mask is rebuilt from RGB matches"
    );
    assert!(!texture.uses_cutout);
    assert!(!texture.has_cutout());
    assert_eq!(texture.color_key, Some(no_match));

    // A subsequent matching key marks only the matching pixel.
    let match_key = ColorKey::new(4, 5, 6);
    let matched = texture.apply_color_key(match_key)?;
    assert_eq!(matched, 1);
    assert_eq!(texture.rgba, vec![1, 2, 3, 255, 4, 5, 6, 0]);
    assert_eq!(texture.cutout_mask, vec![255, 0]);
    assert!(texture.uses_cutout);
    assert!(texture.has_cutout());
    assert_eq!(texture.color_key, Some(match_key));
    Ok(())
}

#[test]
fn apply_color_key_rgba_rejects_lengths_not_divisible_by_four() -> TestResult {
    for length in [1_usize, 2, 3, 5, 6, 7, 9] {
        let mut buffer = vec![0_u8; length];
        match apply_color_key_rgba(&mut buffer, ColorKey::new(0, 0, 0)) {
            Err(FormatError::InvalidData { message }) => {
                assert!(
                    message.contains("multiple of 4"),
                    "unexpected InvalidData message: {message}"
                );
            }
            other => {
                return Err(
                    format!("expected InvalidData for length {length}, got {other:?}").into(),
                );
            }
        }
    }

    // Empty and single-pixel buffers are valid multiples of four.
    let mut empty: Vec<u8> = Vec::new();
    assert_eq!(apply_color_key_rgba(&mut empty, ColorKey::new(0, 0, 0))?, 0);
    let mut single = vec![9_u8, 8, 7, 255];
    assert_eq!(
        apply_color_key_rgba(&mut single, ColorKey::new(9, 8, 7))?,
        1
    );
    assert_eq!(single, vec![9, 8, 7, 0]);
    Ok(())
}

#[test]
fn apply_color_key_rejects_inconsistent_texture_buffers() -> TestResult {
    let mut short = TextureImage {
        width: 2,
        height: 2,
        rgba: vec![255; 15],
        color_key: None,
        cutout_mask: vec![255; 4],
        uses_cutout: false,
    };
    match short.apply_color_key(ColorKey::new(255, 255, 255)) {
        Err(FormatError::InvalidData { message }) => {
            assert!(
                message.contains("15"),
                "message should report actual length: {message}"
            );
            assert!(
                message.contains("16"),
                "message should report expected length: {message}"
            );
        }
        other => {
            return Err(
                format!("expected InvalidData for a short RGBA buffer, got {other:?}").into(),
            );
        }
    }
    // The failed call must leave the texture untouched.
    assert_eq!(short.rgba, vec![255; 15]);
    assert_eq!(short.cutout_mask, vec![255; 4]);
    assert_eq!(short.color_key, None);
    assert!(!short.uses_cutout);
    // In-bounds coordinates whose bytes are missing also yield None.
    assert_eq!(short.pixel(0, 0), Some([255, 255, 255, 255]));
    assert_eq!(short.pixel(0, 1), Some([255, 255, 255, 255]));
    assert_eq!(short.pixel(1, 1), None);

    let mut long = TextureImage {
        width: 2,
        height: 1,
        rgba: vec![0; 9],
        color_key: None,
        cutout_mask: vec![255; 2],
        uses_cutout: false,
    };
    match long.apply_color_key(ColorKey::new(0, 0, 0)) {
        Err(FormatError::InvalidData { message }) => {
            assert!(
                message.contains('9'),
                "message should report actual length: {message}"
            );
            assert!(
                message.contains('8'),
                "message should report expected length: {message}"
            );
        }
        other => {
            return Err(format!(
                "expected InvalidData for an oversized RGBA buffer, got {other:?}"
            )
            .into());
        }
    }
    assert_eq!(long.rgba, vec![0; 9]);
    assert!(!long.uses_cutout);
    Ok(())
}

#[test]
fn decode_texture_decodes_in_memory_and_applies_key() -> TestResult {
    let input = [
        [255, 0, 255, 255],
        [1, 2, 3, 128],
        [255, 0, 255, 40],
        [4, 5, 6, 7],
    ];
    let bytes = png_bytes(2, 2, &input)?;

    let plain = decode_texture(&bytes, None)?;
    assert_eq!((plain.width, plain.height), (2, 2));
    assert_eq!(plain.rgba, input.concat());
    assert_eq!(plain.cutout_mask, vec![255; 4]);
    assert_eq!(plain.color_key, None);
    assert!(!plain.uses_cutout);

    let keyed = decode_texture(&bytes, Some(ColorKey::new(255, 0, 255)))?;
    assert_eq!(
        keyed.rgba,
        [
            [255, 0, 255, 0],
            [1, 2, 3, 128],
            [255, 0, 255, 0],
            [4, 5, 6, 7]
        ]
        .concat()
    );
    assert_eq!(keyed.cutout_mask, vec![0, 255, 0, 255]);
    assert!(keyed.uses_cutout);
    assert_eq!(keyed.color_key, Some(ColorKey::new(255, 0, 255)));
    assert_eq!(keyed.pixel(1, 0), Some([1, 2, 3, 128]));

    // Corrupt in-memory bytes report a Texture error without a file path.
    match decode_texture(b"\x89PNG\r\n\x1a\nthis is not a png", None) {
        Err(FormatError::Texture { path, message }) => {
            assert_eq!(path.as_path(), Path::new("<memory>"));
            assert!(!message.is_empty());
        }
        other => {
            return Err(
                format!("expected a Texture error for corrupt bytes, got {other:?}").into(),
            );
        }
    }
    Ok(())
}

#[test]
fn corrupt_images_report_texture_errors_with_the_path() -> TestResult {
    let dir = tempfile::tempdir()?;

    // Garbage content behind a supported extension.
    let junk_png = dir.path().join("junk.png");
    fs::write(&junk_png, b"this is definitely not a png file")?;
    match load_texture(&junk_png) {
        Err(error @ FormatError::Texture { .. }) => {
            let rendered = error.to_string();
            assert!(
                rendered.contains(&junk_png.display().to_string()),
                "error must contain the path: {rendered}"
            );
            if let FormatError::Texture { path, message } = &error {
                assert_eq!(path, &junk_png);
                assert!(!message.is_empty());
            }
        }
        other => {
            return Err(format!("expected a Texture error for junk PNG, got {other:?}").into());
        }
    }

    // Garbage content behind an unknown extension.
    let junk_dat = dir.path().join("junk.dat");
    fs::write(&junk_dat, b"garbage")?;
    match load_texture(&junk_dat) {
        Err(FormatError::Texture { path, message }) => {
            assert_eq!(path, junk_dat);
            assert!(!message.is_empty());
        }
        other => {
            return Err(format!("expected a Texture error for junk data, got {other:?}").into());
        }
    }

    // A truncated PNG (valid header, missing body).
    let valid = dir.path().join("valid.png");
    save_png(&valid, 2, 1, &[[1, 2, 3, 255], [4, 5, 6, 255]])?;
    let png = fs::read(&valid)?;
    let truncated_path = dir.path().join("truncated.png");
    fs::write(&truncated_path, &png[..png.len() / 2])?;
    match load_texture_with_transparent(&truncated_path, 1, 2, 3) {
        Err(error @ FormatError::Texture { .. }) => {
            let rendered = error.to_string();
            assert!(
                rendered.contains(&truncated_path.display().to_string()),
                "error must contain the path: {rendered}"
            );
            if let FormatError::Texture { path, message } = &error {
                assert_eq!(path, &truncated_path);
                assert!(!message.is_empty());
            }
        }
        other => {
            return Err(
                format!("expected a Texture error for a truncated PNG, got {other:?}").into(),
            );
        }
    }
    Ok(())
}

#[test]
fn missing_texture_reports_io_error_with_the_path() -> TestResult {
    let dir = tempfile::tempdir()?;
    let missing = dir.path().join("missing.png");

    match load_texture(&missing) {
        Err(error @ FormatError::Io { .. }) => {
            let rendered = error.to_string();
            assert!(
                rendered.contains(&missing.display().to_string()),
                "error must contain the path: {rendered}"
            );
            if let FormatError::Io { path, .. } = &error {
                assert_eq!(path.as_path(), missing.as_path());
            }
        }
        other => {
            return Err(format!("expected an Io error for a missing file, got {other:?}").into());
        }
    }

    match load_texture_with_transparent(&missing, 0, 0, 0) {
        Err(FormatError::Io { path, .. }) => assert_eq!(path.as_path(), missing.as_path()),
        other => {
            return Err(format!(
                "expected an Io error from load_texture_with_transparent, got {other:?}"
            )
            .into());
        }
    }
    Ok(())
}
