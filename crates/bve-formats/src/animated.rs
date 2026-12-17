//! Lossless `.animated` assembly reader, structured patcher, and writer.
//!
//! An `.animated` file is a plain-text collection of `[Include]`, `[Object]`,
//! `[Sound]` and `[StateChangeSound]` sections. openBVE uses it to group static
//! objects and to animate translations, rotations, texture shifts and object
//! states through formulas (see [`crate::function`]).
//!
//! # Lossless model
//!
//! An [`AnimatedDocument`] stores every physical line exactly as it was decoded,
//! together with the exact terminator that followed it (`CRLF`, `LF`, `CR` or
//! none at end of file). The original encoding is retained from
//! [`crate::text::read_text_file`], and the original bytes are kept so an
//! unmodified document can be written back byte-for-byte. Comments, blank
//! lines, unknown keys, obsolete `*FunctionRPN`/`*Script` keys, direction and
//! damping keys, `[Sound]` bodies and `[StateChangeSound]` bodies are never
//! normalised or lost.
//!
//! Patches are surgical: they replace only the value bytes of the selected key
//! on its existing line, preserving the key spelling and casing, the spacing
//! around `=` and before any trailing `; comment`, and every other line in the
//! file. Missing keys are inserted at the end of the section with the
//! document's dominant line terminator. "End of the section" means the end of
//! the section's raw span: after any trailing comments or blank lines that
//! belong to it, immediately before the next section header (or at end of
//! file). Every patch is validated and reparsed in a scratch copy first, so a
//! rejected patch leaves the document untouched.
//!
//! # Example
//!
//! ```
//! use std::path::Path;
//! use bve_formats::animated::{parse_animated, FunctionKey};
//!
//! let text = "[Object]\nPosition = 1, 2, 3\nStates = off.csv, on.csv\nStateFunction = doors > 0.5\n";
//! let mut document = parse_animated(text, Path::new("example.animated"))?;
//! assert_eq!(document.object_count(), 1);
//! document.set_object_position(0, [4.0, 5.5, -6.0])?;
//! document.set_object_function(0, FunctionKey::State, "if[doors > 0.5, 1, 0]")?;
//! assert_eq!(
//!     document.render(),
//!     "[Object]\nPosition = 4, 5.5, -6\nStates = off.csv, on.csv\nStateFunction = if[doors > 0.5, 1, 0]\n"
//! );
//! # Ok::<(), bve_formats::FormatError>(())
//! ```
//!
//! # Limitations
//!
//! * Sound sections, damping, axle and timetable values retain their source
//!   representation. Use [`AnimatedDocument::set_section_field`] to edit them.
//!   Script and RPN keys remain opaque. Unsupported legacy scale formulas
//!   remain in the document and use identity scaling in preview.
//! * A leading byte-order mark is treated as an encoding artifact for files
//!   opened through [`read_animated`]: it is retained in the encoding and in
//!   [`AnimatedDocument::render_bytes`], but not in [`AnimatedDocument::render`].
//!   When text containing a BOM is passed directly to [`parse_animated`], the
//!   BOM is kept in the first line so that `render()` reproduces the input and
//!   `encoding()` reports [`TextEncoding::Utf8Bom`].
//! * UTF-16 files with a leading `FF FE` (little-endian) or `FE FF`
//!   (big-endian) byte-order mark are decoded transparently by
//!   [`read_animated`] when no explicit encoding is supplied. `TextEncoding`
//!   has no UTF-16 variant, so [`AnimatedDocument::encoding`] reports
//!   [`TextEncoding::Utf8`] (the canonical export encoding) and
//!   [`AnimatedDocument::is_utf16`] reports the real state instead;
//!   [`AnimatedDocument::render_bytes`] and [`AnimatedDocument::save_original`]
//!   preserve the UTF-16 byte order and byte-order mark, including after a
//!   patch. Use [`AnimatedDocument::save_utf8`] or
//!   [`AnimatedDocument::save_with_encoding`] to convert to another encoding.
//!   UTF-16 without a byte-order mark is not detected; decode it externally
//!   and pass the text to [`parse_animated`] if such a file is encountered.

use std::fs;
use std::path::{Path, PathBuf};

use bve_core::encoding::{encode_text, TextEncoding};

use crate::error::{FormatError, Result};
use crate::function::{parse_function, FunctionExpr};
use crate::text::{read_text_file, write_text_file};

/// A field-parsing outcome: either a value or a human-readable message.
type FieldResult<T> = std::result::Result<T, String>;

/// The kind of a section in an `.animated` file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AnimatedSectionKind {
    /// `[Include]`: places static objects at an offset.
    Include,
    /// `[Object]`: a single animated object.
    Object,
    /// `[Sound]`: a positional sound; preserved verbatim.
    Sound,
    /// `[StateChangeSound]`: a sound tied to an animated object's state;
    /// preserved verbatim.
    StateChangeSound,
    /// An unrecognised section, or leading text before the first section;
    /// preserved verbatim.
    #[default]
    Unknown,
}

impl AnimatedSectionKind {
    /// Advanced fields editable through the lossless document patcher.
    pub const fn field_names(self) -> &'static [&'static str] {
        match self {
            Self::Object => &[
                "Axles",
                "RotateXDamping",
                "RotateYDamping",
                "RotateZDamping",
                "TextureOverride",
            ],
            Self::Sound => &[
                "FileName",
                "Position",
                "Radius",
                "Pitch",
                "Volume",
                "PitchFunction",
                "VolumeFunction",
                "TrackFollowerFunction",
            ],
            Self::StateChangeSound => &[
                "FileName",
                "FileNames",
                "Position",
                "Radius",
                "Pitch",
                "Volume",
                "PlayOnShow",
                "PlayOnHide",
            ],
            _ => &[],
        }
    }
    /// Returns the canonical section name, or `"Unknown"` for
    /// [`AnimatedSectionKind::Unknown`].
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Include => "Include",
            Self::Object => "Object",
            Self::Sound => "Sound",
            Self::StateChangeSound => "StateChangeSound",
            Self::Unknown => "Unknown",
        }
    }

    /// Resolves a section name case-insensitively.
    ///
    /// Both `"Object"` and `"[Object]"` are accepted; surrounding whitespace is
    /// ignored. Unrecognised names resolve to [`AnimatedSectionKind::Unknown`].
    #[must_use]
    pub fn from_section_name(name: &str) -> Self {
        let trimmed = name.trim();
        let inner = trimmed
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or(trimmed)
            .trim();
        match inner.to_ascii_lowercase().as_str() {
            "include" => Self::Include,
            "object" => Self::Object,
            "sound" => Self::Sound,
            "statechangesound" => Self::StateChangeSound,
            _ => Self::Unknown,
        }
    }

    /// Returns `true` when the section is preserved as raw text rather than
    /// modelled (`Sound`, `StateChangeSound` and `Unknown`).
    #[must_use]
    pub const fn is_preserved(self) -> bool {
        matches!(self, Self::Sound | Self::StateChangeSound | Self::Unknown)
    }
}

/// A key in an `[Object]` section whose value is an openBVE formula.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FunctionKey {
    /// `StateFunction`.
    State,
    /// `TranslateXFunction`.
    TranslateX,
    /// `TranslateYFunction`.
    TranslateY,
    /// `TranslateZFunction`.
    TranslateZ,
    /// `RotateXFunction`.
    RotateX,
    /// `RotateYFunction`.
    RotateY,
    /// `RotateZFunction`.
    RotateZ,
    /// `TextureShiftXFunction`.
    TextureShiftX,
    /// `TextureShiftYFunction`.
    TextureShiftY,
    /// `TrackFollowerFunction`.
    TrackFollower,
    /// Scale the X axis.
    ScaleX,
    /// Scale the Y axis.
    ScaleY,
    /// Scale the Z axis.
    ScaleZ,
}

