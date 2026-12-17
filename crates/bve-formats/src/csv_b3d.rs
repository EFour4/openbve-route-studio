//! openBVE MeshBuilder `.csv` and `.b3d` readers and writers.
//!
//! Both formats describe the same procedural mesh-builder language. Classic
//! `.csv` objects use `Name,arg,...` lines, while `.b3d` objects use
//! `Name arg,...` lines with `[MeshBuilder]` section headers. Commands are
//! case-insensitive, a `;` starts a comment that runs to the end of the line,
//! and unknown commands (including `[Texture]` section headers) are skipped.
//!
//! # Execution model
//!
//! A parser starts with no builder. Every `CreateMeshBuilder` / `[MeshBuilder]`
//! header flushes the previous builder into [`Mesh`] and opens a new one; a
//! geometry command before the first header implicitly opens a builder. Each
//! builder starts with one default [`Material`] and appends vertices and faces
//! as commands are executed in source order.
//! Colour, emissive, texture, key and blend commands update independent fields
//! of one material shared by all faces, regardless of command order. Only
//! explicit All commands affect previously flushed builders.
//!
//! Each nonempty builder produces one compact [`SubMesh`] in source vertex
//! order. Its material index is zero. Provenance fields `first_line` and
//! `last_line` delimit the whole source builder section (one-based, counting
//! every physical line, including comments and blank lines before the last
//! command).
//!
//! # Transforms
//!
//! `Translate`, `Scale`, `Rotate`, `Shear` and `Mirror` act on the geometry
//! that already exists in the current builder — vertices added later are not
//! affected. Their `...All` variants perform the same operation on every
//! previously flushed submesh as well, matching openBVE's
//! `StaticObject.Apply*` calls. All geometry stays in native openBVE
//! left-handed coordinates.
//!
//! * Translation adds to positions and leaves normals untouched.
//! * Scaling multiplies positions, transforms normals with the official
//!   inverse-scale renormalisation (the inverse-transpose for a diagonal
//!   scale), and reverses face winding when the determinant `x*y*z` is
//!   negative. Zero scale factors are rejected.
//! * Rotation uses the official Rodrigues formula from `Vector3.Rotate`, with
//!   the axis normalised first (a zero axis defaults to `(1, 0, 0)`), the
//!   angle given in degrees and positions and normals rotated about the
//!   origin. A zero angle is a no-op.
//! * Shear uses the official displacement
//!   `p += s * (ratio * dot(d, p))` and normal update
//!   `n = normalize(n - d * (ratio * dot(s, n)))`.
//! * Mirror negates the selected axes of positions and normals and reverses
//!   face winding when an odd number of *position* axes is mirrored. Unlike
//!   openBVE's `MeshBuilder.ApplyMirror`, the Z normal flag correctly negates
//!   the Z normal component.
//!
//! # Primitives
//!
//! `Cube` matches `Primitives/Cube.cs`: eight vertices `(±x, ±y, ±z)` and six
//! outward-facing quads in the official vertex order. `Cylinder` matches
//! `Primitives/Cylinder.cs`: `2 * n` vertices, `n` side quads, a lower cap when
//! `lowerRadius > 0`, an upper cap when `upperRadius > 0`, radii used as
//! absolute values, and `ns = -1` when `height < 0`, which flips both the
//! winding and the official side normals. Caps additionally require `n >= 3`:
//! for the legacy `Cylinder,2,...` case the two side quads are still emitted,
//! but the two-vertex caps (which cannot form a valid face) are omitted. Because
//! the shared mesh model stores one normal per vertex, the official per-corner
//! side normals are stored on the ring vertices; caps reuse those ring vertices
//! and therefore carry the side normals as well.
//!
//! # Normals
//!
//! `AddVertex` accepts an optional normal which is normalised exactly like
//! openBVE's `GetNextVertex`; missing or zero normals stay zero. `Scale` and
//! `Shear` keep normals unit length. `GenerateNormals` / `Normals` is an
//! **editor extension**: openBVE itself silently ignores the command. Here it
//! computes area-weighted smooth vertex normals (Newell's method, whose vector
//! equals twice the area times the outward algebraic normal) over the faces
//! present in the current builder at that point and replaces the normals of
//! every builder vertex (vertices not referenced by any face become zero).
//! `GenerateNormals` is never emitted by the writer: the writer preserves the
//! normals already present in the mesh and writes them explicitly on every
//! `AddVertex`/`Vertex`.
//!
//! # Strict parsing and legacy compatibility
//!
//! [`parse_csv`] and [`parse_b3d`] are strict: malformed known commands return
//! [`FormatError::Parse`] with the physical one-based line and the offending
//! token. The file-reading entry points ([`read_csv`], [`read_b3d`], their
//! `_with_encoding` variants and [`read_mesh_file`]) first try the strict
//! parser and, if it rejects the file, retry with a compatible legacy parser
//! used for real-world objects. That parser follows openBVE's
//! warning-and-recover behaviour: missing or short vectors and coordinates
//! default to zero; malformed numeric components use their longest numeric
//! prefix (VB6-compatible) or zero, with surrounding quotes and dash variants
//! tolerated; a face or coordinate command with a non-numeric or out-of-range
//! vertex index is skipped; colour channels are clamped to `0..=255`;
//! colour, transparency and blend commands with too few arguments are
//! ignored; a `Cylinder` with an unusable face count uses 8 faces while
//! missing radii/height default to 1; zero scale factors are replaced with 1;
//! and a missing `Mirror` argument means "do not mirror". `parse_*` never uses
//! this lenient path, so strict callers keep full diagnostics.
//!
//! # Writer
//!
//! [`serialize_csv`] and [`serialize_b3d`] emit one `CreateMeshBuilder` /
//! `[MeshBuilder]` section per [`SubMesh`], with baked geometry (transforms are
//! never re-run) and explicit positions, normals and UVs. Material attributes
//! are written back exactly: colour (including alpha), emissive colour, blend
//! mode, glow half-distance and attenuation, daytime/nighttime texture paths
//! and the decal colour key. Secondary UVs, light maps, text attributes, wrap mode,
//! crossfade and shadow settings are retained. Material commands precede the
//! geometry except for `SetColor` and `SetEmissiveColor`, which must follow the
//! faces to take effect under the semantics above. Zero primary UVs are omitted
//! unless a secondary UV pair is present. Empty meshes serialise to an empty string.
//!
//! Re-parsing writer output yields sequential `builder_index` values starting
//! at zero and `material_index == 0` for every emitted builder. `source_path` is set from the path passed to the reader or to
//! `parse_*`. `SubMesh::name` and the provenance line numbers are not part of
//! the wire format. The OBJ-only [`Material::emissive_texture`] and
//! [`Material::opacity_texture`] fields cannot be expressed by CSV/B3D and are
//! omitted by these writers; they are retained only in the in-memory mesh.
//!
//! # Encodings
//!
//! [`read_csv`] / [`read_b3d`] auto-detect UTF-8 (with or without BOM), Big5
//! and Shift-JIS through [`crate::text::read_text_file`]; the `*_with_encoding`
//! readers accept an explicit override (`None` means auto-detect). Writers use
//! UTF-8 without a BOM by default and the requested encoding through
//! `write_*_with_encoding`. To save a file back in its original encoding,
//! decode it with [`crate::text::read_text_file`], parse the returned text and
//! pass `loaded.encoding` to `write_*_with_encoding`. Output uses `\n` line
//! endings.

use std::path::Path;

use bve_core::encoding::TextEncoding;
use glam::{DVec2, DVec3};

use crate::error::{FormatError, Result};
use crate::mesh::{
    BlendMode, BuilderProvenance, Face, GlowAttenuationMode, Material, Mesh, MeshSourceFormat,
    SubMesh, Vertex,
};
use crate::text::{read_text_file, split_lines, strip_bom, write_text_file};

/// Reads a `.csv` MeshBuilder object from text.
///
/// `path` is used for diagnostics and stored as
/// [`BuilderProvenance::source_path`]; the file is not read from disk. Parsing
/// is strict: malformed known commands return [`FormatError::Parse`] with the
/// physical one-based line. Use [`read_csv`] for the lenient compatibility
/// mode used on real legacy assets.
pub fn parse_csv(text: &str, path: &Path) -> Result<Mesh> {
    parse_source(text, path, MeshSourceFormat::Csv, ParseMode::Strict)
}

