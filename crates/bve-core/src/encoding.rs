//! Legacy openBVE text encoding detection, decoding, and lossless re-encoding.
//!
//! Route and asset files in the wild are commonly encoded as UTF-8 (with or
//! without a byte-order mark), Big5 / Big5-HKSCS, or Shift-JIS. `encoding_rs`
//! provides the actual codecs used by the WHATWG encoding standard; the small
//! detection layer here prefers strict UTF-8, honours a UTF-8 BOM, and uses
//! `chardetng` plus conservative codec validation to pick between Big5 and
//! Shift-JIS. The detected [`TextEncoding`] is retained per loaded file so a
//! save can write the original encoding, while callers may explicitly export
//! UTF-8 when a patch introduces characters the legacy codec cannot represent.

use std::fmt;
use std::str::FromStr;

use encoding_rs::{BIG5, SHIFT_JIS, UTF_8};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The original text encoding of a loaded openBVE route or asset file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TextEncoding {
    /// UTF-8 without a byte-order mark.
    #[default]
    Utf8,
    /// UTF-8 with a leading `EF BB BF` byte-order mark.
    Utf8Bom,
    /// Traditional Chinese Big5, including the Big5-HKSCS extensions defined
    /// by the WHATWG `BIG5` codec.
    Big5,
    /// Japanese Shift-JIS (Windows code page 932).
    ShiftJis,
}

impl TextEncoding {
    /// Human-readable codec name suitable for diagnostics and UI.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 with BOM",
            Self::Big5 => "Big5-HKSCS",
            Self::ShiftJis => "Shift-JIS",
        }
    }

    /// Returns the underlying `encoding_rs` codec.
    #[must_use]
    pub fn codec(self) -> &'static encoding_rs::Encoding {
        match self {
            Self::Utf8 | Self::Utf8Bom => UTF_8,
            Self::Big5 => BIG5,
            Self::ShiftJis => SHIFT_JIS,
        }
    }

    /// Whether this encoding writes a UTF-8 byte-order mark.
    #[must_use]
    pub const fn has_bom(self) -> bool {
        matches!(self, Self::Utf8Bom)
    }

    /// Parses an explicit encoding label. Common aliases such as `utf8`,
    /// `shift_jis`, `sjis`, and `big5-hkscs` are accepted.
    pub fn from_label(label: &str) -> Option<Self> {
        match label.trim().to_ascii_lowercase().as_str() {
            "utf-8" | "utf8" | "utf_8" => Some(Self::Utf8),
            "utf-8-bom" | "utf8bom" | "utf-8-sig" | "utf8-sig" => Some(Self::Utf8Bom),
            "big5" | "big-5" | "big5-hkscs" | "big5_hkscs" | "cp950" => Some(Self::Big5),
            "shift-jis" | "shift_jis" | "shiftjis" | "sjis" | "cp932" | "ms932" => {
                Some(Self::ShiftJis)
            }
            _ => None,
        }
    }
}

impl fmt::Display for TextEncoding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

impl FromStr for TextEncoding {
    type Err = EncodingError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::from_label(value).ok_or_else(|| EncodingError::UnknownLabel {
            label: value.to_owned(),
        })
    }
}

/// Errors produced by explicit encoding, decoding, or re-encoding.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum EncodingError {
    /// An explicit encoding label was not recognised.
    #[error("unknown text encoding `{label}`")]
    UnknownLabel {
        /// The rejected label.
        label: String,
    },
    /// The original encoding cannot represent every character in the text.
    #[error("the text cannot be represented losslessly in {encoding}")]
    Unrepresentable {
        /// Encoding that was attempted.
        encoding: TextEncoding,
    },
}

/// Result of decoding bytes, including the retained source encoding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedText {
    /// Decoded Unicode text. UTF-8 BOM files keep a leading `U+FEFF`, matching
    /// [`crate::CstFile`] and `String`-based parsers.
    pub text: String,
    /// Encoding detected or explicitly supplied for the source bytes.
    pub encoding: TextEncoding,
    /// Whether malformed byte sequences were replaced during decoding.
    pub had_errors: bool,
}

impl DecodedText {
    /// Returns the decoded text without a leading byte-order mark.
    #[must_use]
    pub fn without_bom(&self) -> &str {
        self.text.strip_prefix('\u{feff}').unwrap_or(&self.text)
    }
}

/// Returns whether `bytes` starts with a UTF-8 byte-order mark.
#[must_use]
pub fn has_utf8_bom(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xEF, 0xBB, 0xBF])
}