impl FunctionKey {
    /// All formula keys in the canonical order used by this crate.
    pub const ALL: [Self; 13] = [
        Self::State,
        Self::TranslateX,
        Self::TranslateY,
        Self::TranslateZ,
        Self::RotateX,
        Self::RotateY,
        Self::RotateZ,
        Self::TextureShiftX,
        Self::TextureShiftY,
        Self::TrackFollower,
        Self::ScaleX,
        Self::ScaleY,
        Self::ScaleZ,
    ];
    /// Identity value for a missing transform formula.
    pub fn neutral(self) -> f64 {
        if matches!(self, Self::ScaleX | Self::ScaleY | Self::ScaleZ) {
            1.
        } else {
            0.
        }
    }

    /// Returns the canonical openBVE key name (`"StateFunction"`,
    /// `"TranslateXFunction"`, ...).
    #[must_use]
    pub const fn key_name(self) -> &'static str {
        match self {
            Self::State => "StateFunction",
            Self::TranslateX => "TranslateXFunction",
            Self::TranslateY => "TranslateYFunction",
            Self::TranslateZ => "TranslateZFunction",
            Self::RotateX => "RotateXFunction",
            Self::RotateY => "RotateYFunction",
            Self::RotateZ => "RotateZFunction",
            Self::TextureShiftX => "TextureShiftXFunction",
            Self::TextureShiftY => "TextureShiftYFunction",
            Self::ScaleX => "ScaleXFunction",
            Self::ScaleY => "ScaleYFunction",
            Self::ScaleZ => "ScaleZFunction",
            Self::TrackFollower => "TrackFollowerFunction",
        }
    }

    /// Resolves a canonical key name case-insensitively.
    ///
    /// Only the active infix key names are recognised; obsolete `*FunctionRPN`
    /// and `*Script` names are intentionally not [`FunctionKey`]s and remain
    /// preserved raw text.
    #[must_use]
    pub fn from_key_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "statefunction" => Some(Self::State),
            "translatexfunction" => Some(Self::TranslateX),
            "translateyfunction" => Some(Self::TranslateY),
            "translatezfunction" => Some(Self::TranslateZ),
            "rotatexfunction" => Some(Self::RotateX),
            "rotateyfunction" => Some(Self::RotateY),
            "rotatezfunction" => Some(Self::RotateZ),
            "textureshiftxfunction" => Some(Self::TextureShiftX),
            "textureshiftyfunction" => Some(Self::TextureShiftY),
            "scalexfunction" => Some(Self::ScaleX),
            "scaleyfunction" => Some(Self::ScaleY),
            "scalezfunction" => Some(Self::ScaleZ),
            "trackfollowerfunction" => Some(Self::TrackFollower),
            _ => None,
        }
    }
}

impl std::fmt::Display for FunctionKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.key_name())
    }
}

/// A section that is preserved verbatim rather than interpreted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreservedBlock {
    /// The kind of the section (`Sound`, `StateChangeSound` or `Unknown`).
    pub kind: AnimatedSectionKind,
    /// One-based physical line number of the section header. Leading text
    /// before the first section is reported at line `1`.
    pub line: usize,
    /// Exact raw text of the section, including its header line, body and
    /// original line terminators.
    pub raw: String,
}

/// A parsed `[Include]` section.
#[derive(Clone, Debug, PartialEq)]
pub struct IncludeBlock {
    /// One-based physical line number of the `[Include]` header.
    pub line: usize,
    /// Parsed `Position` offset; defaults to `[0.0, 0.0, 0.0]`.
    pub position: [f64; 3],
    /// Bare file-name lines in source order. Inline `; comments` are excluded.
    pub files: Vec<String>,
}

/// A parsed `[Object]` section.
///
/// Every formula field has a parsed [`FunctionExpr`] (`*_function`) and the
/// exact trimmed source text it was parsed from (`*_function_source`). Both are
/// `None` when the key is absent.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectBlock {
    /// One-based physical line number of the `[Object]` header.
    pub line: usize,
    /// Parsed `Position`; defaults to `[0.0, 0.0, 0.0]`.
    pub position: [f64; 3],
    /// Parsed `States` file list (entries trimmed, empty entries ignored);
    /// defaults to empty.
    pub states: Vec<String>,
    /// Parsed non-negative `RefreshRate` in seconds; defaults to `0.0`.
    pub refresh_rate: f64,
    /// Translation directions for the X/Y/Z functions in object space.
    pub translation_axes: [[f64; 3]; 3],
    /// Rotation axes, in X/Y/Z evaluation order.
    pub rotation_axes: [[f64; 3]; 3],
    /// UV shift directions for the X/Y functions.
    pub texture_axes: [[f64; 2]; 2],
    /// Parsed `StateFunction`.
    pub state_function: Option<FunctionExpr>,
    /// Source text of `StateFunction`.
    pub state_function_source: Option<String>,
    /// Parsed `TranslateXFunction`.
    pub translate_x_function: Option<FunctionExpr>,
    /// Source text of `TranslateXFunction`.
    pub translate_x_function_source: Option<String>,
    /// Parsed `TranslateYFunction`.
    pub translate_y_function: Option<FunctionExpr>,
    /// Source text of `TranslateYFunction`.
    pub translate_y_function_source: Option<String>,
    /// Parsed `TranslateZFunction`.
    pub translate_z_function: Option<FunctionExpr>,
    /// Source text of `TranslateZFunction`.
    pub translate_z_function_source: Option<String>,
    /// Parsed `RotateXFunction`.
    pub rotate_x_function: Option<FunctionExpr>,
    /// Source text of `RotateXFunction`.
    pub rotate_x_function_source: Option<String>,
    /// Parsed `RotateYFunction`.
    pub rotate_y_function: Option<FunctionExpr>,
    /// Source text of `RotateYFunction`.
    pub rotate_y_function_source: Option<String>,
    /// Parsed `RotateZFunction`.
    pub rotate_z_function: Option<FunctionExpr>,
    /// Source text of `RotateZFunction`.
    pub rotate_z_function_source: Option<String>,
    /// Parsed `TextureShiftXFunction`.
    pub texture_shift_x_function: Option<FunctionExpr>,
    /// Source text of `TextureShiftXFunction`.
    pub texture_shift_x_function_source: Option<String>,
    /// Parsed `TextureShiftYFunction`.
    pub texture_shift_y_function: Option<FunctionExpr>,
    /// Source text of `TextureShiftYFunction`.
    pub texture_shift_y_function_source: Option<String>,
    /// Parsed `TrackFollowerFunction`.
    pub track_follower_function: Option<FunctionExpr>,
    /// Source text of `TrackFollowerFunction`.
    pub track_follower_function_source: Option<String>,
    /// Parsed ScaleX/Y/Z functions.
    pub scale_functions: [Option<FunctionExpr>; 3],
    /// Authored ScaleX/Y/Z functions, including unsupported legacy expressions.
    pub scale_sources: [Option<String>; 3],
}

impl ObjectBlock {
    /// Returns the parsed expression for `key`, if that key was present.
    #[must_use]
    pub fn function(&self, key: FunctionKey) -> Option<&FunctionExpr> {
        self.function_slot(key).0.as_ref()
    }

    /// Returns the trimmed source formula for `key`, if that key was present.
    #[must_use]
    pub fn function_source(&self, key: FunctionKey) -> Option<&str> {
        self.function_slot(key).1.as_deref()
    }