/// Reads a `.b3d` MeshBuilder object from text.
///
/// `path` is used for diagnostics and stored as
/// [`BuilderProvenance::source_path`]; the file is not read from disk. Parsing
/// is strict: malformed known commands return [`FormatError::Parse`] with the
/// physical one-based line. Use [`read_b3d`] for the lenient compatibility
/// mode used on real legacy assets.
pub fn parse_b3d(text: &str, path: &Path) -> Result<Mesh> {
    parse_source(text, path, MeshSourceFormat::B3d, ParseMode::Strict)
}

/// Reads a `.csv` MeshBuilder object, auto-detecting its text encoding.
///
/// The file is first parsed strictly; if that fails (as it does for many
/// real-world legacy objects with malformed numbers, short argument lists or
/// out-of-range face indices) the compatible parser is used instead, which
/// follows openBVE's warning-and-recover behaviour. Use [`parse_csv`] when
/// strict diagnostics are required.
pub fn read_csv(path: &Path) -> Result<Mesh> {
    read_csv_with_encoding(path, None)
}

/// Reads a `.csv` MeshBuilder object with an optional explicit encoding.
///
/// Passing `None` auto-detects UTF-8, Big5 or Shift-JIS. The detected or
/// supplied encoding is not stored in the returned mesh. Like [`read_csv`],
/// this falls back to the compatible parser when strict parsing fails.
pub fn read_csv_with_encoding(path: &Path, encoding: Option<TextEncoding>) -> Result<Mesh> {
    let loaded = read_text_file(path, encoding)?;
    parse_for_read(&loaded.text, path, MeshSourceFormat::Csv)
}

/// Reads a `.b3d` MeshBuilder object, auto-detecting its text encoding.
///
/// Falls back to the compatible parser when strict parsing fails; see
/// [`read_csv`].
pub fn read_b3d(path: &Path) -> Result<Mesh> {
    read_b3d_with_encoding(path, None)
}

/// Reads a `.b3d` MeshBuilder object with an optional explicit encoding.
///
/// Passing `None` auto-detects UTF-8, Big5 or Shift-JIS. The detected or
/// supplied encoding is not stored in the returned mesh. Like [`read_b3d`],
/// this falls back to the compatible parser when strict parsing fails.
pub fn read_b3d_with_encoding(path: &Path, encoding: Option<TextEncoding>) -> Result<Mesh> {
    let loaded = read_text_file(path, encoding)?;
    parse_for_read(&loaded.text, path, MeshSourceFormat::B3d)
}

/// Serialises a mesh as canonical structured `.csv`.
///
/// The mesh is expected to be valid ([`Mesh::validate`]); use
/// [`try_serialize_csv`] or [`write_csv`] when validation errors must be
/// reported. Transforms are never re-run: geometry is written in its stored,
/// baked state.
#[must_use]
pub fn serialize_csv(mesh: &Mesh) -> String {
    serialize_mesh(mesh, MeshSourceFormat::Csv)
}

/// Serialises a mesh as canonical structured `.b3d`.
///
/// See [`serialize_csv`] for the writer contract.
#[must_use]
pub fn serialize_b3d(mesh: &Mesh) -> String {
    serialize_mesh(mesh, MeshSourceFormat::B3d)
}

/// Validates `mesh` and serialises it as canonical structured `.csv`.
pub fn try_serialize_csv(mesh: &Mesh) -> Result<String> {
    mesh.validate().map_err(FormatError::invalid_data)?;
    Ok(serialize_csv(mesh))
}

/// Validates `mesh` and serialises it as canonical structured `.b3d`.
pub fn try_serialize_b3d(mesh: &Mesh) -> Result<String> {
    mesh.validate().map_err(FormatError::invalid_data)?;
    Ok(serialize_b3d(mesh))
}

/// Validates and writes a `.csv` MeshBuilder object as UTF-8 without a BOM.
pub fn write_csv(path: &Path, mesh: &Mesh) -> Result<()> {
    write_csv_with_encoding(path, mesh, TextEncoding::Utf8)
}

/// Validates and writes a `.csv` MeshBuilder object in the given encoding.
///
/// Characters the codec cannot represent are reported as an encoding error by
/// [`crate::text::write_text_file`].
pub fn write_csv_with_encoding(path: &Path, mesh: &Mesh, encoding: TextEncoding) -> Result<()> {
    let text = try_serialize_csv(mesh)?;
    write_text_file(path, &text, encoding)
}

/// Validates and writes a `.b3d` MeshBuilder object as UTF-8 without a BOM.
pub fn write_b3d(path: &Path, mesh: &Mesh) -> Result<()> {
    write_b3d_with_encoding(path, mesh, TextEncoding::Utf8)
}

/// Validates and writes a `.b3d` MeshBuilder object in the given encoding.
///
/// Characters the codec cannot represent are reported as an encoding error by
/// [`crate::text::write_text_file`].
pub fn write_b3d_with_encoding(path: &Path, mesh: &Mesh, encoding: TextEncoding) -> Result<()> {
    let text = try_serialize_b3d(mesh)?;
    write_text_file(path, &text, encoding)
}

/// Reads a mesh object, choosing CSV or B3D from the path extension
/// (case-insensitive).
///
/// Only `.csv` and `.b3d` are supported; any other extension yields
/// [`FormatError::Unsupported`].
pub fn read_mesh_file(path: &Path) -> Result<Mesh> {
    match extension_format(path) {
        Some(MeshSourceFormat::Csv) => read_csv(path),
        Some(MeshSourceFormat::B3d) => read_b3d(path),
        _ => Err(FormatError::Unsupported {
            path: path.to_path_buf(),
            message: "mesh file extension must be .csv or .b3d".to_owned(),
        }),
    }
}

/// Writes a mesh object as UTF-8, choosing CSV or B3D from the path extension
/// (case-insensitive).
///
/// Only `.csv` and `.b3d` are supported; any other extension yields
/// [`FormatError::Unsupported`].
pub fn write_mesh_file(path: &Path, mesh: &Mesh) -> Result<()> {
    match extension_format(path) {
        Some(MeshSourceFormat::Csv) => write_csv(path, mesh),
        Some(MeshSourceFormat::B3d) => write_b3d(path, mesh),
        _ => Err(FormatError::Unsupported {
            path: path.to_path_buf(),
            message: "mesh file extension must be .csv or .b3d".to_owned(),
        }),
    }
}

