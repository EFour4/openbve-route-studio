//! Shared legacy-encoding text I/O for openBVE assets.
//!
//! All text readers auto-detect UTF-8 (with or without BOM), Big5-HKSCS, and
//! Shift-JIS through [`bve_core::encoding`] and retain the detected encoding so
//! an unmodified file can be written back byte-for-byte in its original
//! encoding. Binary textures are never routed through this module.
//!
//! As a read-only compatibility extension for old scenery assets, UTF-16 with
//! either endianness and a BOM is also accepted when no explicit encoding is
//! requested. Such files are returned as normal UTF-8 text (`encoding` reports
//! `Utf8`); writing uses the requested output encoding rather than restoring
//! UTF-16.

use std::fs;
use std::path::Path;

use bve_core::encoding::{decode_bytes_as, decode_bytes_auto, encode_text, TextEncoding};

use crate::error::{FormatError, Result};

/// Decoded text together with the source encoding retained for write-back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedText {
    /// Unicode text with any leading byte-order mark removed.
    pub text: String,
    /// Encoding that was detected or explicitly supplied.
    pub encoding: TextEncoding,
}

pub(crate) fn trim_reference(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ';'))
}

fn reference_hits(path: &Path, text: &str) -> usize {
    let dir = path.parent().unwrap_or(Path::new("."));
    text.lines()
        .filter(|s| !s.is_ascii())
        .flat_map(|s| s.split([',', '=', ';', '"']))
        .map(|s| trim_reference(s.trim().strip_prefix("Load ").unwrap_or(s)))
        .filter(|s| !s.is_ascii() && s.contains('.') && dir.join(s.replace('\\', "/")).is_file())
        .count()
}

/// Reads a text asset, auto-detecting its encoding unless one is supplied.
///
/// A leading BOM is stripped from `text`; `encoding` still records
/// [`TextEncoding::Utf8Bom`] so writes restore the BOM.
pub fn read_text_file(path: &Path, explicit: Option<TextEncoding>) -> Result<LoadedText> {
    let bytes = fs::read(path).map_err(|source| FormatError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    // Some legacy assets (particularly old B3D scenery) were saved as UTF-16
    // with a BOM even though openBVE's documented legacy set is
    // UTF-8/Big5/Shift-JIS. Accept UTF-16 on read when no explicit encoding was
    // requested; the decoded text then follows the normal UTF-8 export path.
    if explicit.is_none() {
        if let Some(endianness) = utf16_bom_endianness(&bytes) {
            let text = decode_utf16_bom(&bytes, endianness).ok_or_else(|| {
                FormatError::encoding(path, "file contains malformed UTF-16 byte sequences")
            })?;
            return Ok(LoadedText {
                text,
                encoding: TextEncoding::Utf8,
            });
        }
    }
    let mut decoded = match explicit {
        Some(encoding) => decode_bytes_as(&bytes, encoding),
        None => decode_bytes_auto(&bytes),
    };
    // Short filenames may decode cleanly as both Big5 and Shift-JIS.
    // A matching sibling is stronger evidence than a statistical guess.
    if explicit.is_none() && bytes.len() <= 65536 {
        let other = match decoded.encoding {
            TextEncoding::Big5 => Some(TextEncoding::ShiftJis),
            TextEncoding::ShiftJis => Some(TextEncoding::Big5),
            _ => None,
        };
        if let Some(enc) = other {
            let alternative = decode_bytes_as(&bytes, enc);
            if !alternative.had_errors
                && reference_hits(path, &alternative.text) > reference_hits(path, &decoded.text)
            {
                decoded = alternative;
            }
        }
    }
    if decoded.had_errors {
        return Err(FormatError::encoding(
            path,
            format!(
                "file contains invalid {} byte sequences and cannot be decoded losslessly",
                decoded.encoding.label()
            ),
        ));
    }
    Ok(LoadedText {
        text: strip_bom(&decoded.text).to_owned(),
        encoding: decoded.encoding,
    })
}

fn utf16_bom_endianness(bytes: &[u8]) -> Option<bool> {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        Some(true)
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        Some(false)
    } else {
        None
    }
}

/// Decodes BOM-prefixed UTF-16 (`little_endian = true` for `FF FE`) strictly.
/// Returns `None` for odd byte lengths, unpaired surrogates, or a missing BOM.
fn decode_utf16_bom(bytes: &[u8], little_endian: bool) -> Option<String> {
    let expected_bom: &[u8] = if little_endian {
        &[0xFF, 0xFE]
    } else {
        &[0xFE, 0xFF]
    };
    if !bytes.starts_with(expected_bom) {
        return None;
    }
    let body = bytes.get(2..)?;
    if body.len() % 2 != 0 {
        return None;
    }
    let units = body.chunks_exact(2).map(|pair| {
        if little_endian {
            u16::from_le_bytes([pair[0], pair[1]])
        } else {
            u16::from_be_bytes([pair[0], pair[1]])
        }
    });
    char::decode_utf16(units)
        .collect::<std::result::Result<String, _>>()
        .ok()
}