    /// Returns the `(expression, source)` pair for a formula key.
    fn function_slot(&self, key: FunctionKey) -> (&Option<FunctionExpr>, &Option<String>) {
        match key {
            FunctionKey::State => (&self.state_function, &self.state_function_source),
            FunctionKey::TranslateX => (
                &self.translate_x_function,
                &self.translate_x_function_source,
            ),
            FunctionKey::TranslateY => (
                &self.translate_y_function,
                &self.translate_y_function_source,
            ),
            FunctionKey::TranslateZ => (
                &self.translate_z_function,
                &self.translate_z_function_source,
            ),
            FunctionKey::RotateX => (&self.rotate_x_function, &self.rotate_x_function_source),
            FunctionKey::RotateY => (&self.rotate_y_function, &self.rotate_y_function_source),
            FunctionKey::RotateZ => (&self.rotate_z_function, &self.rotate_z_function_source),
            FunctionKey::TextureShiftX => (
                &self.texture_shift_x_function,
                &self.texture_shift_x_function_source,
            ),
            FunctionKey::TextureShiftY => (
                &self.texture_shift_y_function,
                &self.texture_shift_y_function_source,
            ),
            FunctionKey::ScaleX => (&self.scale_functions[0], &self.scale_sources[0]),
            FunctionKey::ScaleY => (&self.scale_functions[1], &self.scale_sources[1]),
            FunctionKey::ScaleZ => (&self.scale_functions[2], &self.scale_sources[2]),
            FunctionKey::TrackFollower => (
                &self.track_follower_function,
                &self.track_follower_function_source,
            ),
        }
    }

    /// Stores a parsed formula and its source text for `key`.
    fn set_function(&mut self, key: FunctionKey, source: String, expression: FunctionExpr) {
        match key {
            FunctionKey::State => {
                self.state_function = Some(expression);
                self.state_function_source = Some(source);
            }
            FunctionKey::TranslateX => {
                self.translate_x_function = Some(expression);
                self.translate_x_function_source = Some(source);
            }
            FunctionKey::TranslateY => {
                self.translate_y_function = Some(expression);
                self.translate_y_function_source = Some(source);
            }
            FunctionKey::TranslateZ => {
                self.translate_z_function = Some(expression);
                self.translate_z_function_source = Some(source);
            }
            FunctionKey::RotateX => {
                self.rotate_x_function = Some(expression);
                self.rotate_x_function_source = Some(source);
            }
            FunctionKey::RotateY => {
                self.rotate_y_function = Some(expression);
                self.rotate_y_function_source = Some(source);
            }
            FunctionKey::RotateZ => {
                self.rotate_z_function = Some(expression);
                self.rotate_z_function_source = Some(source);
            }
            FunctionKey::TextureShiftX => {
                self.texture_shift_x_function = Some(expression);
                self.texture_shift_x_function_source = Some(source);
            }
            FunctionKey::TextureShiftY => {
                self.texture_shift_y_function = Some(expression);
                self.texture_shift_y_function_source = Some(source);
            }
            FunctionKey::ScaleX => {
                self.scale_functions[0] = Some(expression);
                self.scale_sources[0] = Some(source);
            }
            FunctionKey::ScaleY => {
                self.scale_functions[1] = Some(expression);
                self.scale_sources[1] = Some(source);
            }
            FunctionKey::ScaleZ => {
                self.scale_functions[2] = Some(expression);
                self.scale_sources[2] = Some(source);
            }
            FunctionKey::TrackFollower => {
                self.track_follower_function = Some(expression);
                self.track_follower_function_source = Some(source);
            }
        }
    }
}

/// One parsed section of an `.animated` document.
#[derive(Clone, Debug, PartialEq)]
pub enum AnimatedBlock {
    /// A parsed `[Include]` section.
    Include(IncludeBlock),
    /// A parsed `[Object]` section. Boxed to keep [`AnimatedBlock`] small.
    Object(Box<ObjectBlock>),
    /// A verbatim `[Sound]`, `[StateChangeSound]`, unknown section or leading
    /// preamble block.
    Preserved(PreservedBlock),
}

impl AnimatedBlock {
    /// Returns the kind of this block.
    #[must_use]
    pub fn kind(&self) -> AnimatedSectionKind {
        match self {
            Self::Include(_) => AnimatedSectionKind::Include,
            Self::Object(_) => AnimatedSectionKind::Object,
            Self::Preserved(block) => block.kind,
        }
    }

    /// Returns the one-based physical line number of the block's header.
    #[must_use]
    pub fn line(&self) -> usize {
        match self {
            Self::Include(block) => block.line,
            Self::Object(block) => block.line,
            Self::Preserved(block) => block.line,
        }
    }

    /// Returns the include data when this is an `[Include]` block.
    #[must_use]
    pub fn as_include(&self) -> Option<&IncludeBlock> {
        match self {
            Self::Include(block) => Some(block),
            _ => None,
        }
    }

    /// Returns the object data when this is an `[Object]` block.
    #[must_use]
    pub fn as_object(&self) -> Option<&ObjectBlock> {
        match self {
            Self::Object(block) => Some(block),
            _ => None,
        }
    }

    /// Returns the raw preserved data when this is a preserved block.
    #[must_use]
    pub fn as_preserved(&self) -> Option<&PreservedBlock> {
        match self {
            Self::Preserved(block) => Some(block),
            _ => None,
        }
    }
}

/// A line terminator exactly as it appeared in the source file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LineEnding {
    /// `\r\n`.
    CrLf,
    /// `\n`.
    Lf,
    /// `\r`.
    Cr,
    /// No terminator (only possible on the final line).
    None,
}

impl LineEnding {
    /// Returns the textual form of this terminator.
    const fn as_str(self) -> &'static str {
        match self {
            Self::CrLf => "\r\n",
            Self::Lf => "\n",
            Self::Cr => "\r",
            Self::None => "",
        }
    }
}

/// Byte order of a UTF-16 source file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Utf16Variant {
    /// Little-endian UTF-16 (starts with `FF FE`).
    Little,
    /// Big-endian UTF-16 (starts with `FE FF`).
    Big,
}

impl Utf16Variant {
    /// Returns the byte-order mark for this variant.
    const fn bom(self) -> [u8; 2] {
        match self {
            Self::Little => [0xFF, 0xFE],
            Self::Big => [0xFE, 0xFF],
        }
    }
}

/// One physical source line with its exact original terminator.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RawLine {
    /// Line content without its terminator.
    text: String,
    /// Exact terminator that followed this line.
    ending: LineEnding,
}

/// A section's span within the raw-line vector.
#[derive(Clone, Copy, Debug)]
struct SectionSpan {
    /// Section kind (or [`AnimatedSectionKind::Unknown`] for a preamble or an
    /// unrecognised section).
    kind: AnimatedSectionKind,
    /// First raw line belonging to the span (the header, or line 0 for a
    /// preamble).
    start: usize,
    /// Exclusive end of the span (index of the next section header, or the
    /// number of lines).
    end: usize,
    /// Index of the section header line (0 for a preamble).
    header: usize,
    /// Whether this span is leading text before the first section header.
    preamble: bool,
}

/// A lossless `.animated` document.
///
/// See the [module documentation](self) for the lossless and atomic-patching
/// guarantees. Documents are obtained from [`read_animated`],
/// [`read_animated_with_encoding`] or [`parse_animated`].
#[derive(Clone, Debug, PartialEq)]
pub struct AnimatedDocument {
    /// Source path used in diagnostics and recorded originally.
    source_path: PathBuf,
    /// Encoding detected or supplied when the document was loaded.
    encoding: TextEncoding,
    /// Raw lines with exact terminators.
    lines: Vec<RawLine>,
    /// Original file bytes, retained for exact unmodified write-back.
    original_bytes: Option<Vec<u8>>,
    /// Whether a patch has changed the document since it was loaded.
    modified: bool,
    /// Whether the document was decoded from a UTF-16 file (with its byte
    /// order); `None` for all encodings representable by [`TextEncoding`].
    utf16: Option<Utf16Variant>,
}