fn extension_format(path: &Path) -> Option<MeshSourceFormat> {
    let extension = path.extension()?.to_str()?;
    if extension.eq_ignore_ascii_case("csv") {
        Some(MeshSourceFormat::Csv)
    } else if extension.eq_ignore_ascii_case("b3d") {
        Some(MeshSourceFormat::B3d)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// How misparsed legacy commands are handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParseMode {
    /// Reject malformed known commands with a line diagnostic.
    Strict,
    /// Recover like openBVE: malformed numeric components fall back to their
    /// leading numeric prefix or zero, short argument lists are padded with
    /// zeros, out-of-range faces and unusable coordinates are skipped, colour
    /// channels are clamped, and incomplete colour/transparency/blend commands
    /// are ignored.
    Compatible,
}

/// Parses for the file-reading API: strict first, then the compatible legacy
/// parser if strict parsing rejects the file.
fn parse_for_read(text: &str, path: &Path, format: MeshSourceFormat) -> Result<Mesh> {
    match parse_source(text, path, format, ParseMode::Strict) {
        Ok(mesh) => Ok(mesh),
        Err(_) => parse_source(text, path, format, ParseMode::Compatible),
    }
}

fn parse_source(
    text: &str,
    path: &Path,
    format: MeshSourceFormat,
    mode: ParseMode,
) -> Result<Mesh> {
    let mut parser = Parser {
        path,
        format,
        mesh: Mesh::new(),
        builder: None,
        next_builder_index: 0,
    };
    let (lines, _) = split_lines(strip_bom(text));
    for (index, line) in lines.iter().enumerate() {
        let line_number = index.saturating_add(1);
        let Some((command, args)) = tokenize_line(line, format) else {
            continue;
        };
        let context = LineContext {
            path,
            line: line_number,
            command: command.to_owned(),
            mode,
        };
        let kind = classify_command(command);
        if kind == CommandKind::Ignore {
            continue;
        }
        if kind == CommandKind::CreateMeshBuilder {
            parser.flush_builder();
            parser.begin_builder(line_number);
            continue;
        }
        parser.ensure_builder(line_number);
        if let Some(builder) = parser.builder.as_mut() {
            builder.last_line = line_number;
        }
        parser.execute(kind, &args, &context)?;
    }
    parser.flush_builder();
    Ok(parser.mesh)
}

/// Splits one physical line into its command and trimmed arguments.
///
/// Comments start at the first `;`. CSV separates the command from its
/// arguments with a comma; B3D separates the command from its arguments with
/// whitespace and the arguments themselves with commas. Trailing empty
/// arguments (as produced by a trailing comma) are removed. B3D also accepts
/// a CSV-style comma directly after the command name for robustness.
fn tokenize_line(line: &str, format: MeshSourceFormat) -> Option<(&str, Vec<&str>)> {
    let content = match line.find(';') {
        Some(comment) => &line[..comment],
        None => line,
    };
    let content = content.trim();
    if content.is_empty() {
        return None;
    }
    let (command, rest) = match format {
        MeshSourceFormat::B3d => {
            if let Some(space) = content.find(char::is_whitespace) {
                (content[..space].trim(), content[space..].trim())
            } else if let Some(comma) = content.find(',') {
                (content[..comma].trim(), content[comma + 1..].trim())
            } else {
                (content, "")
            }
        }
        _ => match content.find(',') {
            Some(comma) => (content[..comma].trim(), content[comma + 1..].trim()),
            None => (content, ""),
        },
    };
    if command.is_empty() {
        return None;
    }
    // Text consumes the raw value, including commas and internal spaces.
    if command.eq_ignore_ascii_case("Text") || command.eq_ignore_ascii_case("SetText") {
        return Some((command, vec![rest]));
    }
    let mut args: Vec<&str> = if rest.is_empty() {
        Vec::new()
    } else {
        rest.split(',').map(str::trim).collect()
    };
    while args.last().is_some_and(|argument| argument.is_empty()) {
        args.pop();
    }
    Some((command, args))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CommandKind {
    Ignore,
    CreateMeshBuilder,
    AddVertex,
    AddFace,
    AddFace2,
    Cube,
    Cylinder,
    Translate,
    TranslateAll,
    Scale,
    ScaleAll,
    Rotate,
    RotateAll,
    Shear,
    ShearAll,
    Mirror,
    MirrorAll,
    Color,
    ColorAll,
    EmissiveColor,
    EmissiveColorAll,
    BlendMode,
    LoadTexture,
    LightMap,
    WrapMode,
    Text,
    TextColor,
    BackgroundColor,
    TextPadding,
    DisableShadowCasting,
    CrossFading,
    Transparent,
    Coordinates,
    GenerateNormals,
}

/// Maps a command name (case-insensitive, optionally in B3D brackets) to its
/// handler. Both the CSV and B3D spellings are accepted in either format.
fn classify_command(command: &str) -> CommandKind {
    let trimmed = command.trim();
    let name = trimmed
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(trimmed);
    match name.to_ascii_lowercase().as_str() {
        "createmeshbuilder" | "meshbuilder" => CommandKind::CreateMeshBuilder,
        "addvertex" | "vertex" => CommandKind::AddVertex,
        "addface" | "face" => CommandKind::AddFace,
        "addface2" | "face2" => CommandKind::AddFace2,
        "cube" => CommandKind::Cube,
        "cylinder" => CommandKind::Cylinder,
        "translate" => CommandKind::Translate,
        "translateall" => CommandKind::TranslateAll,
        "scale" => CommandKind::Scale,
        "scaleall" => CommandKind::ScaleAll,
        "rotate" => CommandKind::Rotate,
        "rotateall" => CommandKind::RotateAll,
        "shear" => CommandKind::Shear,
        "shearall" => CommandKind::ShearAll,
        "mirror" => CommandKind::Mirror,
        "mirrorall" => CommandKind::MirrorAll,
        "setcolor" | "color" => CommandKind::Color,
        "setcolorall" | "colorall" => CommandKind::ColorAll,
        "setemissivecolor" | "emissivecolor" | "emissive" => CommandKind::EmissiveColor,
        "setemissivecolorall" | "emissivecolorall" | "emissiveall" => CommandKind::EmissiveColorAll,
        "setblendmode" | "blendmode" | "setblendingmode" | "blendingmode" => CommandKind::BlendMode,
        "loadlightmap" | "lightmap" => CommandKind::LightMap,
        "setwrapmode" | "wrapmode" => CommandKind::WrapMode,
        "settext" | "text" => CommandKind::Text,
        "settextcolor" | "textcolor" => CommandKind::TextColor,
        "setbackgroundcolor" | "backgroundcolor" => CommandKind::BackgroundColor,
        "settextpadding" | "textpadding" => CommandKind::TextPadding,
        "disableshadowcasting" => CommandKind::DisableShadowCasting,
        "enablecrossfading" | "crossfading" => CommandKind::CrossFading,
        "loadtexture" | "load" => CommandKind::LoadTexture,
        "setdecaltransparentcolor" | "transparent" => CommandKind::Transparent,
        "settexturecoordinates" | "coordinates" => CommandKind::Coordinates,
        "generatenormals" | "normals" => CommandKind::GenerateNormals,
        _ => CommandKind::Ignore,
    }
}

/// One source line, used to build consistent `path:line: command: message`
/// diagnostics.
struct LineContext<'a> {
    path: &'a Path,
    line: usize,
    command: String,
    mode: ParseMode,
}

impl LineContext<'_> {
    fn error(&self, message: impl AsRef<str>) -> FormatError {
        FormatError::parse(
            self.path,
            self.line,
            format!("{}: {}", self.command, message.as_ref()),
        )
    }

    /// Parses a numeric argument; missing or empty arguments default to zero.
    /// In compatible mode a malformed component falls back to its leading
    /// numeric prefix (VB6-compatible) and finally to zero.
    fn number(&self, args: &[&str], index: usize, name: &str) -> Result<f64> {
        let Some(raw) = args.get(index) else {
            return Ok(0.0);
        };
        let token = raw.trim();
        if token.is_empty() {
            return Ok(0.0);
        }
        if let Ok(value) = token.parse::<f64>() {
            if value.is_finite() {
                return Ok(value);
            }
            if self.mode == ParseMode::Strict {
                return Err(self.error(format!("{name} `{token}` is not a finite number")));
            }
            return Ok(0.0);
        }
        if self.mode == ParseMode::Strict {
            return Err(self.error(format!("{name} `{token}` is not a valid number")));
        }
        Ok(parse_lenient_number(token).unwrap_or(0.0))
    }

    /// Parses three consecutive numeric arguments as a vector.
    fn vector(&self, args: &[&str], start: usize, name: &str) -> Result<DVec3> {
        let x_name = format!("{name} x");
        let y_name = format!("{name} y");
        let z_name = format!("{name} z");
        Ok(DVec3::new(
            self.number(args, start, &x_name)?,
            self.number(args, start.saturating_add(1), &y_name)?,
            self.number(args, start.saturating_add(2), &z_name)?,
        ))
    }

    /// Parses a colour channel, rounding fractional values. Strict mode
    /// requires a value in `0..=255`; compatible mode accepts quoted numbers,
    /// falls back to `fallback` for unusable tokens and clamps to `0..=255`.
    fn byte_or(&self, args: &[&str], index: usize, name: &str, fallback: u8) -> Result<u8> {
        let Some(raw) = args.get(index) else {
            return if self.mode == ParseMode::Strict {
                Err(self.error(format!("missing {name}")))
            } else {
                Ok(fallback)
            };
        };
        let token = raw.trim();
        if token.is_empty() {
            return if self.mode == ParseMode::Strict {
                Err(self.error(format!("{name} is empty")))
            } else {
                Ok(fallback)
            };
        }
        let parsed = match token.parse::<f64>() {
            Ok(value) if value.is_finite() => Some(value),
            Ok(_) => None,
            Err(_) if self.mode == ParseMode::Compatible => parse_lenient_number(token),
            Err(_) => None,
        };
        let Some(value) = parsed else {
            if self.mode == ParseMode::Strict {
                return Err(self.error(format!("{name} `{token}` is not a valid number")));
            }
            return Ok(fallback);
        };
        let rounded = value.round();
        if self.mode == ParseMode::Strict {
            if !(0.0..=255.0).contains(&rounded) {
                return Err(self.error(format!("{name} `{token}` must be between 0 and 255")));
            }
            return Ok(rounded as u8);
        }
        Ok(rounded.clamp(0.0, 255.0) as u8)
    }

    /// Parses a non-negative vertex or face-count index, rounding fractional
    /// values the way openBVE's VB6-compatible integer parser does.
    fn index_at(&self, args: &[&str], index: usize, name: &str) -> Result<usize> {
        let Some(raw) = args.get(index) else {
            return Err(self.error(format!("missing {name}")));
        };
        let token = raw.trim();
        if token.is_empty() {
            return Err(self.error(format!("{name} is empty")));
        }
        let value = token
            .parse::<f64>()
            .map_err(|_| self.error(format!("{name} `{token}` is not a valid integer")))?;
        if !value.is_finite() {
            return Err(self.error(format!("{name} `{token}` is not finite")));
        }
        let rounded = value.round();
        if !(0.0..=f64::from(u32::MAX)).contains(&rounded) {
            return Err(self.error(format!("{name} `{token}` is out of range")));
        }
        Ok(rounded as usize)
    }

    /// Parses the `Mirror` argument list. When only the three vertex flags are
    /// supplied, the normal flags default to them (official behaviour).
    fn mirror_flags(&self, args: &[&str]) -> Result<MirrorFlags> {
        let vertices = [
            self.number(args, 0, "mirror vertex x")? != 0.0,
            self.number(args, 1, "mirror vertex y")? != 0.0,
            self.number(args, 2, "mirror vertex z")? != 0.0,
        ];
        let normals = if args.len() >= 4 {
            [
                self.number(args, 3, "mirror normal x")? != 0.0,
                self.number(args, 4, "mirror normal y")? != 0.0,
                self.number(args, 5, "mirror normal z")? != 0.0,
            ]
        } else {
            vertices
        };
        Ok(MirrorFlags { vertices, normals })
    }
}