/// Writes `text` in `encoding`, replacing any existing file.
///
/// Characters that the chosen legacy codec cannot represent are reported as an
/// error instead of being silently replaced.
pub fn write_text_file(path: &Path, text: &str, encoding: TextEncoding) -> Result<()> {
    let bytes = encode_text(text, encoding).map_err(|error| {
        FormatError::encoding(
            path,
            format!(
                "{error}; export as UTF-8 or remove characters unsupported by {}",
                encoding.label()
            ),
        )
    })?;
    fs::write(path, bytes).map_err(|source| FormatError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Removes a leading Unicode byte-order mark.
#[must_use]
pub fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// Splits source text into physical lines while preserving each line's original
/// content (without terminator). Windows, Unix, and classic Mac terminators are
/// all accepted. The boolean reports whether the final line ended with a line
/// terminator; callers that rewrite lines can use it to preserve EOF style.
#[must_use]
pub fn split_lines(text: &str) -> (Vec<&str>, bool) {
    let mut lines = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0usize;
    let mut index = 0usize;
    let mut trailed = false;
    while index < bytes.len() {
        match bytes[index] {
            b'\r' => {
                lines.push(&text[start..index]);
                if bytes.get(index + 1) == Some(&b'\n') {
                    index += 2;
                } else {
                    index += 1;
                }
                start = index;
                trailed = true;
            }
            b'\n' => {
                lines.push(&text[start..index]);
                index += 1;
                start = index;
                trailed = true;
            }
            _ => index += 1,
        }
    }
    if start < bytes.len() {
        lines.push(&text[start..]);
        trailed = false;
    } else if bytes.is_empty() {
        trailed = false;
    }
    (lines, trailed)
}

#[cfg(test)]
mod tests {
    use super::{decode_utf16_bom, split_lines, strip_bom};

    #[test]
    fn splits_all_terminator_styles() {
        let (lines, trailed) = split_lines("a\r\nb\nc\rd");
        assert_eq!(lines, vec!["a", "b", "c", "d"]);
        assert!(!trailed);
        let (lines, trailed) = split_lines("a\n");
        assert_eq!(lines, vec!["a"]);
        assert!(trailed);
        let (lines, trailed) = split_lines("");
        assert!(lines.is_empty());
        assert!(!trailed);
    }

    #[test]
    fn strips_only_one_leading_bom() {
        assert_eq!(strip_bom("\u{feff}x"), "x");
        assert_eq!(strip_bom("\u{feff}\u{feff}x"), "\u{feff}x");
        assert_eq!(strip_bom("x"), "x");
    }

    #[test]
    fn utf16_bom_helper_decodes_both_endiannesses_and_rejects_malformed() {
        assert_eq!(
            decode_utf16_bom(&[0xFF, 0xFE, b'A', 0, b'\n', 0], true).as_deref(),
            Some("A\n")
        );
        assert_eq!(
            decode_utf16_bom(&[0xFE, 0xFF, 0, b'A', 0, b'\n'], false).as_deref(),
            Some("A\n")
        );
        assert_eq!(decode_utf16_bom(&[0xFF, 0xFE, 0x00], true), None);
        // Unpaired high surrogate.
        assert_eq!(decode_utf16_bom(&[0xFF, 0xFE, 0x00, 0xD8], true), None);
        assert_eq!(decode_utf16_bom(&[b'A', 0], true), None);
    }
}

#[test]
fn short_cjk_mesh_uses_the_matching_sibling() -> std::result::Result<(), Box<dyn std::error::Error>>
{
    let dir = tempfile::tempdir()?;
    for (filename, encoding) in [
        ("沙田.png", TextEncoding::Big5),
        ("新宿.png", TextEncoding::ShiftJis),
    ] {
        let mesh = dir.path().join("station.csv");
        fs::write(dir.path().join(filename), [])?;
        let text = format!("CreateMeshBuilder\nLoadTexture,\"{filename}\";\n");
        write_text_file(&mesh, &text, encoding)?;
        let read = read_text_file(&mesh, None)?;
        assert_eq!(read.text, text);
        assert_eq!(read.encoding, encoding);
    }
    Ok(())
}