impl AnimatedDocument {
    /// Returns the source path recorded for this document.
    #[must_use]
    pub fn source_path(&self) -> &Path {
        &self.source_path
    }

    /// Returns the encoding of the document.
    ///
    /// Saving without an explicit encoding uses this encoding, and
    /// [`AnimatedDocument::render_bytes`] encodes the current text in it.
    #[must_use]
    pub fn encoding(&self) -> TextEncoding {
        self.encoding
    }

    /// Returns whether the document was decoded from a UTF-16 file.
    ///
    /// [`TextEncoding`] has no UTF-16 variant, so [`AnimatedDocument::encoding`]
    /// reports [`TextEncoding::Utf8`] for such files while this method reports
    /// `true`. Their byte order and byte-order mark are preserved by
    /// [`AnimatedDocument::render_bytes`] and
    /// [`AnimatedDocument::save_original`].
    #[must_use]
    pub fn is_utf16(&self) -> bool {
        self.utf16.is_some()
    }

    /// Returns the complete current document text.
    ///
    /// For an unmodified document this is exactly the decoded text that was
    /// loaded (without a byte-order mark; see the module documentation).
    #[must_use]
    pub fn render(&self) -> String {
        let capacity: usize = self
            .lines
            .iter()
            .map(|line| line.text.len() + line.ending.as_str().len())
            .sum();
        let mut rendered = String::with_capacity(capacity);
        for line in &self.lines {
            rendered.push_str(&line.text);
            rendered.push_str(line.ending.as_str());
        }
        rendered
    }

    /// Encodes the current document text in its original encoding.
    ///
    /// For an unmodified document read from disk, the original bytes are
    /// returned exactly, including any byte-order mark. After a patch the text
    /// is re-encoded; characters that the original codec cannot represent are
    /// reported as [`FormatError::Encoding`]. UTF-16 documents (see
    /// [`AnimatedDocument::is_utf16`]) are encoded back to UTF-16 with their
    /// original byte order and byte-order mark. Use
    /// [`AnimatedDocument::save_utf8`] or
    /// [`AnimatedDocument::save_with_encoding`] to export as UTF-8.
    pub fn render_bytes(&self) -> Result<Vec<u8>> {
        if !self.modified {
            if let Some(bytes) = &self.original_bytes {
                return Ok(bytes.clone());
            }
        }
        match self.utf16 {
            Some(variant) => Ok(encode_utf16(&self.render(), variant)),
            None => self.encode_current(self.encoding),
        }
    }

    /// Reparses the current raw lines into structured blocks.
    ///
    /// The result reflects the document's current state, including patches
    /// applied since loading. Leading comments/blank lines before the first
    /// section are returned as a leading [`AnimatedBlock::Preserved`] block with
    /// kind [`AnimatedSectionKind::Unknown`] and line `1`.
    pub fn blocks(&self) -> Result<Vec<AnimatedBlock>> {
        parse_blocks(&self.lines, &self.source_path)
    }

    /// Returns the number of `[Object]` sections.
    #[must_use]
    pub fn object_count(&self) -> usize {
        self.section_count(AnimatedSectionKind::Object)
    }

    /// Returns the number of `[Include]` sections.
    #[must_use]
    pub fn include_count(&self) -> usize {
        self.section_count(AnimatedSectionKind::Include)
    }

    /// Counts non-preamble sections of one kind.
    fn section_count(&self, kind: AnimatedSectionKind) -> usize {
        section_spans(&self.lines)
            .into_iter()
            .filter(|span| !span.preamble && span.kind == kind)
            .count()
    }

    /// Encodes the current text in `encoding` (without counting a leading BOM
    /// twice when one is present in the raw text).
    fn encode_current(&self, encoding: TextEncoding) -> Result<Vec<u8>> {
        self.encode_for(&self.source_path, encoding)
    }

    /// Encodes the current text in `encoding`, attributing failures to `path`.
    fn encode_for(&self, path: &Path, encoding: TextEncoding) -> Result<Vec<u8>> {
        let rendered = self.render();
        let text = rendered.strip_prefix('\u{feff}').unwrap_or(&rendered);
        encode_text(text, encoding).map_err(|error| FormatError::encoding(path, error.to_string()))
    }

    /// Writes the current text in its original encoding.
    ///
    /// An unmodified document loaded from disk is written back byte-for-byte.
    pub fn save(&self, path: &Path) -> Result<()> {
        self.save_original(path)
    }

    /// Writes the current text in an explicit encoding.
    ///
    /// The document's recorded encoding is not changed.
    pub fn save_with_encoding(&self, path: &Path, encoding: TextEncoding) -> Result<()> {
        let bytes = self.encode_for(path, encoding)?;
        write_bytes(path, &bytes)
    }

    /// Writes the current text as UTF-8 without a byte-order mark.
    pub fn save_utf8(&self, path: &Path) -> Result<()> {
        self.save_with_encoding(path, TextEncoding::Utf8)
    }

    /// Writes the current text in the document's original encoding.
    ///
    /// This is identical to [`AnimatedDocument::save`]. UTF-16 documents are
    /// written back as UTF-16 with their original byte order and byte-order
    /// mark; an unmodified document loaded from disk is written byte-for-byte.
    pub fn save_original(&self, path: &Path) -> Result<()> {
        if !self.modified {
            if let Some(bytes) = &self.original_bytes {
                return write_bytes(path, bytes);
            }
        }
        match self.utf16 {
            Some(variant) => write_bytes(path, &encode_utf16(&self.render(), variant)),
            None => write_text_file(path, &self.render(), self.encoding),
        }
    }

    /// Sets the `Position` of the `object_index`-th `[Object]` section.
    ///
    /// All three coordinates must be finite. The patch is atomic: on error the
    /// document is unchanged.
    pub fn set_object_position(&mut self, object_index: usize, position: [f64; 3]) -> Result<()> {
        let value = format_position(position);
        self.patch_canonical(
            AnimatedSectionKind::Object,
            object_index,
            "Position",
            &value,
        )
    }

    /// Sets the `States` list of the `object_index`-th `[Object]` section.
    ///
    /// State names are trimmed and joined with `", "`. Empty names and names
    /// containing `,`, `;` or line breaks are rejected atomically. Passing an
    /// empty list clears the key's value.
    pub fn set_object_states(&mut self, object_index: usize, states: &[String]) -> Result<()> {
        let mut cleaned = Vec::with_capacity(states.len());
        for state in states {
            let name = state.trim();
            if name.is_empty() || name.contains([',', ';', '\r', '\n']) {
                let line =
                    self.diagnostic_line(AnimatedSectionKind::Object, object_index, "States")?;
                return Err(FormatError::parse(
                    &self.source_path,
                    line,
                    format!("invalid state file name `{state}`"),
                ));
            }
            cleaned.push(name.to_owned());
        }
        let value = cleaned.join(", ");
        self.patch_canonical(AnimatedSectionKind::Object, object_index, "States", &value)
    }

    /// Sets the non-negative `RefreshRate` (seconds) of the
    /// `object_index`-th `[Object]` section.
    ///
    /// Negative and non-finite values are rejected atomically.
    pub fn set_object_refresh_rate(
        &mut self,
        object_index: usize,
        refresh_rate: f64,
    ) -> Result<()> {
        let value = format_number(refresh_rate);
        self.patch_canonical(
            AnimatedSectionKind::Object,
            object_index,
            "RefreshRate",
            &value,
        )
    }