/// Parses a number the way openBVE's VB6-compatible parser does: wrapping
/// quotes and dash variants are tolerated and the longest valid numeric prefix
/// wins. Returns `None` when no prefix is numeric.
fn parse_lenient_number(token: &str) -> Option<f64> {
    let trimmed = token
        .trim()
        .trim_matches(|character| character == '"' || character == '\'')
        .trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut cleaned = String::with_capacity(trimmed.len() + 1);
    let mut characters = trimmed.chars();
    if let Some(first) = characters.next() {
        if matches!(first, '—' | '–' | '−') {
            cleaned.push('-');
        } else {
            cleaned.push(first);
        }
    }
    cleaned.push_str(characters.as_str());
    let cleaned = cleaned.trim();
    let mut end = cleaned.len();
    while end > 0 {
        if let Some(candidate) = cleaned.get(..end) {
            if let Ok(value) = candidate.trim().parse::<f64>() {
                if value.is_finite() {
                    return Some(value);
                }
            }
        }
        end -= 1;
        while end > 0 && !cleaned.is_char_boundary(end) {
            end -= 1;
        }
    }
    None
}

/// Permissive non-negative index parsing for compatible mode.
fn parse_lenient_index(token: &str) -> Option<usize> {
    let value = parse_lenient_number(token)?;
    let rounded = value.round();
    if (0.0..=f64::from(u32::MAX)).contains(&rounded) {
        Some(rounded as usize)
    } else {
        None
    }
}

fn require_args(args: &[&str], minimum: usize, context: &LineContext<'_>) -> Result<()> {
    if context.mode == ParseMode::Compatible {
        return Ok(());
    }
    if args.len() < minimum {
        return Err(context.error(format!(
            "expected at least {minimum} argument(s), found {}",
            args.len()
        )));
    }
    Ok(())
}

fn parse_color_rgba(args: &[&str], context: &LineContext<'_>) -> Result<[u8; 4]> {
    require_args(args, 3, context)?;
    let red = context.byte_or(args, 0, "red", 0)?;
    let green = context.byte_or(args, 1, "green", 0)?;
    let blue = context.byte_or(args, 2, "blue", 0)?;
    let alpha = if args.len() >= 4 {
        context.byte_or(args, 3, "alpha", 255)?
    } else {
        255
    };
    Ok([red, green, blue, alpha])
}

fn parse_face_indices(
    args: &[&str],
    vertex_count: usize,
    context: &LineContext<'_>,
) -> Result<Vec<u32>> {
    let mut indices = Vec::with_capacity(args.len());
    for (position, raw) in args.iter().enumerate() {
        if raw.trim().is_empty() {
            // openBVE stops at the first unusable index and uses what came
            // before it; fewer than three indices is an error below.
            break;
        }
        let name = format!("vertex index {}", position.saturating_add(1));
        let index = context.index_at(args, position, &name)?;
        if index >= vertex_count {
            return Err(context.error(format!(
                "references vertex {index}, but the current mesh builder only has {vertex_count} vertices"
            )));
        }
        indices.push(u32::try_from(index).unwrap_or(u32::MAX));
    }
    if indices.len() < 3 {
        return Err(context.error(format!(
            "requires at least three vertex indices, found {}",
            indices.len()
        )));
    }
    Ok(indices)
}

/// Permissive face parser for compatible mode. A malformed or out-of-range
/// vertex causes the whole face to be skipped, matching openBVE's
/// warning-and-skip behaviour; fewer than three usable indices also skips.
fn parse_face_indices_compatible(args: &[&str], vertex_count: usize) -> Option<Vec<u32>> {
    let mut indices = Vec::with_capacity(args.len());
    for raw in args {
        let token = raw.trim();
        if token.is_empty() {
            break;
        }
        let index = parse_lenient_index(token)?;
        if index >= vertex_count {
            return None;
        }
        indices.push(u32::try_from(index).unwrap_or(u32::MAX));
    }
    (indices.len() >= 3).then_some(indices)
}

fn parse_blend_mode(
    args: &[&str],
    context: &LineContext<'_>,
) -> Result<Option<(BlendMode, u16, GlowAttenuationMode)>> {
    let strict = context.mode == ParseMode::Strict;
    let mode_token = args.first().map(|token| token.trim()).unwrap_or("");
    if mode_token.is_empty() {
        if strict {
            return Err(context.error("requires a blend mode (Normal or Additive)"));
        }
        return Ok(None);
    }
    let blend_mode = match mode_token.to_ascii_lowercase().as_str() {
        "normal" => BlendMode::Normal,
        "additive" => BlendMode::Additive,
        _ => {
            if strict {
                return Err(context.error(format!(
                    "unknown blend mode `{mode_token}`; expected Normal or Additive"
                )));
            }
            return Ok(None);
        }
    };
    let glow_value = context.number(args, 1, "glow half-distance")?;
    let glow_half_distance = if strict {
        if !(0.0..=4095.0).contains(&glow_value) {
            return Err(context.error(format!(
                "glow half-distance {glow_value} is outside 0..=4095"
            )));
        }
        glow_value.round() as u16
    } else {
        glow_value.round().clamp(0.0, 4095.0) as u16
    };
    let attenuation_token = args
        .get(2)
        .map(|token| token.trim())
        .filter(|token| !token.is_empty());
    let glow_attenuation = match attenuation_token {
        None => GlowAttenuationMode::DivideExponent4,
        Some(token) => match token.to_ascii_lowercase().as_str() {
            "divideexponent2" | "divisionexponent2" => GlowAttenuationMode::DivideExponent2,
            "divideexponent4" | "divisionexponent4" => GlowAttenuationMode::DivideExponent4,
            _ => {
                if strict {
                    return Err(context.error(format!(
                        "unknown glow attenuation mode `{token}`; expected DivideExponent2 or DivideExponent4"
                    )));
                }
                GlowAttenuationMode::DivideExponent4
            }
        },
    };
    Ok(Some((blend_mode, glow_half_distance, glow_attenuation)))
}