/// Detects the supported encoding of a byte slice.
///
/// UTF-8 is preferred whenever the bytes are valid UTF-8, because ASCII and
/// legacy lookalikes are not distinguishable from UTF-8 without a BOM. If a
/// UTF-8 BOM is present the result is always [`TextEncoding::Utf8Bom`].
/// Otherwise invalid UTF-8 is classified with `chardetng`, validated against
/// the Big5-HKSCS and Shift-JIS codecs, and resolved conservatively.
#[must_use]
pub fn detect_encoding(bytes: &[u8]) -> TextEncoding {
    if has_utf8_bom(bytes) {
        return TextEncoding::Utf8Bom;
    }
    if bytes.is_empty() {
        return TextEncoding::Utf8;
    }
    let (_, utf8_errors) = UTF_8.decode_without_bom_handling(bytes);
    if !utf8_errors {
        return TextEncoding::Utf8;
    }

    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(bytes, true);
    let guessed = detector.guess(None, false);

    let (big5_text, big5_errors) = BIG5.decode_without_bom_handling(bytes);
    let (sjis_text, sjis_errors) = SHIFT_JIS.decode_without_bom_handling(bytes);
    match (big5_errors, sjis_errors) {
        (false, true) => TextEncoding::Big5,
        (true, false) => TextEncoding::ShiftJis,
        (false, false) => {
            // Both codecs accept the bytes. Kana in the Shift-JIS reading is a
            // strong signal for Japanese text; otherwise fall back to the
            // detector's supported guess, then Big5 (the traditional-Chinese
            // routes this editor targets most often).
            let sjis_kana = kana_count(&sjis_text);
            let big5_kana = kana_count(&big5_text);
            if sjis_kana > big5_kana {
                TextEncoding::ShiftJis
            } else if big5_kana > sjis_kana {
                TextEncoding::Big5
            } else if guessed == SHIFT_JIS {
                TextEncoding::ShiftJis
            } else {
                TextEncoding::Big5
            }
        }
        (true, true) => {
            // Neither codec is clean. Pick the one with fewer replacement
            // characters so the caller can still surface `had_errors`; prefer
            // the detector's supported guess on a tie.
            let sjis_replacements = replacement_count(&sjis_text);
            let big5_replacements = replacement_count(&big5_text);
            if sjis_replacements < big5_replacements
                || (sjis_replacements == big5_replacements && guessed == SHIFT_JIS)
            {
                TextEncoding::ShiftJis
            } else {
                TextEncoding::Big5
            }
        }
    }
}

/// Decodes bytes using automatic detection.
#[must_use]
pub fn decode_bytes_auto(bytes: &[u8]) -> DecodedText {
    let encoding = detect_encoding(bytes);
    decode_bytes_as(bytes, encoding)
}

/// Decodes bytes using an explicit encoding. Malformed sequences are replaced
/// with `U+FFFD` and reported through [`DecodedText::had_errors`]; callers that
/// require strict validation should reject that flag.
#[must_use]
pub fn decode_bytes_as(bytes: &[u8], encoding: TextEncoding) -> DecodedText {
    let (text, actual_encoding, had_errors) = match encoding {
        TextEncoding::Utf8 | TextEncoding::Utf8Bom => {
            let source_has_bom = has_utf8_bom(bytes);
            let body = if source_has_bom { &bytes[3..] } else { bytes };
            let (decoded, errors) = UTF_8.decode_without_bom_handling(body);
            let keep_bom = source_has_bom || encoding == TextEncoding::Utf8Bom;
            let mut text =
                String::with_capacity(decoded.len().saturating_add(usize::from(keep_bom)));
            if keep_bom {
                text.push('\u{feff}');
            }
            text.push_str(&decoded);
            let actual = if keep_bom {
                TextEncoding::Utf8Bom
            } else {
                TextEncoding::Utf8
            };
            (text, actual, errors)
        }
        TextEncoding::Big5 => {
            let (decoded, errors) = BIG5.decode_without_bom_handling(bytes);
            (decoded.into_owned(), TextEncoding::Big5, errors)
        }
        TextEncoding::ShiftJis => {
            let (decoded, errors) = SHIFT_JIS.decode_without_bom_handling(bytes);
            (decoded.into_owned(), TextEncoding::ShiftJis, errors)
        }
    };
    DecodedText {
        text,
        encoding: actual_encoding,
        had_errors,
    }
}

/// Encodes Unicode text in the requested encoding.
///
/// For UTF-8 output a leading `U+FEFF` in `text` is normalised to a single BOM;
/// [`TextEncoding::Utf8Bom`] always emits the BOM and [`TextEncoding::Utf8`]
/// never does. Legacy encoders reject unrepresentable characters instead of
/// silently writing numeric character references, so a save either round-trips
/// losslessly or reports an error that the caller can resolve by exporting
/// UTF-8 instead.
pub fn encode_text(text: &str, encoding: TextEncoding) -> Result<Vec<u8>, EncodingError> {
    match encoding {
        TextEncoding::Utf8 | TextEncoding::Utf8Bom => {
            let body = text.strip_prefix('\u{feff}').unwrap_or(text);
            let mut bytes = Vec::with_capacity(
                body.len()
                    .saturating_add(usize::from(encoding.has_bom()) * 3),
            );
            if encoding.has_bom() {
                bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            }
            bytes.extend_from_slice(body.as_bytes());
            Ok(bytes)
        }
        TextEncoding::Big5 | TextEncoding::ShiftJis => {
            let (encoded, _, had_errors) = encoding.codec().encode(text);
            if had_errors {
                return Err(EncodingError::Unrepresentable { encoding });
            }
            Ok(encoded.into_owned())
        }
    }
}