    /// Sets one formula key of the `object_index`-th `[Object]` section.
    ///
    /// The formula is validated with [`parse_function`] before any bytes are
    /// changed. An invalid formula returns [`FormatError::Parse`] naming the
    /// source path and the one-based line of the key (or of its insertion
    /// point) and leaves the document unchanged.
    pub fn set_object_function(
        &mut self,
        object_index: usize,
        key: FunctionKey,
        formula: &str,
    ) -> Result<()> {
        self.patch_canonical(
            AnimatedSectionKind::Object,
            object_index,
            key.key_name(),
            formula.trim(),
        )
    }

    /// Sets an arbitrary key of the `object_index`-th `[Object]` section.
    ///
    /// Known keys are canonicalised and validated exactly like the dedicated
    /// setters: `Position`, `States`, `RefreshRate` and the formula keys
    /// use [`FunctionKey::from_key_name`]. Other keys (directions, damping,
    /// `*FunctionRPN`, `*Script`, arbitrary preserved keys) are written as
    /// given, without semantic validation, as long as the key and value do not
    /// disturb the line structure (`=`, `;` and line breaks are rejected in the
    /// key; `;` and line breaks are rejected in unknown values). A missing key
    /// is inserted at the end of the section span with the dominant line
    /// terminator, like the dedicated setters.
    pub fn set_object_value(&mut self, object_index: usize, key: &str, value: &str) -> Result<()> {
        let canonical = canonical_object_key(key)?;
        self.patch_canonical(
            AnimatedSectionKind::Object,
            object_index,
            &canonical,
            value.trim(),
        )
    }

    /// Read advanced fields while preserving the original spelling and comments in the document.
    pub fn section_fields(
        &self,
        kind: AnimatedSectionKind,
        index: usize,
    ) -> Result<Vec<(&'static str, String)>> {
        let span = select_span(&section_spans(&self.lines), kind, index)?;
        Ok(kind
            .field_names()
            .iter()
            .map(|&key| {
                let value = existing_key_line(&self.lines, span, key).map_or("", |(i, eq)| {
                    strip_comment(&self.lines[i].text)[eq + 1..].trim()
                });
                (key, value.into())
            })
            .collect())
    }

    /// Append a world sound, or attach a state-change sound directly to
    /// the specified object. The caller supplies a file path relative to
    /// this document, or a comma-separated state list for a state sound.
    pub fn add_sound(&mut self, object: Option<usize>, files: &str) -> Result<()> {
        let files = files.trim();
        if files.is_empty() || files.contains([';', '\n', '\r']) {
            return Err(FormatError::invalid_data(
                "Enter a sound file / 請輸入音效檔名",
            ));
        }
        let (at, kind, key) = if let Some(index) = object {
            let spans = section_spans(&self.lines);
            let span = select_span(&spans, AnimatedSectionKind::Object, index)?;
            if spans
                .iter()
                .any(|s| s.start == span.end && s.kind == AnimatedSectionKind::StateChangeSound)
            {
                return Err(FormatError::invalid_data(
                    "Edit the existing state sound / 請編輯現有狀態音效",
                ));
            }
            (
                span.end,
                "StateChangeSound",
                if files.contains(',') {
                    "FileNames"
                } else {
                    "FileName"
                },
            )
        } else {
            (self.lines.len(), "Sound", "FileName")
        };
        let mut candidate = self.lines.clone();
        insert_key_line(&mut candidate, at, key, files);
        let ending = candidate[at].ending;
        candidate.insert(
            at,
            RawLine {
                text: format!("[{kind}]"),
                ending,
            },
        );
        parse_blocks(&candidate, &self.source_path)?;
        self.lines = candidate;
        self.modified = true;
        Ok(())
    }

    /// Validate and patch an advanced field in one section. Other sound,
    /// script, RPN or unknown fields remain untouched.
    pub fn set_section_field(
        &mut self,
        kind: AnimatedSectionKind,
        index: usize,
        key: &str,
        value: &str,
    ) -> Result<()> {
        let value = value.trim();
        if !kind.field_names().contains(&key)
            || value.is_empty()
            || value.contains([';', '\r', '\n'])
        {
            return Err(FormatError::invalid_data(format!("Invalid {key} value")));
        }
        let error = |msg: &str| FormatError::invalid_data(format!("{key}: {msg}"));
        match key {
            "TextureOverride"
                if !matches!(value.to_ascii_lowercase().as_str(), "none" | "timetable") =>
            {
                return Err(error("None / Timetable"))
            }
            "PlayOnShow" | "PlayOnHide"
                if !matches!(
                    value.to_ascii_lowercase().as_str(),
                    "0" | "1" | "true" | "false"
                ) =>
            {
                return Err(error("true / false"))
            }
            "Radius" | "Volume" | "Pitch" => {
                parse_refresh_rate(value).map_err(|msg| error(&msg))?;
            }
            "PitchFunction" | "VolumeFunction" => {
                parse_function(value).map_err(|e| error(&e.to_string()))?;
            }
            "Axles" | "RotateXDamping" | "RotateYDamping" | "RotateZDamping" => {
                let mut parts = value
                    .split(',')
                    .map(|s| s.trim().parse::<f64>().ok().filter(|x| x.is_finite()));
                let (Some(Some(x)), Some(Some(y)), None) =
                    (parts.next(), parts.next(), parts.next())
                else {
                    return Err(error("Expected two numbers / 請輸入兩個數值"));
                };
                if key == "Axles" {
                    if x <= y {
                        return Err(error("Front > rear / 前軸位置須大於後軸"));
                    }
                } else if x <= 0. || y <= 0. {
                    return Err(error("Expected two positive values / 請輸入兩個正數"));
                }
            }
            _ => {}
        }
        self.patch_canonical(kind, index, key, value)
    }

    /// Sets the `Position` of the `include_index`-th `[Include]` section.
    ///
    /// All three coordinates must be finite. The patch is atomic: on error the
    /// document is unchanged.
    pub fn set_include_position(&mut self, include_index: usize, position: [f64; 3]) -> Result<()> {
        let value = format_position(position);
        self.patch_canonical(
            AnimatedSectionKind::Include,
            include_index,
            "Position",
            &value,
        )
    }

    /// Returns the one-based diagnostic line for a key within a section.
    fn diagnostic_line(
        &self,
        kind: AnimatedSectionKind,
        section_index: usize,
        key: &str,
    ) -> Result<usize> {
        let spans = section_spans(&self.lines);
        let span = select_span(&spans, kind, section_index)?;
        Ok(existing_key_line(&self.lines, span, key).map_or(span.end + 1, |(index, _)| index + 1))
    }

    /// Rewrites (or inserts) one key of one section atomically.
    fn patch_canonical(
        &mut self,
        kind: AnimatedSectionKind,
        section_index: usize,
        key: &str,
        value: &str,
    ) -> Result<()> {
        let spans = section_spans(&self.lines);
        let span = select_span(&spans, kind, section_index)?;
        let existing = existing_key_line(&self.lines, span, key);
        let diagnostic = existing.map_or(span.end + 1, |(index, _)| index + 1);

        validate_patch_value(key, value)
            .map_err(|message| FormatError::parse(&self.source_path, diagnostic, message))?;

        let mut candidate = self.lines.clone();
        if let Some((index, _)) = existing {
            let Some(rewritten) = rewrite_line_value(&candidate[index].text, value) else {
                return Err(FormatError::parse(
                    &self.source_path,
                    diagnostic,
                    format!("key `{key}` has no `=` to patch"),
                ));
            };
            candidate[index].text = rewritten;
        } else {
            insert_key_line(&mut candidate, span.end, key, value);
        }

        // Defensive reparse: guarantees the document never enters an invalid
        // state, even if an insertion landed in an unexpected position.
        parse_blocks(&candidate, &self.source_path)?;

        self.lines = candidate;
        self.modified = true;
        Ok(())
    }
}