struct FaceRecord {
    indices: Vec<u32>,
    double_sided: bool,
}

struct Builder {
    index: usize,
    first_line: usize,
    last_line: usize,
    vertices: Vec<Vertex>,
    faces: Vec<FaceRecord>,
    material: Material,
}

struct Parser<'a> {
    path: &'a Path,
    format: MeshSourceFormat,
    mesh: Mesh,
    builder: Option<Builder>,
    next_builder_index: usize,
}

impl Parser<'_> {
    fn begin_builder(&mut self, line: usize) {
        self.builder = Some(Builder {
            index: self.next_builder_index,
            first_line: line,
            last_line: line,
            vertices: Vec::new(),
            faces: Vec::new(),
            material: Material::default(),
        });
        self.next_builder_index = self.next_builder_index.saturating_add(1);
    }

    fn ensure_builder(&mut self, line: usize) {
        if self.builder.is_none() {
            self.begin_builder(line);
        }
    }

    fn builder_mut(&mut self, context: &LineContext<'_>) -> Result<&mut Builder> {
        match self.builder.as_mut() {
            Some(builder) => Ok(builder),
            None => Err(context.error("no active mesh builder")),
        }
    }

    /// Compacts referenced vertices while preserving the source builder.
    fn flush_builder(&mut self) {
        let Some(builder) = self.builder.take() else {
            return;
        };
        if builder.faces.is_empty() {
            return;
        }
        let batch_faces = &builder.faces;
        let mut referenced = vec![false; builder.vertices.len()];
        for face in batch_faces {
            for index in &face.indices {
                if let Some(slot) = referenced.get_mut(*index as usize) {
                    *slot = true;
                }
            }
        }
        let mut remap: Vec<Option<u32>> = vec![None; builder.vertices.len()];
        let mut vertices = Vec::new();
        for (old_index, is_referenced) in referenced.iter().copied().enumerate() {
            if !is_referenced {
                continue;
            }
            let Some(vertex) = builder.vertices.get(old_index) else {
                continue;
            };
            if let Some(slot) = remap.get_mut(old_index) {
                *slot = Some(u32::try_from(vertices.len()).unwrap_or(u32::MAX));
            }
            vertices.push(*vertex);
        }
        let faces: Vec<Face> = batch_faces
            .iter()
            .map(|face| Face {
                indices: face
                    .indices
                    .iter()
                    .map(|index| {
                        remap
                            .get(*index as usize)
                            .copied()
                            .flatten()
                            .unwrap_or_default()
                    })
                    .collect(),
                double_sided: face.double_sided,
            })
            .collect();
        self.mesh.submeshes.push(SubMesh {
            name: None,
            vertices,
            faces,
            material: builder.material,
            provenance: BuilderProvenance {
                builder_index: builder.index,
                material_index: 0,
                source_format: self.format,
                source_path: Some(self.path.to_path_buf()),
                first_line: builder.first_line,
                last_line: builder.last_line,
            },
        });
    }

    fn execute(
        &mut self,
        kind: CommandKind,
        args: &[&str],
        context: &LineContext<'_>,
    ) -> Result<()> {
        match kind {
            CommandKind::Ignore | CommandKind::CreateMeshBuilder => {}
            CommandKind::AddVertex => {
                require_args(args, 3, context)?;
                let position = context.vector(args, 0, "vertex position")?;
                let normal = DVec3::new(
                    context.number(args, 3, "normal x")?,
                    context.number(args, 4, "normal y")?,
                    context.number(args, 5, "normal z")?,
                );
                let normal = normalized_or_zero(normal);
                self.builder_mut(context)?.vertices.push(Vertex {
                    position,
                    normal,
                    light_uv: None,
                    uv: DVec2::ZERO,
                });
            }
            CommandKind::AddFace | CommandKind::AddFace2 => {
                let double_sided = kind == CommandKind::AddFace2;
                let builder = self.builder_mut(context)?;
                let indices = if context.mode == ParseMode::Compatible {
                    match parse_face_indices_compatible(args, builder.vertices.len()) {
                        Some(indices) => indices,
                        None => return Ok(()),
                    }
                } else {
                    parse_face_indices(args, builder.vertices.len(), context)?
                };
                builder.faces.push(FaceRecord {
                    indices,
                    double_sided,
                });
            }
            CommandKind::Cube => {
                require_args(args, 3, context)?;
                if context.mode == ParseMode::Compatible && args.is_empty() {
                    return Ok(());
                }
                let size = context.vector(args, 0, "cube size")?;
                let builder = self.builder_mut(context)?;
                append_cube(builder, size);
            }
            CommandKind::Cylinder => {
                if context.mode == ParseMode::Compatible {
                    if args.is_empty() {
                        return Ok(());
                    }
                    // openBVE replaces an unusable face count with 8 and
                    // defaults missing radii/height to 1.
                    let faces_value = context.number(args, 0, "number of faces")?;
                    let truncated = faces_value.trunc();
                    let num_faces = if (2.0..=1_000_000.0).contains(&truncated) {
                        truncated as usize
                    } else {
                        8
                    };
                    let upper_radius = if args.len() >= 2 {
                        context.number(args, 1, "upper radius")?
                    } else {
                        1.0
                    };
                    let lower_radius = if args.len() >= 3 {
                        context.number(args, 2, "lower radius")?
                    } else {
                        1.0
                    };
                    let height = if args.len() >= 4 {
                        context.number(args, 3, "height")?
                    } else {
                        1.0
                    };
                    let builder = self.builder_mut(context)?;
                    append_cylinder(builder, num_faces, upper_radius, lower_radius, height);
                } else {
                    require_args(args, 4, context)?;
                    let faces_value = context.number(args, 0, "number of faces")?;
                    let num_faces = faces_value.trunc();
                    if num_faces < 2.0 {
                        return Err(context.error(format!(
                            "number of faces must be at least 2, found {faces_value}"
                        )));
                    }
                    if num_faces > 1_000_000.0 {
                        return Err(context.error(format!(
                            "number of faces {faces_value} is unreasonably large"
                        )));
                    }
                    let upper_radius = context.number(args, 1, "upper radius")?;
                    let lower_radius = context.number(args, 2, "lower radius")?;
                    let height = context.number(args, 3, "height")?;
                    let builder = self.builder_mut(context)?;
                    append_cylinder(
                        builder,
                        num_faces as usize,
                        upper_radius,
                        lower_radius,
                        height,
                    );
                }
            }
            CommandKind::Translate | CommandKind::TranslateAll => {
                require_args(args, 3, context)?;
                if context.mode == ParseMode::Compatible && args.is_empty() {
                    return Ok(());
                }
                let delta = context.vector(args, 0, "translation")?;
                if kind == CommandKind::TranslateAll {
                    for submesh in &mut self.mesh.submeshes {
                        translate_vertices(&mut submesh.vertices, delta);
                    }
                }
                translate_vertices(&mut self.builder_mut(context)?.vertices, delta);
            }
            CommandKind::Scale | CommandKind::ScaleAll => {
                require_args(args, 3, context)?;
                if context.mode == ParseMode::Compatible && args.is_empty() {
                    return Ok(());
                }
                let mut scale = context.vector(args, 0, "scale")?;
                if context.mode == ParseMode::Compatible {
                    // openBVE substitutes 1 for zero scale factors.
                    if scale.x == 0.0 {
                        scale.x = 1.0;
                    }
                    if scale.y == 0.0 {
                        scale.y = 1.0;
                    }
                    if scale.z == 0.0 {
                        scale.z = 1.0;
                    }
                } else if scale.x == 0.0 || scale.y == 0.0 || scale.z == 0.0 {
                    return Err(context.error("scale factors must be non-zero on every axis"));
                }
                if kind == CommandKind::ScaleAll {
                    for submesh in &mut self.mesh.submeshes {
                        if scale_vertices(&mut submesh.vertices, scale) {
                            for face in &mut submesh.faces {
                                face.indices.reverse();
                            }
                        }
                    }
                }
                let builder = self.builder_mut(context)?;
                if scale_vertices(&mut builder.vertices, scale) {
                    for face in &mut builder.faces {
                        face.indices.reverse();
                    }
                }
            }
            CommandKind::Rotate | CommandKind::RotateAll => {
                require_args(args, 4, context)?;
                if context.mode == ParseMode::Compatible && args.is_empty() {
                    return Ok(());
                }
                let raw_axis = context.vector(args, 0, "rotation axis")?;
                let angle_degrees = context.number(args, 3, "rotation angle")?;
                let angle = angle_degrees.to_radians();
                if angle == 0.0 {
                    return Ok(());
                }
                let axis = normalized_or_zero(raw_axis);
                let axis = if axis == DVec3::ZERO { DVec3::X } else { axis };
                if kind == CommandKind::RotateAll {
                    for submesh in &mut self.mesh.submeshes {
                        rotate_vertices(&mut submesh.vertices, axis, angle);
                    }
                }
                rotate_vertices(&mut self.builder_mut(context)?.vertices, axis, angle);
            }
            CommandKind::Shear | CommandKind::ShearAll => {
                require_args(args, 7, context)?;
                let direction = context.vector(args, 0, "shear direction")?;
                let stress = context.vector(args, 3, "shear stress")?;
                let ratio = context.number(args, 6, "shear ratio")?;
                if ratio == 0.0 {
                    return Ok(());
                }
                if kind == CommandKind::ShearAll {
                    for submesh in &mut self.mesh.submeshes {
                        shear_vertices(&mut submesh.vertices, direction, stress, ratio);
                    }
                }
                shear_vertices(
                    &mut self.builder_mut(context)?.vertices,
                    direction,
                    stress,
                    ratio,
                );
            }
            CommandKind::Mirror | CommandKind::MirrorAll => {
                require_args(args, 3, context)?;
                let flags = context.mirror_flags(args)?;
                if !flags.is_active() {
                    return Ok(());
                }
                if kind == CommandKind::MirrorAll {
                    for submesh in &mut self.mesh.submeshes {
                        if mirror_vertices(&mut submesh.vertices, flags) {
                            for face in &mut submesh.faces {
                                face.indices.reverse();
                            }
                        }
                    }
                }
                let builder = self.builder_mut(context)?;
                if mirror_vertices(&mut builder.vertices, flags) {
                    for face in &mut builder.faces {
                        face.indices.reverse();
                    }
                }
            }
            CommandKind::Color | CommandKind::ColorAll => {
                self.apply_color_command(args, context, false, kind == CommandKind::ColorAll)?;
            }
            CommandKind::EmissiveColor | CommandKind::EmissiveColorAll => {
                self.apply_color_command(
                    args,
                    context,
                    true,
                    kind == CommandKind::EmissiveColorAll,
                )?;
            }
            CommandKind::BlendMode => {
                if let Some((blend_mode, glow_half_distance, glow_attenuation)) =
                    parse_blend_mode(args, context)?
                {
                    let builder = self.builder_mut(context)?;
                    {
                        let material = &mut builder.material;
                        material.blend_mode = blend_mode;
                        material.glow_half_distance = glow_half_distance;
                        material.glow_attenuation = glow_attenuation;
                    }
                }
            }
            CommandKind::LightMap => {
                self.builder_mut(context)?.material.csv.light_map = args
                    .first()
                    .map(|s| crate::text::trim_reference(s))
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            CommandKind::WrapMode => {
                use crate::mesh::WrapMode;
                let mode = match args.first().unwrap_or(&"").to_ascii_lowercase().as_str() {
                    "0" | "clampclamp" => WrapMode::ClampClamp,
                    "1" | "clamprepeat" => WrapMode::ClampRepeat,
                    "2" | "repeatclamp" => WrapMode::RepeatClamp,
                    "3" | "repeatrepeat" => WrapMode::RepeatRepeat,
                    _ if context.mode == ParseMode::Compatible => return Ok(()),
                    _ => return Err(context.error("invalid U/V texture wrap mode")),
                };
                self.builder_mut(context)?.material.csv.wrap_mode = Some(mode);
            }
            CommandKind::Text => {
                self.builder_mut(context)?.material.csv.text =
                    args.first().map(|s| (*s).to_owned());
            }
            CommandKind::TextColor | CommandKind::BackgroundColor => {
                let color = [
                    context.byte_or(args, 0, "red", 0)?,
                    context.byte_or(args, 1, "green", 0)?,
                    context.byte_or(args, 2, "blue", 0)?,
                    if args.len() > 3 {
                        context.byte_or(args, 3, "alpha", 255)?
                    } else {
                        255
                    },
                ];
                let ext = &mut self.builder_mut(context)?.material.csv;
                if kind == CommandKind::TextColor {
                    ext.text_color = Some(color);
                } else {
                    ext.background_color = Some(color);
                }
            }
            CommandKind::TextPadding => {
                self.builder_mut(context)?.material.csv.text_padding = Some(DVec2::new(
                    context.number(args, 0, "padding X")?,
                    context.number(args, 1, "padding Y")?,
                ));
            }
            CommandKind::DisableShadowCasting | CommandKind::CrossFading => {
                let value = match args.first().unwrap_or(&"").to_ascii_lowercase().as_str() {
                    "true" => true,
                    "false" => false,
                    s => match s.parse::<i32>() {
                        Ok(n) => n != 0,
                        Err(_) if context.mode == ParseMode::Compatible => return Ok(()),
                        Err(_) => return Err(context.error("expected 0 or 1")),
                    },
                };
                let ext = &mut self.builder_mut(context)?.material.csv;
                if kind == CommandKind::DisableShadowCasting {
                    ext.disable_shadow_casting = Some(value);
                } else {
                    ext.cross_fading = Some(value);
                }
            }
            CommandKind::LoadTexture => {
                let daytime = args
                    .first()
                    .map(|token| crate::text::trim_reference(token))
                    .filter(|token| !token.is_empty())
                    .map(str::to_owned);
                let nighttime = args
                    .get(1)
                    .map(|token| crate::text::trim_reference(token))
                    .filter(|token| !token.is_empty())
                    .map(str::to_owned);
                if daytime.is_none() && nighttime.is_none() {
                    return Ok(());
                }
                let builder = self.builder_mut(context)?;
                {
                    let material = &mut builder.material;
                    material.daytime_texture = daytime;
                    material.nighttime_texture = nighttime;
                }
            }
            CommandKind::Transparent => {
                if context.mode == ParseMode::Compatible && args.len() < 3 {
                    return Ok(());
                }
                require_args(args, 3, context)?;
                let red = context.byte_or(args, 0, "red", 0)?;
                let green = context.byte_or(args, 1, "green", 0)?;
                let blue = context.byte_or(args, 2, "blue", 0)?;
                let builder = self.builder_mut(context)?;
                {
                    let material = &mut builder.material;
                    material.transparent_color = Some([red, green, blue]);
                }
            }
            CommandKind::Coordinates => {
                require_args(args, 3, context)?;
                let index = if context.mode == ParseMode::Compatible {
                    let Some(index) = args
                        .first()
                        .and_then(|token| parse_lenient_index(token.trim()))
                    else {
                        return Ok(());
                    };
                    index
                } else {
                    context.index_at(args, 0, "vertex index")?
                };
                let uv = DVec2::new(
                    context.number(args, 1, "u coordinate")?,
                    context.number(args, 2, "v coordinate")?,
                );
                let light_uv = if args.len() >= 4 {
                    Some(DVec2::new(
                        context.number(args, 3, "light map u")?,
                        context.number(args, 4, "light map v")?,
                    ))
                } else {
                    None
                };
                let builder = self.builder_mut(context)?;
                let vertex_count = builder.vertices.len();
                if let Some(vertex) = builder.vertices.get_mut(index) {
                    vertex.uv = uv;
                    if light_uv.is_some() {
                        vertex.light_uv = light_uv;
                    }
                } else if context.mode == ParseMode::Strict {
                    return Err(context.error(format!("references vertex {index}, but the current mesh builder only has {vertex_count} vertices")));
                }
            }
            CommandKind::GenerateNormals => {
                let builder = self.builder_mut(context)?;
                generate_normals(builder);
            }
        }
        Ok(())
    }

    fn apply_color_command(
        &mut self,
        args: &[&str],
        context: &LineContext<'_>,
        emissive: bool,
        all_builders: bool,
    ) -> Result<()> {
        if context.mode == ParseMode::Compatible && args.len() < 3 {
            return Ok(());
        }
        let color = parse_color_rgba(args, context)?;
        {
            let builder = self.builder_mut(context)?;
            {
                let material = &mut builder.material;
                if emissive {
                    material.emissive_color = [color[0], color[1], color[2]];
                } else {
                    material.color = color;
                }
            }
        }
        if all_builders {
            for submesh in &mut self.mesh.submeshes {
                if emissive {
                    submesh.material.emissive_color = [color[0], color[1], color[2]];
                } else {
                    submesh.material.color = color;
                }
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Geometry helpers
// ---------------------------------------------------------------------------

fn normalized_or_zero(vector: DVec3) -> DVec3 {
    let length_squared = vector.length_squared();
    if length_squared > 0.0 && length_squared.is_finite() {
        let length = length_squared.sqrt();
        let normalized = vector / length;
        if normalized.is_finite() {
            return normalized;
        }
    }
    DVec3::ZERO
}

/// The official `Vector3.Rotate` Rodrigues formula (angles in radians).
fn rotate_vector(vector: DVec3, direction: DVec3, cosine: f64, sine: f64) -> DVec3 {
    let complement = 1.0 - cosine;
    DVec3::new(
        (cosine + complement * direction.x * direction.x) * vector.x
            + (complement * direction.x * direction.y - sine * direction.z) * vector.y
            + (complement * direction.x * direction.z + sine * direction.y) * vector.z,
        (cosine + complement * direction.y * direction.y) * vector.y
            + (complement * direction.x * direction.y + sine * direction.z) * vector.x
            + (complement * direction.y * direction.z - sine * direction.x) * vector.z,
        (cosine + complement * direction.z * direction.z) * vector.z
            + (complement * direction.x * direction.z - sine * direction.y) * vector.x
            + (complement * direction.y * direction.z + sine * direction.x) * vector.y,
    )
}

fn translate_vertices(vertices: &mut [Vertex], delta: DVec3) {
    for vertex in vertices {
        vertex.position += delta;
    }
}

/// Applies the official `MeshBuilder.ApplyScale` normal transform. Returns
/// `true` when winding must be reversed because the determinant is negative.
fn scale_vertices(vertices: &mut [Vertex], scale: DVec3) -> bool {
    let inverse = DVec3::new(1.0 / scale.x, 1.0 / scale.y, 1.0 / scale.z);
    for vertex in vertices {
        vertex.position *= scale;
        let normal = vertex.normal;
        let nx2 = normal.x * normal.x;
        let ny2 = normal.y * normal.y;
        let nz2 = normal.z * normal.z;
        let u =
            nx2 * inverse.x * inverse.x + ny2 * inverse.y * inverse.y + nz2 * inverse.z * inverse.z;
        if u != 0.0 {
            let factor = ((nx2 + ny2 + nz2) / u).sqrt();
            vertex.normal = DVec3::new(
                normal.x * inverse.x * factor,
                normal.y * inverse.y * factor,
                normal.z * inverse.z * factor,
            );
        }
    }
    scale.x * scale.y * scale.z < 0.0
}

fn rotate_vertices(vertices: &mut [Vertex], axis: DVec3, angle: f64) {
    let cosine = angle.cos();
    let sine = angle.sin();
    for vertex in vertices {
        vertex.position = rotate_vector(vertex.position, axis, cosine, sine);
        vertex.normal = rotate_vector(vertex.normal, axis, cosine, sine);
    }
}

fn shear_vertices(vertices: &mut [Vertex], direction: DVec3, stress: DVec3, ratio: f64) {
    for vertex in vertices.iter_mut() {
        let amount = ratio * direction.dot(vertex.position);
        vertex.position += stress * amount;
    }
    for vertex in vertices.iter_mut() {
        if vertex.normal.length_squared() != 0.0 {
            let amount = ratio * stress.dot(vertex.normal);
            vertex.normal = normalized_or_zero(vertex.normal - direction * amount);
        }
    }
}

#[derive(Clone, Copy)]
struct MirrorFlags {
    vertices: [bool; 3],
    normals: [bool; 3],
}

impl MirrorFlags {
    fn is_active(self) -> bool {
        self.vertices.iter().any(|flag| *flag) || self.normals.iter().any(|flag| *flag)
    }
}

/// Mirrors the selected position and normal axes. Returns `true` when face
/// winding must be reversed (odd number of flipped position axes).
fn mirror_vertices(vertices: &mut [Vertex], flags: MirrorFlags) -> bool {
    for vertex in vertices {
        let position = &mut vertex.position;
        if flags.vertices[0] {
            position.x = -position.x;
        }
        if flags.vertices[1] {
            position.y = -position.y;
        }
        if flags.vertices[2] {
            position.z = -position.z;
        }
        let normal = &mut vertex.normal;
        if flags.normals[0] {
            normal.x = -normal.x;
        }
        if flags.normals[1] {
            normal.y = -normal.y;
        }
        if flags.normals[2] {
            normal.z = -normal.z;
        }
    }
    flags.vertices.iter().filter(|flag| **flag).count() % 2 == 1
}

fn vertex_index(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

/// Appends the official `Primitives/Cube.cs` geometry to a builder.
fn append_cube(builder: &mut Builder, size: DVec3) {
    let base = builder.vertices.len();
    let x = size.x;
    let y = size.y;
    let z = size.z;
    let positions = [
        DVec3::new(x, y, -z),
        DVec3::new(x, -y, -z),
        DVec3::new(-x, -y, -z),
        DVec3::new(-x, y, -z),
        DVec3::new(x, y, z),
        DVec3::new(x, -y, z),
        DVec3::new(-x, -y, z),
        DVec3::new(-x, y, z),
    ];
    for position in positions {
        builder.vertices.push(Vertex::new(position));
    }
    let quads: [[usize; 4]; 6] = [
        [0, 1, 2, 3],
        [0, 4, 5, 1],
        [0, 3, 7, 4],
        [6, 5, 4, 7],
        [6, 7, 3, 2],
        [6, 2, 1, 5],
    ];
    for quad in quads {
        builder.faces.push(FaceRecord {
            indices: quad
                .map(|offset| vertex_index(base.saturating_add(offset)))
                .to_vec(),
            double_sided: false,
        });
    }
}

/// Appends the official `Primitives/Cylinder.cs` geometry to a builder.
fn append_cylinder(
    builder: &mut Builder,
    num_faces: usize,
    upper_radius: f64,
    lower_radius: f64,
    height: f64,
) {
    let upper_cap = upper_radius > 0.0;
    let lower_cap = lower_radius > 0.0;
    let upper_radius = upper_radius.abs();
    let lower_radius = lower_radius.abs();
    let ns = if height >= 0.0 { 1.0 } else { -1.0 };
    let step = std::f64::consts::TAU / num_faces as f64;
    let half_height = 0.5 * height;
    let slope = if height != 0.0 {
        ((lower_radius - upper_radius) / height).atan()
    } else {
        0.0
    };
    let slope_cosine = slope.cos();
    let slope_sine = slope.sin();
    let base = builder.vertices.len();
    let mut angle: f64 = 0.0;
    for _ in 0..num_faces {
        let dx = angle.cos();
        let dz = angle.sin();
        let upper = DVec3::new(dx * upper_radius, half_height, dz * upper_radius);
        let lower = DVec3::new(dx * lower_radius, -half_height, dz * lower_radius);
        let radial = DVec3::new(dx * ns, 0.0, dz * ns);
        // openBVE's `Vector3.Down` is (0, 1, 0); this is the cross product the
        // official Cylinder code rotates the radial normal around.
        let stress = radial.cross(DVec3::new(0.0, 1.0, 0.0));
        let normal = normalized_or_zero(rotate_vector(radial, stress, slope_cosine, slope_sine));
        builder.vertices.push(Vertex {
            position: upper,
            normal,
            light_uv: None,
            uv: DVec2::ZERO,
        });
        builder.vertices.push(Vertex {
            position: lower,
            normal,
            light_uv: None,
            uv: DVec2::ZERO,
        });
        angle += step;
    }
    for i in 0..num_faces {
        let i0 = (2 * i + 2) % (2 * num_faces);
        let i1 = (2 * i + 3) % (2 * num_faces);
        let indices = [i0, i1, 2 * i + 1, 2 * i]
            .map(|offset| vertex_index(base.saturating_add(offset)))
            .to_vec();
        builder.faces.push(FaceRecord {
            indices,
            double_sided: false,
        });
    }
    // A two-sided "cylinder" (n=2) has only two vertices per cap, which cannot
    // form a valid openBVE face. openBVE's constructor produces a degenerate
    // cap for this legacy case; emit the side quads only.
    if lower_cap && num_faces >= 3 {
        let indices = (0..num_faces)
            .map(|j| vertex_index(base.saturating_add(2 * j + 1)))
            .collect();
        builder.faces.push(FaceRecord {
            indices,
            double_sided: false,
        });
    }
    if upper_cap && num_faces >= 3 {
        let indices = (0..num_faces)
            .map(|j| vertex_index(base.saturating_add(2 * (num_faces - j - 1))))
            .collect();
        builder.faces.push(FaceRecord {
            indices,
            double_sided: false,
        });
    }
}

fn generate_normals(builder: &mut Builder) {
    let mut accumulated = vec![DVec3::ZERO; builder.vertices.len()];
    for face in &builder.faces {
        let count = face.indices.len();
        if count == 0 {
            continue;
        }
        let mut polygon = DVec3::ZERO;
        for position in 0..count {
            let current = face.indices.get(position).copied().unwrap_or_default() as usize;
            let next = face
                .indices
                .get((position + 1) % count)
                .copied()
                .unwrap_or_default() as usize;
            let a = builder
                .vertices
                .get(current)
                .map_or(DVec3::ZERO, |vertex| vertex.position);
            let b = builder
                .vertices
                .get(next)
                .map_or(DVec3::ZERO, |vertex| vertex.position);
            polygon += a.cross(b);
        }
        for index in &face.indices {
            if let Some(slot) = accumulated.get_mut(*index as usize) {
                *slot += polygon;
            }
        }
    }
    for (vertex, sum) in builder.vertices.iter_mut().zip(accumulated) {
        vertex.normal = normalized_or_zero(sum);
    }
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

fn format_f64(value: f64) -> String {
    if value == 0.0 {
        "0".to_owned()
    } else {
        value.to_string()
    }
}

struct MeshWriter {
    output: String,
    csv: bool,
}

impl MeshWriter {
    fn new(format: MeshSourceFormat) -> Self {
        Self {
            output: String::new(),
            csv: format == MeshSourceFormat::Csv,
        }
    }

    fn push(&mut self, line: &str) {
        self.output.push_str(line);
        self.output.push('\n');
    }

    fn push_header(&mut self) {
        self.push(if self.csv {
            "CreateMeshBuilder"
        } else {
            "[MeshBuilder]"
        });
    }

    fn push_command(&mut self, csv_name: &str, b3d_name: &str, arguments: &[String]) {
        let name = if self.csv { csv_name } else { b3d_name };
        if arguments.is_empty() {
            self.push(name);
            return;
        }
        let line = if self.csv {
            format!("{name},{}", arguments.join(","))
        } else {
            format!("{name} {}", arguments.join(", "))
        };
        self.push(&line);
    }
}

fn serialize_mesh(mesh: &Mesh, format: MeshSourceFormat) -> String {
    let mut writer = MeshWriter::new(format);
    for submesh in &mesh.submeshes {
        write_submesh(&mut writer, submesh);
    }
    writer.output
}

fn write_submesh(writer: &mut MeshWriter, submesh: &SubMesh) {
    writer.push_header();
    let material = &submesh.material;

    if material.daytime_texture.is_some() || material.nighttime_texture.is_some() {
        let mut arguments = vec![material.daytime_texture.clone().unwrap_or_default()];
        if let Some(nighttime) = &material.nighttime_texture {
            arguments.push(nighttime.clone());
        }
        writer.push_command("LoadTexture", "Load", &arguments);
    }

    let ext = &material.csv;
    if let Some(path) = &ext.light_map {
        writer.push_command("LoadLightMap", "LightMap", std::slice::from_ref(path));
    }
    if let Some(wrap) = ext.wrap_mode {
        writer.push_command("SetWrapMode", "WrapMode", &[format!("{wrap:?}")]);
    }
    if let Some(text) = &ext.text {
        writer.push_command("SetText", "Text", std::slice::from_ref(text));
    }
    for (csv, b3d, color) in [
        ("SetTextColor", "TextColor", ext.text_color),
        (
            "SetBackgroundColor",
            "BackgroundColor",
            ext.background_color,
        ),
    ] {
        if let Some(c) = color {
            writer.push_command(csv, b3d, &c.map(|v| v.to_string()));
        }
    }
    if let Some(pad) = ext.text_padding {
        writer.push_command(
            "SetTextPadding",
            "TextPadding",
            &[format_f64(pad.x), format_f64(pad.y)],
        );
    }
    for (csv, b3d, flag) in [
        ("EnableCrossFading", "CrossFading", ext.cross_fading),
        (
            "DisableShadowCasting",
            "DisableShadowCasting",
            ext.disable_shadow_casting,
        ),
    ] {
        if let Some(value) = flag {
            writer.push_command(csv, b3d, &[u8::from(value).to_string()]);
        }
    }
    let default_blend = material.blend_mode == BlendMode::Normal
        && material.glow_half_distance == 0
        && material.glow_attenuation == GlowAttenuationMode::DivideExponent4;
    if !default_blend {
        writer.push_command(
            "SetBlendMode",
            "BlendMode",
            &[
                material.blend_mode.command_name().to_owned(),
                material.glow_half_distance.to_string(),
                material.glow_attenuation.command_name().to_owned(),
            ],
        );
    }

    if let Some(rgb) = material.transparent_color {
        let arguments = rgb.map(|channel| channel.to_string()).to_vec();
        writer.push_command("SetDecalTransparentColor", "Transparent", &arguments);
    }

    for vertex in &submesh.vertices {
        let arguments = [
            vertex.position.x,
            vertex.position.y,
            vertex.position.z,
            vertex.normal.x,
            vertex.normal.y,
            vertex.normal.z,
        ]
        .map(format_f64)
        .to_vec();
        writer.push_command("AddVertex", "Vertex", &arguments);
    }

    for face in &submesh.faces {
        let arguments: Vec<String> = face.indices.iter().map(|index| index.to_string()).collect();
        if face.double_sided {
            writer.push_command("AddFace2", "Face2", &arguments);
        } else {
            writer.push_command("AddFace", "Face", &arguments);
        }
    }

    for (index, vertex) in submesh.vertices.iter().enumerate() {
        if vertex.uv != DVec2::ZERO || vertex.light_uv.is_some() {
            let mut arguments = vec![
                index.to_string(),
                format_f64(vertex.uv.x),
                format_f64(vertex.uv.y),
            ];
            if let Some(light) = vertex.light_uv {
                arguments.extend([format_f64(light.x), format_f64(light.y)]);
            }
            writer.push_command("SetTextureCoordinates", "Coordinates", &arguments);
        }
    }

    let default = Material::default();
    if material.color != default.color {
        let arguments = material.color.map(|channel| channel.to_string()).to_vec();
        writer.push_command("SetColor", "Color", &arguments);
    }
    if material.emissive_color != default.emissive_color {
        let arguments = material
            .emissive_color
            .map(|channel| channel.to_string())
            .to_vec();
        writer.push_command("SetEmissiveColor", "EmissiveColor", &arguments);
    }
}