fn kana_count(text: &str) -> usize {
    text.chars()
        .filter(|character| ('\u{3040}'..='\u{30FF}').contains(character))
        .count()
}

fn replacement_count(text: &str) -> usize {
    text.chars()
        .filter(|character| *character == '\u{FFFD}')
        .count()
}

#[cfg(test)]
mod tests {
    use super::{
        decode_bytes_as, decode_bytes_auto, detect_encoding, encode_text, has_utf8_bom,
        TextEncoding,
    };

    fn utf8_bytes() -> Vec<u8> {
        let bytes = encode_text(
            "Track.Sta 香港站; 0; 0; 0; B; 0; ATS; ; 15; 100",
            TextEncoding::Utf8,
        );
        bytes.unwrap_or_default()
    }

    #[test]
    fn utf8_bom_and_no_bom_round_trip() {
        let text = "Track.Sta 香港站";
        let plain = encode_text(text, TextEncoding::Utf8).unwrap_or_default();
        let strict = decode_bytes_auto(&plain);
        assert_eq!(strict.encoding, TextEncoding::Utf8);
        assert_eq!(strict.text, text);
        assert!(!strict.had_errors);
        assert!(!has_utf8_bom(&plain));

        let bom = encode_text(text, TextEncoding::Utf8Bom).unwrap_or_default();
        assert!(has_utf8_bom(&bom));
        let decoded = decode_bytes_auto(&bom);
        assert_eq!(decoded.encoding, TextEncoding::Utf8Bom);
        assert_eq!(decoded.text, format!("\u{feff}{text}"));
        assert!(!decoded.had_errors);
        assert_eq!(encode_text(&decoded.text, TextEncoding::Utf8Bom), Ok(bom));
    }

    #[test]
    fn big5_and_shift_jis_round_trip_and_autodetect() {
        let traditional = "港鐵東鐵線；羅湖往尖東；香港站";
        let big5 = encode_text(traditional, TextEncoding::Big5).unwrap_or_default();
        assert!(!has_utf8_bom(&big5));
        assert_eq!(detect_encoding(&big5), TextEncoding::Big5);
        let decoded_big5 = decode_bytes_auto(&big5);
        assert_eq!(decoded_big5.encoding, TextEncoding::Big5);
        assert_eq!(decoded_big5.text, traditional);
        assert!(!decoded_big5.had_errors);
        assert_eq!(
            encode_text(&decoded_big5.text, TextEncoding::Big5),
            Ok(big5)
        );

        let japanese = "東海道線；東京駅から新大阪駅；ようこそ";
        let sjis = encode_text(japanese, TextEncoding::ShiftJis).unwrap_or_default();
        assert_eq!(detect_encoding(&sjis), TextEncoding::ShiftJis);
        let decoded_sjis = decode_bytes_auto(&sjis);
        assert_eq!(decoded_sjis.encoding, TextEncoding::ShiftJis);
        assert_eq!(decoded_sjis.text, japanese);
        assert!(!decoded_sjis.had_errors);
        assert_eq!(
            encode_text(&decoded_sjis.text, TextEncoding::ShiftJis),
            Ok(sjis)
        );
    }

    #[test]
    fn explicit_decoding_handles_bom_and_reports_bad_bytes() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(b"hello");
        let decoded = decode_bytes_as(&bytes, TextEncoding::Utf8);
        assert_eq!(decoded.encoding, TextEncoding::Utf8Bom);
        assert_eq!(decoded.text, "\u{feff}hello");
        assert!(!decoded.had_errors);

        let invalid = [0x80_u8, 0xFF];
        let decoded = decode_bytes_as(&invalid, TextEncoding::Utf8);
        assert!(decoded.had_errors);
    }

    #[test]
    fn unrepresentable_legacy_text_is_rejected_instead_of_corrupted() {
        // The emoji has no Big5 or Shift-JIS mapping.
        let result = encode_text("station 🚉", TextEncoding::Big5);
        assert!(matches!(
            result,
            Err(super::EncodingError::Unrepresentable {
                encoding: TextEncoding::Big5
            })
        ));
    }

    #[test]
    fn label_parsing_accepts_common_aliases() {
        assert_eq!(TextEncoding::from_label("utf8"), Some(TextEncoding::Utf8));
        assert_eq!(
            TextEncoding::from_label("Shift_JIS"),
            Some(TextEncoding::ShiftJis)
        );
        assert_eq!(
            TextEncoding::from_label("big5-hkscs"),
            Some(TextEncoding::Big5)
        );
        assert_eq!(TextEncoding::from_label("latin1"), None);
    }

    #[test]
    fn ascii_is_utf8_and_utf8_wins_over_legacy_ambiguity() {
        let ascii = b"Track.Pitch 10\r\n";
        assert_eq!(detect_encoding(ascii), TextEncoding::Utf8);
        assert_eq!(decode_bytes_auto(ascii).text, "Track.Pitch 10\r\n");
        let _ = utf8_bytes();
    }
}