/// Reads and parses an `.animated` file, auto-detecting its encoding.
///
/// UTF-8 (with or without BOM), UTF-16 with a BOM, Big5-HKSCS and Shift-JIS
/// are recognised. See [`AnimatedDocument::is_utf16`] for the UTF-16 case.
pub fn read_animated(path: &Path) -> Result<AnimatedDocument> {
    read_animated_with_encoding(path, None)
}

/// Reads and parses an `.animated` file with an optional explicit encoding.
///
/// When `explicit` is `None`, UTF-8 (with or without BOM), UTF-16 with a
/// little-endian or big-endian BOM, Big5-HKSCS and Shift-JIS are detected
/// automatically. An explicit encoding always takes precedence over automatic
/// detection, so UTF-16 files cannot be forced through this parameter (use
/// [`read_animated`] for them). The exact original bytes are retained so an
/// unmodified save reproduces the source byte-for-byte.
pub fn read_animated_with_encoding(
    path: &Path,
    explicit: Option<TextEncoding>,
) -> Result<AnimatedDocument> {
    let original = fs::read(path).map_err(|source| FormatError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    if explicit.is_none() {
        if let Some(variant) = utf16_bom(&original) {
            let text = decode_utf16(&original, variant)
                .map_err(|message| FormatError::encoding(path, message))?;
            let mut document = parse_animated(&text, path)?;
            document.encoding = TextEncoding::Utf8;
            document.utf16 = Some(variant);
            document.original_bytes = Some(original);
            document.modified = false;
            return Ok(document);
        }
    }
    let loaded = read_text_file(path, explicit)?;
    let mut document = parse_animated(&loaded.text, path)?;
    document.encoding = loaded.encoding;
    document.original_bytes = Some(original);
    document.modified = false;
    Ok(document)
}

/// Parses `.animated` text without touching the filesystem.
///
/// `source_path` is used only for diagnostics and as the recorded source path;
/// it does not need to exist. All sections are validated up front, so an
/// invalid formula or numeric field returns [`FormatError::Parse`] with that
/// path and the one-based line number. Unicode text with a leading BOM is
/// recorded as [`TextEncoding::Utf8Bom`]; otherwise the initial encoding is
/// [`TextEncoding::Utf8`]. Use [`read_animated`] to retain a legacy encoding.
pub fn parse_animated(text: &str, source_path: &Path) -> Result<AnimatedDocument> {
    let encoding = if text.starts_with('\u{feff}') {
        TextEncoding::Utf8Bom
    } else {
        TextEncoding::Utf8
    };
    let document = AnimatedDocument {
        source_path: source_path.to_path_buf(),
        encoding,
        lines: split_raw_lines(text),
        original_bytes: None,
        modified: false,
        utf16: None,
    };
    // Validate the whole document up front.
    document.blocks()?;
    Ok(document)
}

/// Returns the UTF-16 byte order indicated by a leading byte-order mark.
fn utf16_bom(bytes: &[u8]) -> Option<Utf16Variant> {
    match bytes.get(..2) {
        Some([0xFF, 0xFE]) => Some(Utf16Variant::Little),
        Some([0xFE, 0xFF]) => Some(Utf16Variant::Big),
        _ => None,
    }
}

/// Decodes a UTF-16 byte-order-marked byte slice into text.
///
/// The byte-order mark is removed. Unpaired surrogates and an odd byte count
/// are rejected so that decoding remains lossless.
fn decode_utf16(bytes: &[u8], variant: Utf16Variant) -> std::result::Result<String, String> {
    let body = bytes.get(2..).unwrap_or_default();
    if body.len() % 2 != 0 {
        return Err("UTF-16 content has an odd number of bytes".to_owned());
    }
    let units = body.chunks_exact(2).map(|pair| match variant {
        Utf16Variant::Little => u16::from_le_bytes([pair[0], pair[1]]),
        Utf16Variant::Big => u16::from_be_bytes([pair[0], pair[1]]),
    });
    let mut text = String::with_capacity(body.len() / 2);
    for decoded in char::decode_utf16(units) {
        match decoded {
            Ok(character) => text.push(character),
            Err(_) => {
                return Err("UTF-16 content contains an unpaired surrogate".to_owned());
            }
        }
    }
    Ok(text)
}

/// Encodes text as UTF-16 with the byte-order mark for `variant`.
fn encode_utf16(text: &str, variant: Utf16Variant) -> Vec<u8> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut bytes = Vec::with_capacity(2 + text.len() * 2);
    bytes.extend_from_slice(&variant.bom());
    for unit in text.encode_utf16() {
        match variant {
            Utf16Variant::Little => bytes.extend_from_slice(&unit.to_le_bytes()),
            Utf16Variant::Big => bytes.extend_from_slice(&unit.to_be_bytes()),
        }
    }
    bytes
}

/// Splits text into raw lines, retaining each line's exact terminator.
fn split_raw_lines(text: &str) -> Vec<RawLine> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'\r' => {
                let end = index;
                let (ending, next) = if bytes.get(index + 1) == Some(&b'\n') {
                    (LineEnding::CrLf, index + 2)
                } else {
                    (LineEnding::Cr, index + 1)
                };
                lines.push(RawLine {
                    text: text[start..end].to_owned(),
                    ending,
                });
                index = next;
                start = next;
            }
            b'\n' => {
                let end = index;
                lines.push(RawLine {
                    text: text[start..end].to_owned(),
                    ending: LineEnding::Lf,
                });
                index += 1;
                start = index;
            }
            _ => index += 1,
        }
    }
    if start < bytes.len() {
        lines.push(RawLine {
            text: text[start..].to_owned(),
            ending: LineEnding::None,
        });
    }
    lines
}

/// Returns the text before the first `;` comment delimiter.
fn strip_comment(text: &str) -> &str {
    match text.find(';') {
        Some(index) => &text[..index],
        None => text,
    }
}

/// Parses a `[section]` header line, returning the inner name.
fn header_name(text: &str) -> Option<String> {
    let effective = strip_comment(text);
    let trimmed = effective.trim_start_matches('\u{feff}').trim();
    let inner = trimmed.strip_prefix('[')?.strip_suffix(']')?;
    Some(inner.trim().to_owned())
}

/// Computes section spans over the raw lines.
///
/// Leading text before the first header becomes a preamble span with kind
/// [`AnimatedSectionKind::Unknown`]. Each header owns the lines up to (but not
/// including) the next header.
fn section_spans(lines: &[RawLine]) -> Vec<SectionSpan> {
    let headers: Vec<(usize, AnimatedSectionKind)> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            header_name(&line.text)
                .map(|name| (index, AnimatedSectionKind::from_section_name(&name)))
        })
        .collect();

    let mut spans = Vec::with_capacity(headers.len() + 1);
    let first_header = headers.first().map_or(lines.len(), |(index, _)| *index);
    if first_header > 0 {
        spans.push(SectionSpan {
            kind: AnimatedSectionKind::Unknown,
            start: 0,
            end: first_header,
            header: 0,
            preamble: true,
        });
    }
    for (position, (header, kind)) in headers.iter().enumerate() {
        let end = headers
            .get(position + 1)
            .map_or(lines.len(), |(next, _)| *next);
        spans.push(SectionSpan {
            kind: *kind,
            start: *header,
            end,
            header: *header,
            preamble: false,
        });
    }
    spans
}

/// Selects the `section_index`-th non-preamble section of `kind`.
fn select_span(
    spans: &[SectionSpan],
    kind: AnimatedSectionKind,
    section_index: usize,
) -> Result<SectionSpan> {
    let mut matching = spans
        .iter()
        .filter(|span| !span.preamble && span.kind == kind);
    if let Some(span) = matching.nth(section_index) {
        return Ok(*span);
    }
    let count = spans
        .iter()
        .filter(|span| !span.preamble && span.kind == kind)
        .count();
    Err(FormatError::invalid_data(format!(
        "{} index {} is out of range; the document contains {} [{}] section(s)",
        kind.name().to_ascii_lowercase(),
        section_index,
        count,
        kind.name()
    )))
}

/// Parses all blocks from raw lines, validating every known field.
fn parse_blocks(lines: &[RawLine], source_path: &Path) -> Result<Vec<AnimatedBlock>> {
    let spans = section_spans(lines);
    let mut blocks = Vec::with_capacity(spans.len());
    for span in spans {
        if span.preamble {
            blocks.push(AnimatedBlock::Preserved(PreservedBlock {
                kind: AnimatedSectionKind::Unknown,
                line: 1,
                raw: raw_span(lines, span.start, span.end),
            }));
            continue;
        }
        match span.kind {
            AnimatedSectionKind::Include => {
                blocks.push(AnimatedBlock::Include(parse_include(
                    lines,
                    span,
                    source_path,
                )?));
            }
            AnimatedSectionKind::Object => {
                blocks.push(AnimatedBlock::Object(Box::new(parse_object(
                    lines,
                    span,
                    source_path,
                )?)));
            }
            _ => {
                blocks.push(AnimatedBlock::Preserved(PreservedBlock {
                    kind: span.kind,
                    line: span.header + 1,
                    raw: raw_span(lines, span.start, span.end),
                }));
            }
        }
    }
    Ok(blocks)
}

/// Concatenates the raw text, with terminators, of `lines[start..end]`.
fn raw_span(lines: &[RawLine], start: usize, end: usize) -> String {
    let mut raw = String::new();
    for line in lines.get(start..end).unwrap_or_default() {
        raw.push_str(&line.text);
        raw.push_str(line.ending.as_str());
    }
    raw
}

/// Parses an `[Include]` section.
fn parse_include(lines: &[RawLine], span: SectionSpan, source_path: &Path) -> Result<IncludeBlock> {
    let mut position = [0.0; 3];
    let mut files = Vec::new();
    for index in (span.header + 1)..span.end.min(lines.len()) {
        let line_number = index + 1;
        let Some(line) = lines.get(index) else {
            continue;
        };
        let effective = strip_comment(&line.text);
        let trimmed = effective.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(equals) = trimmed.find('=') {
            let key = trimmed[..equals].trim();
            let value = trimmed[equals + 1..].trim();
            if key.eq_ignore_ascii_case("position") {
                position = parse_position(value).map_err(|message| {
                    FormatError::parse(
                        source_path,
                        line_number,
                        format!("invalid Position: {message}"),
                    )
                })?;
            }
        } else {
            files.push(crate::text::trim_reference(trimmed).to_owned());
        }
    }
    Ok(IncludeBlock {
        line: span.header + 1,
        position,
        files,
    })
}

/// Parses an `[Object]` section.
fn parse_object(lines: &[RawLine], span: SectionSpan, source_path: &Path) -> Result<ObjectBlock> {
    let mut block = ObjectBlock {
        line: span.header + 1,
        position: [0.0; 3],
        states: Vec::new(),
        refresh_rate: 0.0,
        translation_axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        rotation_axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        texture_axes: [[1., 0.], [0., 1.]],
        state_function: None,
        state_function_source: None,
        translate_x_function: None,
        translate_x_function_source: None,
        translate_y_function: None,
        translate_y_function_source: None,
        translate_z_function: None,
        translate_z_function_source: None,
        rotate_x_function: None,
        rotate_x_function_source: None,
        rotate_y_function: None,
        rotate_y_function_source: None,
        rotate_z_function: None,
        rotate_z_function_source: None,
        texture_shift_x_function: None,
        texture_shift_x_function_source: None,
        texture_shift_y_function: None,
        texture_shift_y_function_source: None,
        track_follower_function: None,
        track_follower_function_source: None,
        scale_functions: Default::default(),
        scale_sources: Default::default(),
    };
    for index in (span.header + 1)..span.end.min(lines.len()) {
        let line_number = index + 1;
        let Some(line) = lines.get(index) else {
            continue;
        };
        let effective = strip_comment(&line.text);
        let trimmed = effective.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(equals) = trimmed.find('=') else {
            // Bare lines in an object section are not meaningful; preserve them.
            continue;
        };
        let key = trimmed[..equals].trim();
        let value = trimmed[equals + 1..].trim();
        if key.eq_ignore_ascii_case("position") {
            block.position = parse_position(value).map_err(|message| {
                FormatError::parse(
                    source_path,
                    line_number,
                    format!("invalid Position: {message}"),
                )
            })?;
        } else if key.eq_ignore_ascii_case("states") {
            block.states = parse_states(value);
        } else if key.eq_ignore_ascii_case("refreshrate") {
            block.refresh_rate = parse_refresh_rate(value).map_err(|message| {
                FormatError::parse(
                    source_path,
                    line_number,
                    format!("invalid RefreshRate: {message}"),
                )
            })?;
        } else if let Some(function_key) = FunctionKey::from_key_name(key) {
            let parsed = parse_function(value);
            // These keys used to be opaque. Loading an unrecognised legacy
            // formula must not prevent editing the rest of the document.
            if parsed.is_err() {
                if let Some(axis) = [
                    FunctionKey::ScaleX,
                    FunctionKey::ScaleY,
                    FunctionKey::ScaleZ,
                ]
                .iter()
                .position(|k| *k == function_key)
                {
                    block.scale_sources[axis] = Some(value.to_owned());
                    continue;
                }
            }
            let expression = parsed.map_err(|error| {
                FormatError::parse(
                    source_path,
                    line_number,
                    format!("invalid {} formula: {error}", function_key.key_name()),
                )
            })?;
            block.set_function(function_key, value.to_owned(), expression);
        } else if key.to_ascii_lowercase().ends_with("direction") {
            // Legacy directions were previously raw, so retain malformed lines
            // and fall back to the last valid axis instead of rejecting a file.
            let axis = match key.to_ascii_lowercase().as_str() {
                "translatexdirection" => &mut block.translation_axes[0][..],
                "translateydirection" => &mut block.translation_axes[1][..],
                "translatezdirection" => &mut block.translation_axes[2][..],
                "rotatexdirection" => &mut block.rotation_axes[0][..],
                "rotateydirection" => &mut block.rotation_axes[1][..],
                "rotatezdirection" => &mut block.rotation_axes[2][..],
                "textureshiftxdirection" => &mut block.texture_axes[0][..],
                "textureshiftydirection" => &mut block.texture_axes[1][..],
                _ => continue,
            };
            if let Ok(numbers) = value
                .split(',')
                .map(|n| n.trim().parse::<f64>())
                .collect::<std::result::Result<Vec<_>, _>>()
            {
                if numbers.len() == axis.len() && numbers.iter().all(|x| x.is_finite()) {
                    axis.copy_from_slice(&numbers);
                }
            }
        }
        // Every other key (damping, RPN/Script, Axles,
        // TextureOverride, unknown) is preserved raw and not validated.
    }
    Ok(block)
}

/// Parses a three-component `Position` value.
fn parse_position(value: &str) -> FieldResult<[f64; 3]> {
    let parts: Vec<&str> = value.split(',').collect();
    if parts.len() != 3 {
        return Err(format!(
            "expected 3 comma-separated numbers, but got {}",
            parts.len()
        ));
    }
    let mut numbers = [0.0; 3];
    for (index, part) in parts.iter().enumerate() {
        let text = part.trim();
        if text.is_empty() {
            return Err("expected 3 comma-separated numbers, but found an empty value".to_owned());
        }
        let number = text
            .parse::<f64>()
            .map_err(|_| format!("`{text}` is not a number"))?;
        if !number.is_finite() {
            return Err(format!("`{text}` is not a finite number"));
        }
        numbers[index] = number;
    }
    Ok(numbers)
}

/// Parses a non-negative, finite `RefreshRate` value.
fn parse_refresh_rate(value: &str) -> FieldResult<f64> {
    let text = value.trim();
    let number = text
        .parse::<f64>()
        .map_err(|_| format!("`{text}` is not a number"))?;
    if !number.is_finite() {
        return Err(format!("`{text}` is not a finite number"));
    }
    if number < 0.0 {
        return Err(format!("expected a non-negative number, got `{text}`"));
    }
    Ok(if number == 0.0 { 0.0 } else { number })
}

/// Parses a `States` comma list, ignoring empty entries.
fn parse_states(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(crate::text::trim_reference)
        .filter(|state| !state.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Formats a finite coordinate for rewriting.
fn format_number(value: f64) -> String {
    if value == 0.0 {
        "0".to_owned()
    } else {
        format!("{value}")
    }
}

/// Formats a `Position` value as `x, y, z`.
fn format_position(position: [f64; 3]) -> String {
    format!(
        "{}, {}, {}",
        format_number(position[0]),
        format_number(position[1]),
        format_number(position[2])
    )
}

/// Canonicalises a requested object key name, validating its syntax.
///
/// Known names are returned in their canonical spelling; unknown names are
/// returned trimmed, exactly as supplied, so arbitrary preserved keys can be
/// patched.
fn canonical_object_key(requested: &str) -> Result<String> {
    let trimmed = requested.trim();
    if trimmed.is_empty()
        || trimmed.contains(['=', ';', '\r', '\n'])
        || trimmed.starts_with('\u{feff}')
    {
        return Err(FormatError::invalid_data(format!(
            "invalid key name `{requested}`"
        )));
    }
    let canonical = if trimmed.eq_ignore_ascii_case("position") {
        "Position"
    } else if trimmed.eq_ignore_ascii_case("states") {
        "States"
    } else if trimmed.eq_ignore_ascii_case("refreshrate") {
        "RefreshRate"
    } else if let Some(function_key) = FunctionKey::from_key_name(trimmed) {
        function_key.key_name()
    } else {
        return Ok(trimmed.to_owned());
    };
    Ok(canonical.to_owned())
}

/// Validates a value that is about to be written for `key`.
fn validate_patch_value(key: &str, value: &str) -> FieldResult<()> {
    // No value may introduce a new physical line: every patch rewrites only
    // the value bytes of one existing (or one inserted) line.
    if value.contains(['\r', '\n']) {
        return Err(format!("value for `{key}` must not contain line breaks"));
    }
    if let Some(function_key) = FunctionKey::from_key_name(key) {
        parse_function(value)
            .map(|_| ())
            .map_err(|error| format!("invalid {} formula: {error}", function_key.key_name()))
    } else if key.eq_ignore_ascii_case("position") {
        parse_position(value)
            .map(|_| ())
            .map_err(|message| format!("invalid Position: {message}"))
    } else if key.eq_ignore_ascii_case("states") {
        validate_states(value)
    } else if key.eq_ignore_ascii_case("refreshrate") {
        parse_refresh_rate(value)
            .map(|_| ())
            .map_err(|message| format!("invalid RefreshRate: {message}"))
    } else if value.contains(';') {
        Err(format!("value for `{key}` must not contain `;`"))
    } else {
        Ok(())
    }
}

/// Validates the textual form of a `States` value.
fn validate_states(value: &str) -> FieldResult<()> {
    for state in parse_states(value) {
        if state.contains(['\r', '\n', ';']) {
            return Err(format!(
                "invalid state file name `{state}`: must not contain `;` or line breaks"
            ));
        }
    }
    Ok(())
}

/// Finds the last line in `span` assigning `key`, returning its line index and
/// the byte index of the first `=`.
fn existing_key_line(lines: &[RawLine], span: SectionSpan, key: &str) -> Option<(usize, usize)> {
    let start = span.header + 1;
    let end = span.end.min(lines.len());
    let mut found = None;
    for index in start.min(end)..end {
        let Some(line) = lines.get(index) else {
            continue;
        };
        let effective = strip_comment(&line.text);
        if let Some(equals) = effective.find('=') {
            if effective[..equals].trim().eq_ignore_ascii_case(key) {
                found = Some((index, equals));
            }
        }
    }
    found
}

/// Replaces only the value bytes of a key line, preserving key casing, spacing
/// and any trailing inline `; comment`.
fn rewrite_line_value(line: &str, new_value: &str) -> Option<String> {
    let comment_start = line.find(';').unwrap_or(line.len());
    let equals = line[..comment_start].find('=')?;
    let after = equals + 1;
    let region = &line[after..comment_start];
    let trimmed = region.trim();
    if !trimmed.is_empty() {
        let start = after + (region.len() - region.trim_start().len());
        let end = start + trimmed.len();
        let mut rewritten = String::with_capacity(line.len() + new_value.len());
        rewritten.push_str(&line[..start]);
        rewritten.push_str(new_value);
        rewritten.push_str(&line[end..]);
        Some(rewritten)
    } else if new_value.is_empty() {
        Some(line.to_owned())
    } else {
        // The key exists but its value is currently empty. Keep the spacing
        // around `=` intact and insert the new value in that gap.
        let mut rewritten = String::with_capacity(line.len() + new_value.len() + 1);
        if region.is_empty() {
            rewritten.push_str(&line[..after]);
            rewritten.push(' ');
            rewritten.push_str(new_value);
            rewritten.push_str(&line[after..]);
        } else {
            let first = region.chars().next().map_or(0, char::len_utf8);
            let insertion = after + first;
            rewritten.push_str(&line[..insertion]);
            rewritten.push_str(new_value);
            rewritten.push_str(&line[insertion..]);
        }
        Some(rewritten)
    }
}

/// Determines the document's dominant line terminator.
///
/// The most frequent ending wins; ties are broken by the first ending
/// encountered in document order. A document without any terminator defaults
/// to `\n`.
fn dominant_line_ending(lines: &[RawLine]) -> LineEnding {
    let mut crlf = 0usize;
    let mut lf = 0usize;
    let mut cr = 0usize;
    for line in lines {
        match line.ending {
            LineEnding::CrLf => crlf += 1,
            LineEnding::Lf => lf += 1,
            LineEnding::Cr => cr += 1,
            LineEnding::None => {}
        }
    }
    let max = crlf.max(lf).max(cr);
    if max == 0 {
        return LineEnding::Lf;
    }
    for line in lines {
        let count = match line.ending {
            LineEnding::CrLf => crlf,
            LineEnding::Lf => lf,
            LineEnding::Cr => cr,
            LineEnding::None => continue,
        };
        if count == max {
            return line.ending;
        }
    }
    LineEnding::Lf
}

/// Inserts a new `Key = value` line at `at`, using the dominant terminator.
///
/// When inserting at the end of a file whose last line has no terminator, that
/// existing line first receives the dominant terminator so the new key starts
/// on its own physical line.
fn insert_key_line(lines: &mut Vec<RawLine>, at: usize, key: &str, value: &str) {
    let ending = dominant_line_ending(lines);
    let text = if value.is_empty() {
        format!("{key} =")
    } else {
        format!("{key} = {value}")
    };
    let at = at.min(lines.len());
    if at == lines.len() {
        if let Some(last) = lines.last_mut() {
            if last.ending == LineEnding::None {
                last.ending = ending;
            }
        }
    }
    lines.insert(at, RawLine { text, ending });
}

/// Writes bytes to `path`, mapping I/O failures to [`FormatError::Io`].
fn write_bytes(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::write(path, bytes).map_err(|source| FormatError::Io {
        path: path.to_path_buf(),
        source,
    })
}
