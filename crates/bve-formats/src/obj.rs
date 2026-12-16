//! Wavefront `.obj` and `.mtl` reader/writer for openBVE assets.
//!
//! # Coordinate convention
//!
//! Geometry is read and written in openBVE's native **left-handed**
//! coordinates (`+X` right, `+Y` up, `+Z` forward). Nothing in this module
//! negates an axis, mirrors a UV coordinate, or reverses triangle winding:
//! `v`, `vt`, and `vn` values are emitted and consumed as authored, and the
//! order of face corners is preserved. Some third-party exporters add comment
//! markers that make openBVE flip X and winding for right-handed files; this
//! writer deliberately never emits such markers because the data is already
//! native.
//!
//! # Reading
//!
//! Supported OBJ statements are `v`, `vt`, `vn`, `f`, `o`, `g`, `usemtl`,
//! `mtllib`, and `s` (ignored). Faces accept `v`, `v/vt`, `v//vn`, and
//! `v/vt/vn` corners with 1-based absolute indices or negative relative
//! indices, and every polygon is triangulated as a fan. Other statements are
//! ignored. One [`SubMesh`] is produced per object/group "builder" and
//! `usemtl` batch; batches without faces are dropped.
//!
//! * Faces emitted before any `usemtl` use [`Material::default`].
//! * A face corner without `vt` gets UV `(0, 0)`.
//! * A face corner without `vn` gets the normalized geometric normal of the
//!   triangle it belongs to, so meshes without authored normals are faceted
//!   (flat) rather than smooth.
//! * Vertices are deduplicated per submesh by (position, UV, effective
//!   normal); corners whose normals differ never share a vertex.
//! * `mtllib` names are resolved relative to the OBJ directory, trying each
//!   name literally first (so unquoted file names with spaces work) and then
//!   case-insensitively. Material libraries are decoded with the explicit
//!   encoding supplied to [`read_obj_with_encoding`], or auto-detected when
//!   none is supplied.
//!
//! [`MeshSourceFormat::Obj`] provenance records the OBJ path and the source
//! line range. `builder_index` increments whenever the `o`/`g` identity
//! differs from the previously emitted batch; `material_index` counts
//! material batches within one builder. A submesh's name is the most recently
//! authored of `o` and `g` (falling back to the other when one is blank).
//! `first_line` is the first `o`/`g`/`usemtl` line that opened the batch (or
//! the first face line when none did), and `last_line` is the last face line
//! in the batch.
//!
//! # Writing
//!
//! [`serialize_obj`] and [`write_obj`] emit one `o`/`g` pair and one
//! `usemtl material_N` per submesh, with globally indexed `v`, `vt`, and `vn`
//! statements and triangulated `f` statements. `material_N` and the fallback
//! name `object_N` use the zero-based submesh index. Object names are trimmed
//! and line breaks or tabs become spaces; a missing, blank, or all-whitespace
//! name falls back to `object_N`. Each submesh gets its own
//! `newmtl material_N` entry (identical materials are not merged), and
//! `mtllib` names the sibling `.mtl` file after the OBJ file stem, or
//! `material.mtl` for [`serialize_obj`].
//!
//! Zero vertex normals are replaced *in the output only* by the geometric
//! normal of each triangle corner, so exported files always carry valid
//! normals without mutating the source mesh. [`Mesh::validate`] rejects
//! non-finite attributes, polygons with fewer than three corners, and
//! out-of-range face indices before any file is written.
//!
//! # MTL mapping and limitations
//!
//! `Kd` maps to [`Material::color`] RGB, `Ke` to
//! [`Material::emissive_color`], `d`/`Tr` to the alpha channel, `map_Kd` to
//! [`Material::daytime_texture`], `map_Ke` to
//! [`Material::emissive_texture`], and `map_d`/`map_D` to
//! [`Material::opacity_texture`]. Channels are clamped to `0..=1`; `d` uses
//! the absolute value of negative input. `Tr` is interpreted as
//! *transparency*, i.e. `alpha = 1 - Tr`. Map option tokens (for example
//! `-s`, `-o`, `-clamp`, `-mm`) and surrounding quotes are stripped; the
//! retained texture path has backslashes normalized to `/`. Unknown MTL
//! statements are ignored and undefined material fields keep
//! [`Material::default`] values. A later `newmtl` with the same name replaces
//! the earlier definition.
//!
//! Wavefront MTL has no representation for openBVE's blend mode, glow
//! parameters, exact RGB colour key, or nighttime texture; those fields are
//! written as their defaults and are not round-tripped. Conversely,
//! `emissive_texture` and `opacity_texture` exist only in OBJ/MTL and not in
//! CSV/B3D. Submeshes with no faces are not represented by Wavefront files
//! and are dropped when read back, and unreferenced vertices do not survive
//! a read because reader vertices are created from face corners.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use bve_core::encoding::TextEncoding;
use glam::{DVec2, DVec3};

use crate::error::{FormatError, Result};
use crate::mesh::{BuilderProvenance, Face, Material, Mesh, MeshSourceFormat, SubMesh, Vertex};
use crate::text::{read_text_file, split_lines, strip_bom, write_text_file};

/// Material library name used by [`serialize_obj`], which has no output path
/// from which to derive a stem.
const DEFAULT_MTL_FILE_NAME: &str = "material.mtl";

/// Unit normal used for degenerate triangles that have no authored normal
/// (a zero cross product has no direction to normalize).
const DEGENERATE_NORMAL: DVec3 = DVec3::new(0.0, 1.0, 0.0);

/// Result of serializing a [`Mesh`] to Wavefront OBJ and MTL text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjOutput {
    /// Complete `.obj` text, including its `mtllib` reference.
    pub obj: String,
    /// Complete `.mtl` text with one `newmtl material_N` entry per submesh.
    pub mtl: String,
    /// File name referenced by `mtllib`. It is relative to the `.obj` file;
    /// [`write_obj`] writes the MTL text to this sibling file name.
    pub mtl_file_name: String,
}

/// A named material parsed from a Wavefront MTL library.
#[derive(Clone, Debug, PartialEq)]
pub struct MtlMaterial {
    /// Material name as authored after `newmtl`.
    pub name: String,
    /// Parsed material; fields the library did not set keep
    /// [`Material::default`] values.
    pub material: Material,
}

/// Serializes a mesh to Wavefront OBJ and MTL text using the default material
/// library name `material.mtl`.
///
/// The output uses native openBVE left-handed coordinates without any axis,
/// UV, or winding conversion. One MTL material is emitted per submesh, and
/// faces reference only triangles. Invalid geometry is not rejected here
/// because the signature is infallible: invalid face corners are skipped.
/// Use [`write_obj`] or [`write_obj_with_encoding`] to validate the mesh and
/// fail instead.
#[must_use]
pub fn serialize_obj(mesh: &Mesh) -> ObjOutput {
    serialize_obj_named(mesh, DEFAULT_MTL_FILE_NAME)
}

/// Validate and serialize an OBJ and its sibling MTL without touching disk.
/// The library reference uses the destination's stem, including any spaces.
pub fn serialize_obj_for(path: &Path, mesh: &Mesh) -> Result<ObjOutput> {
    mesh.validate().map_err(FormatError::invalid_data)?;
    let name = mtl_file_name_for(path)?;
    if name.contains(['"', '\n', '\r', '#']) {
        return Err(FormatError::invalid_data(
            "invalid OBJ material library name",
        ));
    }
    Ok(serialize_obj_named(mesh, &name))
}

/// Writes a mesh as a UTF-8 (no BOM) `.obj` file plus its sibling `.mtl`.
///
/// The MTL file is named after the OBJ file stem (for example `scene.obj`
/// writes `scene.mtl`). The mesh is validated with [`Mesh::validate`] before
/// anything is written.
pub fn write_obj(path: &Path, mesh: &Mesh) -> Result<()> {
    write_obj_with_encoding(path, mesh, TextEncoding::Utf8)
}

/// Writes a mesh as an `.obj` file and sibling `.mtl`, both in `encoding`.
///
/// `encoding` applies to the OBJ text and the MTL text alike. Legacy encodings
/// (Big5-HKSCS, Shift-JIS) fail with [`FormatError::Encoding`] when any name
/// or texture path cannot be represented instead of substituting replacement
/// characters. The mesh is validated with [`Mesh::validate`] first, and both
/// texts are checked for representability before either file is written, so a
/// legacy-encoding failure does not leave a half-written pair behind. The MTL
/// file is written before the OBJ file that references it.
pub fn write_obj_with_encoding(path: &Path, mesh: &Mesh, encoding: TextEncoding) -> Result<()> {
    let output = serialize_obj_for(path, mesh)?;
    let mtl_path = path.with_file_name(&output.mtl_file_name);
    ensure_encodable(&mtl_path, &output.mtl, encoding)?;
    ensure_encodable(path, &output.obj, encoding)?;
    write_text_file(&mtl_path, &output.mtl, encoding)?;
    write_text_file(path, &output.obj, encoding)?;
    Ok(())
}

/// Verifies that `text` can be encoded in `encoding` before any output file is
/// written, using the same diagnostic wording as [`write_text_file`].
fn ensure_encodable(path: &Path, text: &str, encoding: TextEncoding) -> Result<()> {
    bve_core::encode_text(text, encoding)
        .map(|_encoded| ())
        .map_err(|error| {
            FormatError::encoding(
                path,
                format!(
                    "{error}; export as UTF-8 or remove characters unsupported by {}",
                    encoding.label()
                ),
            )
        })
}

/// Reads a Wavefront `.obj` file and the MTL libraries it references.
///
/// The OBJ text and every referenced MTL file are decoded with automatic
/// UTF-8 / Big5-HKSCS / Shift-JIS detection. Missing OBJ files are reported
/// as [`FormatError::Io`]; malformed statements, missing referenced MTL files,
/// undefined materials, and bad face indices are reported as
/// [`FormatError::Parse`] with the affected file and one-based line.
pub fn read_obj(path: &Path) -> Result<Mesh> {
    read_obj_with_encoding(path, None)
}

/// Reads a Wavefront `.obj` file, using `explicit` for the OBJ and every MTL
/// it references instead of auto-detection.
///
/// Passing `None` is identical to [`read_obj`]. An explicit encoding applies
/// to both files so a legacy-authored pair round-trips in one encoding.
pub fn read_obj_with_encoding(path: &Path, explicit: Option<TextEncoding>) -> Result<Mesh> {
    let loaded = read_text_file(path, explicit)?;
    parse_obj_with_encoding(&loaded.text, path, explicit)
}

/// Parses Wavefront OBJ text, loading any referenced MTL libraries relative to
/// `source_path`'s parent directory.
///
/// `source_path` is used for diagnostics and for the provenance recorded on
/// each submesh; it does not have to exist. Material libraries are decoded
/// with automatic encoding detection (use [`read_obj_with_encoding`] to force
/// an encoding for both files). A `mtllib` reference that cannot be found, a
/// `usemtl` name absent from the loaded libraries, and malformed or
/// out-of-range geometry all produce [`FormatError::Parse`] carrying the
/// source path and one-based line.
pub fn parse_obj(text: &str, source_path: &Path) -> Result<Mesh> {
    parse_obj_with_encoding(text, source_path, None)
}

/// Parses Wavefront MTL text without touching the filesystem.
///
/// `source_path` is only used in diagnostics. Duplicate `newmtl` names are
/// resolved in favour of the last definition, so the returned list contains
/// each name at most once. This is the same parser [`parse_obj`] uses after
/// decoding a referenced library.
pub fn parse_mtl(text: &str, source_path: &Path) -> Result<Vec<MtlMaterial>> {
    let mut materials = Vec::new();
    parse_mtl_text(text, source_path, &mut materials)?;
    Ok(materials)
}

fn parse_obj_with_encoding(
    text: &str,
    source_path: &Path,
    mtl_encoding: Option<TextEncoding>,
) -> Result<Mesh> {
    let mut parser = ObjParser::new(source_path, mtl_encoding);
    parser.parse(text)?;
    Ok(Mesh::from_submeshes(parser.submeshes))
}

fn serialize_obj_named(mesh: &Mesh, mtl_file_name: &str) -> ObjOutput {
    let mut obj = String::new();
    let mut mtl = String::new();

    let _ = writeln!(obj, "# openBVE Wavefront OBJ exported by bve-formats");
    obj.push_str("# Coordinates are native openBVE left-handed: +X right, +Y up, +Z forward.\n");
    obj.push_str("# No axis, UV, or triangle winding conversion is applied.\n");
    let _ = writeln!(obj, "mtllib {}", mtllib_reference(mtl_file_name));

    mtl.push_str("# openBVE Wavefront MTL exported by bve-formats\n");
    mtl.push_str(
        "# Geometry conventions and coordinates are defined by the accompanying OBJ file.\n",
    );

    let mut vertex_count = 0usize;
    let mut uv_count = 0usize;
    let mut normal_count = 0usize;

    for (submesh_index, submesh) in mesh.submeshes.iter().enumerate() {
        let material_name = format!("material_{submesh_index}");
        let object_name = submesh
            .name
            .as_deref()
            .map(sanitize_inline_text)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| format!("object_{submesh_index}"));

        let _ = writeln!(obj);
        let _ = writeln!(obj, "o {object_name}");

        for vertex in &submesh.vertices {
            let _ = writeln!(
                obj,
                "v {} {} {}",
                format_float(vertex.position.x),
                format_float(vertex.position.y),
                format_float(vertex.position.z)
            );
        }
        for vertex in &submesh.vertices {
            let _ = writeln!(
                obj,
                "vt {} {}",
                format_float(vertex.uv.x),
                format_float(vertex.uv.y)
            );
        }

        // One `vn` per vertex that already has an authored normal. Vertices
        // with a zero normal receive per-triangle geometric normals below.
        let mut normal_indices: Vec<Option<usize>> = Vec::with_capacity(submesh.vertices.len());
        for vertex in &submesh.vertices {
            if vertex.has_normal() {
                normal_count += 1;
                normal_indices.push(Some(normal_count));
                let _ = writeln!(
                    obj,
                    "vn {} {} {}",
                    format_float(vertex.normal.x),
                    format_float(vertex.normal.y),
                    format_float(vertex.normal.z)
                );
            } else {
                normal_indices.push(None);
            }
        }

        let _ = writeln!(obj, "g {object_name}");
        let _ = writeln!(obj, "usemtl {material_name}");

        for face in &submesh.faces {
            let Some(first) = face.indices.first().copied() else {
                continue;
            };
            let Some(tail) = face.indices.get(1..) else {
                continue;
            };
            for pair in tail.windows(2) {
                let [second, third] = pair else {
                    continue;
                };
                let locals = [first, *second, *third];
                let mut resolved = [0usize; 3];
                let mut valid = true;
                for (slot, local) in locals.iter().enumerate() {
                    match usize::try_from(*local) {
                        Ok(index) if index < submesh.vertices.len() => resolved[slot] = index,
                        _ => {
                            valid = false;
                            break;
                        }
                    }
                }
                if !valid {
                    continue;
                }

                let positions = [
                    submesh.vertices[resolved[0]].position,
                    submesh.vertices[resolved[1]].position,
                    submesh.vertices[resolved[2]].position,
                ];
                let geometric = geometric_normal(positions[0], positions[1], positions[2]);

                let mut corner_normals = [0usize; 3];
                let mut computed_normal: Option<usize> = None;
                for (slot, local) in resolved.iter().enumerate() {
                    corner_normals[slot] = match normal_indices.get(*local).copied().flatten() {
                        Some(index) => index,
                        None => match computed_normal {
                            Some(index) => index,
                            None => {
                                normal_count += 1;
                                computed_normal = Some(normal_count);
                                let _ = writeln!(
                                    obj,
                                    "vn {} {} {}",
                                    format_float(geometric.x),
                                    format_float(geometric.y),
                                    format_float(geometric.z)
                                );
                                normal_count
                            }
                        },
                    };
                }

                let _ = write!(obj, "f");
                for (slot, local) in resolved.iter().enumerate() {
                    let vertex_index = vertex_count + local + 1;
                    let uv_index = uv_count + local + 1;
                    let _ = write!(obj, " {vertex_index}/{uv_index}/{}", corner_normals[slot]);
                }
                obj.push('\n');
            }
        }

        vertex_count += submesh.vertices.len();
        uv_count += submesh.vertices.len();

        write_mtl_entry(&mut mtl, &material_name, &submesh.material);
    }

    ObjOutput {
        obj,
        mtl,
        mtl_file_name: mtl_file_name.to_owned(),
    }
}

fn write_mtl_entry(mtl: &mut String, material_name: &str, material: &Material) {
    let _ = writeln!(mtl);
    let _ = writeln!(mtl, "newmtl {material_name}");
    let _ = writeln!(
        mtl,
        "Kd {} {} {}",
        channel(material.color[0]),
        channel(material.color[1]),
        channel(material.color[2])
    );
    let _ = writeln!(
        mtl,
        "Ke {} {} {}",
        channel(material.emissive_color[0]),
        channel(material.emissive_color[1]),
        channel(material.emissive_color[2])
    );
    let _ = writeln!(mtl, "d {}", channel(material.color[3]));

    if let Some(path) = material.daytime_texture.as_deref() {
        write_map(mtl, "map_Kd", path);
    }
    if let Some(path) = material.emissive_texture.as_deref() {
        write_map(mtl, "map_Ke", path);
    }
    if let Some(path) = material.opacity_texture.as_deref() {
        write_map(mtl, "map_d", path);
    }
}

fn write_map(mtl: &mut String, keyword: &str, authored_path: &str) {
    let normalized = normalize_texture_path(authored_path);
    if normalized.is_empty() {
        return;
    }
    if (normalized.starts_with('#') || normalized.chars().any(char::is_whitespace))
        && !normalized.contains('"')
    {
        let _ = writeln!(mtl, "{keyword} \"{normalized}\"");
    } else {
        let _ = writeln!(mtl, "{keyword} {normalized}");
    }
}

fn mtl_file_name_for(path: &Path) -> Result<String> {
    let Some(stem) = path.file_stem() else {
        return Err(FormatError::invalid_data(format!(
            "output path `{}` has no file stem from which to name a material library",
            path.display()
        )));
    };
    let stem = stem.to_string_lossy();
    if stem.is_empty() {
        return Err(FormatError::invalid_data(format!(
            "output path `{}` has an empty file stem from which to name a material library",
            path.display()
        )));
    }
    Ok(format!("{stem}.mtl"))
}

fn mtllib_reference(mtl_file_name: &str) -> String {
    if mtl_file_name.chars().any(char::is_whitespace) {
        format!("\"{mtl_file_name}\"")
    } else {
        mtl_file_name.to_owned()
    }
}

fn channel(value: u8) -> String {
    format_float(f64::from(value) / 255.0)
}

fn format_float(value: f64) -> String {
    format!("{value}")
}

/// Cleans a single-line OBJ/MTL text field: trims surrounding whitespace and
/// replaces line breaks or tabs with spaces so the value cannot split a line.
fn sanitize_inline_text(value: &str) -> String {
    value
        .chars()
        .map(|character| match character {
            '\r' | '\n' | '\t' => ' ',
            other => other,
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Normalizes an authored texture path for MTL output: backslashes become
/// forward slashes, line breaks cannot escape the statement, and surrounding
/// whitespace is trimmed. An all-whitespace path yields an empty string.
fn normalize_texture_path(value: &str) -> String {
    value
        .chars()
        .map(|character| match character {
            '\\' => '/',
            '\r' | '\n' | '\t' => ' ',
            other => other,
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Computes the unit normal of `(a, b, c)` following the polygon winding
/// (equivalent to Newell's method for a triangle). Degenerate triangles get a
/// deterministic unit fallback so exported normals stay valid.
fn geometric_normal(a: DVec3, b: DVec3, c: DVec3) -> DVec3 {
    let cross = (b - a).cross(c - a);
    let length = cross.length();
    if length > 1e-12 && length.is_finite() {
        cross / length
    } else {
        DEGENERATE_NORMAL
    }
}

/// Removes an OBJ/MTL comment from a line.
///
/// A `#` starts a comment at the beginning of a line or after whitespace,
/// unless it appears inside a double-quoted token. Keeping an embedded `#`
/// (as in `wood#1.png`) preserves authored file names.
fn strip_comment(line: &str) -> &str {
    let mut previous_whitespace = true;
    let mut in_quotes = false;
    for (index, character) in line.char_indices() {
        if character == '"' {
            in_quotes = !in_quotes;
        } else if character == '#' && previous_whitespace && !in_quotes {
            return &line[..index];
        }
        previous_whitespace = character.is_whitespace();
    }
    line
}

/// Splits a trimmed directive line into its keyword and the remaining text.
fn split_directive(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.find(char::is_whitespace) {
        Some(index) => Some((&trimmed[..index], trimmed[index..].trim())),
        None => Some((trimmed, "")),
    }
}

/// One parsed token together with the byte offset where it starts in the
/// source text, so map file names can keep their original interior spacing.
struct Token {
    text: String,
    start: usize,
}

/// Splits `input` on whitespace while treating double quotes as grouping
/// characters. Quote characters are removed from token text. Backslashes are
/// left untouched because they are path separators in Windows-authored MTL.
fn tokenize_quoted(input: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut text = String::new();
    let mut start: Option<usize> = None;
    let mut in_quotes = false;
    for (index, character) in input.char_indices() {
        if character == '"' {
            start.get_or_insert(index);
            in_quotes = !in_quotes;
            continue;
        }
        if !in_quotes && character.is_whitespace() {
            if let Some(token_start) = start.take() {
                tokens.push(Token {
                    text: std::mem::take(&mut text),
                    start: token_start,
                });
            }
            continue;
        }
        start.get_or_insert(index);
        text.push(character);
    }
    if let Some(token_start) = start {
        tokens.push(Token {
            text,
            start: token_start,
        });
    }
    tokens
}

fn strip_wrapping_quotes(value: &str) -> &str {
    let trimmed = value.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    }
}

/// Resolves an authored relative (or absolute) path against `base_dir`,
/// preferring an exact file and falling back to a case-insensitive component
/// walk.
fn resolve_referenced_file(base_dir: &Path, authored: &str) -> Option<PathBuf> {
    let normalized = authored.replace('\\', "/");
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = base_dir.join(trimmed);
    if candidate.is_file() {
        return Some(candidate);
    }
    bve_core::resolve_case_insensitive_path(&candidate).filter(|resolved| resolved.is_file())
}

/// Number of arguments accepted by a Wavefront map option, as `(minimum,
/// maximum)`. Options taking up to three numbers may stop early because the
/// final non-option token is the texture file name.
fn map_option_arity(option: &str) -> Option<(usize, usize)> {
    match option.to_ascii_lowercase().as_str() {
        "-blendu" | "-blendv" | "-boost" | "-texres" | "-clamp" | "-bm" | "-imfchan" | "-type" => {
            Some((1, 1))
        }
        "-mm" => Some((2, 2)),
        "-o" | "-s" | "-t" => Some((1, 3)),
        _ => None,
    }
}

fn parse_map_path(rest: &str, source_path: &Path, line: usize, keyword: &str) -> Result<String> {
    let tokens = tokenize_quoted(rest);
    let mut index = 0usize;
    while index < tokens.len() {
        let option = tokens[index].text.clone();
        if !option.starts_with('-') {
            break;
        }
        let Some((minimum, maximum)) = map_option_arity(&option) else {
            break;
        };
        index += 1;
        let mut consumed = 0usize;
        while consumed < minimum {
            if index >= tokens.len() {
                return Err(FormatError::parse(
                    source_path,
                    line,
                    format!("`{keyword}` map option `{option}` is missing an argument"),
                ));
            }
            index += 1;
            consumed += 1;
        }
        // Variable-length numeric option arguments never swallow a final
        // non-numeric token, which is the texture file name. Negative numbers
        // (for example `-o -0.5 -0.5`) are arguments, not new options. A
        // trailing numeric token is treated as an option argument, so
        // `map_Kd -s 1 1 1` correctly reports the missing texture path.
        while consumed < maximum
            && index < tokens.len()
            && (!tokens[index].text.starts_with('-') || looks_like_number(&tokens[index].text))
            && (index + 1 < tokens.len() || looks_like_number(&tokens[index].text))
        {
            index += 1;
            consumed += 1;
        }
    }

    let Some(first) = tokens.get(index) else {
        return Err(FormatError::parse(
            source_path,
            line,
            format!("`{keyword}` requires a texture file path"),
        ));
    };

    let path_text = if index + 1 == tokens.len() {
        strip_wrapping_quotes(rest[first.start..].trim()).to_owned()
    } else {
        tokens[index..]
            .iter()
            .map(|token| token.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let normalized = path_text.replace('\\', "/");
    let normalized = normalized.trim();
    if normalized.is_empty() {
        return Err(FormatError::parse(
            source_path,
            line,
            format!("`{keyword}` requires a texture file path"),
        ));
    }
    Ok(normalized.to_owned())
}

fn parse_floats(
    rest: &str,
    source_path: &Path,
    line: usize,
    keyword: &str,
    minimum: usize,
) -> Result<Vec<f64>> {
    let mut values = Vec::new();
    for token in rest.split_whitespace() {
        let value: f64 = token.parse().map_err(|_| {
            FormatError::parse(
                source_path,
                line,
                format!("`{keyword}` has invalid number `{token}`"),
            )
        })?;
        if !value.is_finite() {
            return Err(FormatError::parse(
                source_path,
                line,
                format!("`{keyword}` has non-finite number `{token}`"),
            ));
        }
        values.push(value);
    }
    if values.len() < minimum {
        return Err(FormatError::parse(
            source_path,
            line,
            format!(
                "`{keyword}` requires at least {minimum} numbers, found {}",
                values.len()
            ),
        ));
    }
    Ok(values)
}

fn looks_like_number(token: &str) -> bool {
    token.parse::<f64>().is_ok()
}

/// Parses the first number of a statement such as `d 0.5 -halo`, ignoring any
/// trailing option tokens.
fn parse_first_number(rest: &str, source_path: &Path, line: usize, keyword: &str) -> Result<f64> {
    let Some(token) = rest.split_whitespace().next() else {
        return Err(FormatError::parse(
            source_path,
            line,
            format!("`{keyword}` requires a number"),
        ));
    };
    let value: f64 = token.parse().map_err(|_| {
        FormatError::parse(
            source_path,
            line,
            format!("`{keyword}` has invalid number `{token}`"),
        )
    })?;
    if !value.is_finite() {
        return Err(FormatError::parse(
            source_path,
            line,
            format!("`{keyword}` has non-finite number `{token}`"),
        ));
    }
    Ok(value)
}

fn parse_channel(value: f64) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn parse_rgb(rest: &str, source_path: &Path, line: usize, keyword: &str) -> Result<[u8; 3]> {
    let values = parse_floats(rest, source_path, line, keyword, 3)?;
    let red = parse_channel(values[0]);
    let green = parse_channel(values[1]);
    let blue = parse_channel(values[2]);
    Ok([red, green, blue])
}

fn opacity_byte(opacity: f64) -> u8 {
    parse_channel(opacity)
}

fn upsert_material(materials: &mut Vec<MtlMaterial>, material: MtlMaterial) {
    if let Some(existing) = materials
        .iter_mut()
        .find(|existing| existing.name == material.name)
    {
        *existing = material;
    } else {
        materials.push(material);
    }
}

fn parse_mtl_text(text: &str, source_path: &Path, materials: &mut Vec<MtlMaterial>) -> Result<()> {
    let text = strip_bom(text);
    let (lines, _trailing) = split_lines(text);
    let mut current: Option<MtlMaterial> = None;

    for (index, raw_line) in lines.iter().enumerate() {
        let line_number = index + 1;
        let line = strip_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        let Some((keyword, rest)) = split_directive(line) else {
            continue;
        };

        if keyword.eq_ignore_ascii_case("newmtl") {
            if let Some(material) = current.take() {
                upsert_material(materials, material);
            }
            let name = rest.trim();
            if name.is_empty() {
                return Err(FormatError::parse(
                    source_path,
                    line_number,
                    "`newmtl` requires a material name",
                ));
            }
            current = Some(MtlMaterial {
                name: name.to_owned(),
                material: Material::default(),
            });
            continue;
        }

        let Some(entry) = current.as_mut() else {
            return Err(FormatError::parse(
                source_path,
                line_number,
                format!("`{keyword}` appears before any `newmtl` declaration"),
            ));
        };

        if keyword.eq_ignore_ascii_case("Kd") {
            let rgb = parse_rgb(rest, source_path, line_number, "Kd")?;
            entry.material.color[0] = rgb[0];
            entry.material.color[1] = rgb[1];
            entry.material.color[2] = rgb[2];
        } else if keyword.eq_ignore_ascii_case("Ke") {
            entry.material.emissive_color = parse_rgb(rest, source_path, line_number, "Ke")?;
        } else if keyword.eq_ignore_ascii_case("d") {
            let value = parse_first_number(rest, source_path, line_number, "d")?;
            // Negative dissolve factors are tolerated as their absolute value.
            entry.material.color[3] = opacity_byte(value.abs());
        } else if keyword.eq_ignore_ascii_case("Tr") {
            let value = parse_first_number(rest, source_path, line_number, "Tr")?;
            // Legacy Tr is transparency: alpha = 1 - transparency.
            entry.material.color[3] = opacity_byte(1.0 - value);
        } else if keyword.eq_ignore_ascii_case("map_Kd") {
            entry.material.daytime_texture =
                Some(parse_map_path(rest, source_path, line_number, "map_Kd")?);
        } else if keyword.eq_ignore_ascii_case("map_Ke") {
            entry.material.emissive_texture =
                Some(parse_map_path(rest, source_path, line_number, "map_Ke")?);
        } else if keyword.eq_ignore_ascii_case("map_d") || keyword.eq_ignore_ascii_case("map_D") {
            entry.material.opacity_texture =
                Some(parse_map_path(rest, source_path, line_number, "map_d")?);
        }
        // Any other statement (Ka, Ks, Ns, illum, bump maps, ...) is ignored.
    }

    if let Some(material) = current.take() {
        upsert_material(materials, material);
    }
    Ok(())
}

/// Interned vertex identity: bit patterns of the position, UV, and effective
/// normal. `-0.0` is canonicalized to `+0.0` so signed zeros still deduplicate.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct VertexKey {
    position: [u64; 3],
    uv: [u64; 2],
    normal: [u64; 3],
}

impl VertexKey {
    fn new(position: DVec3, uv: DVec2, normal: DVec3) -> Self {
        Self {
            position: [
                canonical_bits(position.x),
                canonical_bits(position.y),
                canonical_bits(position.z),
            ],
            uv: [canonical_bits(uv.x), canonical_bits(uv.y)],
            normal: [
                canonical_bits(normal.x),
                canonical_bits(normal.y),
                canonical_bits(normal.z),
            ],
        }
    }
}

fn canonical_bits(value: f64) -> u64 {
    if value == 0.0 {
        0.0f64.to_bits()
    } else {
        value.to_bits()
    }
}

/// Resolves a face index token against `count` definitions.
///
/// Positive indices are one-based; negative indices are relative to the end
/// of the list (`-1` is the last entry). Zero and out-of-range values are
/// rejected with a parse diagnostic.
fn resolve_index(
    raw: &str,
    count: usize,
    kind: &str,
    source_path: &Path,
    line: usize,
) -> Result<usize> {
    let parsed: i64 = raw.parse().map_err(|_| {
        FormatError::parse(
            source_path,
            line,
            format!("invalid {kind} index `{raw}` in face"),
        )
    })?;
    if parsed == 0 {
        return Err(FormatError::parse(
            source_path,
            line,
            format!("{kind} index 0 is invalid; OBJ face indices are 1-based"),
        ));
    }
    let resolved = if parsed > 0 {
        usize::try_from(parsed - 1).ok()
    } else {
        let count = i64::try_from(count).unwrap_or(i64::MAX);
        usize::try_from(count + parsed).ok()
    };
    match resolved {
        Some(index) if index < count => Ok(index),
        _ => Err(FormatError::parse(
            source_path,
            line,
            format!(
                "{kind} index {parsed} is out of range ({count} {kind} definitions are available)"
            ),
        )),
    }
}

fn optional_index_part(part: &str) -> Option<&str> {
    (!part.is_empty()).then_some(part)
}

/// One resolved face corner. `position` is always present; `uv` and `normal`
/// are `None` when the corresponding face field was omitted or empty.
#[derive(Clone, Copy)]
struct CornerRef {
    position: usize,
    uv: Option<usize>,
    normal: Option<usize>,
}

fn parse_face_corner(
    token: &str,
    counts: (usize, usize, usize),
    source_path: &Path,
    line: usize,
) -> Result<CornerRef> {
    let parts: Vec<&str> = token.split('/').collect();
    let (position_raw, uv_raw, normal_raw) = match parts.as_slice() {
        [position] => (*position, None, None),
        [position, uv] => (*position, optional_index_part(uv), None),
        [position, uv, normal] => (
            *position,
            optional_index_part(uv),
            optional_index_part(normal),
        ),
        _ => {
            return Err(FormatError::parse(
                source_path,
                line,
                format!("malformed face vertex `{token}`; expected v, v/vt, v//vn, or v/vt/vn"),
            ));
        }
    };
    if position_raw.is_empty() {
        return Err(FormatError::parse(
            source_path,
            line,
            format!("malformed face vertex `{token}`; the vertex index is missing"),
        ));
    }
    let position = resolve_index(position_raw, counts.0, "vertex", source_path, line)?;
    let uv = match uv_raw {
        Some(raw) => Some(resolve_index(
            raw,
            counts.1,
            "texture coordinate",
            source_path,
            line,
        )?),
        None => None,
    };
    let normal = match normal_raw {
        Some(raw) => Some(resolve_index(raw, counts.2, "normal", source_path, line)?),
        None => None,
    };
    Ok(CornerRef {
        position,
        uv,
        normal,
    })
}

fn intern_vertex(
    vertices: &mut Vec<Vertex>,
    lookup: &mut HashMap<VertexKey, u32>,
    vertex: Vertex,
    source_path: &Path,
    line: usize,
) -> Result<u32> {
    let key = VertexKey::new(vertex.position, vertex.uv, vertex.normal);
    if let Some(existing) = lookup.get(&key) {
        return Ok(*existing);
    }
    let index = u32::try_from(vertices.len()).map_err(|_| {
        FormatError::parse(
            source_path,
            line,
            "too many unique vertices for 32-bit Wavefront OBJ indices",
        )
    })?;
    vertices.push(vertex);
    lookup.insert(key, index);
    Ok(index)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Naming {
    #[default]
    Object,
    Group,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct GroupKey {
    object: Option<String>,
    group: Option<String>,
}

struct ActiveBatch {
    name: Option<String>,
    material_name: Option<String>,
    material_line: Option<usize>,
    vertices: Vec<Vertex>,
    lookup: HashMap<VertexKey, u32>,
    faces: Vec<Face>,
    first_line: usize,
    last_line: usize,
    builder_index: usize,
    material_index: usize,
}

struct ObjParser<'a> {
    source_path: &'a Path,
    mtl_encoding: Option<TextEncoding>,
    positions: Vec<DVec3>,
    uvs: Vec<DVec2>,
    normals: Vec<DVec3>,
    materials: Vec<MtlMaterial>,
    object_name: Option<String>,
    group_name: Option<String>,
    naming: Naming,
    material_name: Option<String>,
    material_line: Option<usize>,
    pending_split: bool,
    pending_start_line: Option<usize>,
    active: Option<ActiveBatch>,
    submeshes: Vec<SubMesh>,
    emitted_group_key: Option<GroupKey>,
    current_builder_index: usize,
    current_material_index: usize,
}

impl<'a> ObjParser<'a> {
    fn new(source_path: &'a Path, mtl_encoding: Option<TextEncoding>) -> Self {
        Self {
            source_path,
            mtl_encoding,
            positions: Vec::new(),
            uvs: Vec::new(),
            normals: Vec::new(),
            materials: Vec::new(),
            object_name: None,
            group_name: None,
            naming: Naming::Object,
            material_name: None,
            material_line: None,
            pending_split: false,
            pending_start_line: None,
            active: None,
            submeshes: Vec::new(),
            emitted_group_key: None,
            current_builder_index: 0,
            current_material_index: 0,
        }
    }

    fn parse(&mut self, text: &str) -> Result<()> {
        let text = strip_bom(text);
        let (lines, _trailing) = split_lines(text);
        for (index, raw_line) in lines.iter().enumerate() {
            let line_number = index + 1;
            let line = strip_comment(raw_line).trim();
            if line.is_empty() {
                continue;
            }
            let Some((keyword, rest)) = split_directive(line) else {
                continue;
            };

            if keyword.eq_ignore_ascii_case("v") {
                let values = parse_floats(rest, self.source_path, line_number, "v", 3)?;
                self.positions
                    .push(DVec3::new(values[0], values[1], values[2]));
            } else if keyword.eq_ignore_ascii_case("vt") {
                let values = parse_floats(rest, self.source_path, line_number, "vt", 1)?;
                let v = values.get(1).copied().unwrap_or(0.0);
                self.uvs.push(DVec2::new(values[0], v));
            } else if keyword.eq_ignore_ascii_case("vn") {
                let values = parse_floats(rest, self.source_path, line_number, "vn", 3)?;
                self.normals
                    .push(DVec3::new(values[0], values[1], values[2]));
            } else if keyword.eq_ignore_ascii_case("f") {
                let corners = self.parse_face_corners(rest, line_number)?;
                self.emit_face(&corners, line_number)?;
            } else if keyword.eq_ignore_ascii_case("o") {
                let name = non_empty_name(rest);
                if self.object_name != name || self.naming != Naming::Object {
                    self.object_name = name;
                    self.naming = Naming::Object;
                    self.note_split(line_number);
                }
            } else if keyword.eq_ignore_ascii_case("g") {
                let name = non_empty_name(rest);
                if self.group_name != name || self.naming != Naming::Group {
                    self.group_name = name;
                    self.naming = Naming::Group;
                    self.note_split(line_number);
                }
            } else if keyword.eq_ignore_ascii_case("usemtl") {
                let name = rest.trim();
                if name.is_empty() {
                    return Err(FormatError::parse(
                        self.source_path,
                        line_number,
                        "`usemtl` requires a material name",
                    ));
                }
                if self.material_name.as_deref() != Some(name) {
                    self.material_name = Some(name.to_owned());
                    self.material_line = Some(line_number);
                    self.note_split(line_number);
                }
            } else if keyword.eq_ignore_ascii_case("mtllib") {
                self.load_mtllib(rest, line_number)?;
            }
            // `s`, `vp`, `l`, `p`, and every other statement are ignored.
        }
        self.finish_active()?;
        Ok(())
    }

    fn note_split(&mut self, line_number: usize) {
        self.pending_split = true;
        self.pending_start_line.get_or_insert(line_number);
    }

    fn display_name(&self) -> Option<String> {
        let primary = match self.naming {
            Naming::Object => self.object_name.as_ref().or(self.group_name.as_ref()),
            Naming::Group => self.group_name.as_ref().or(self.object_name.as_ref()),
        };
        primary.cloned()
    }

    fn parse_face_corners(&self, rest: &str, line: usize) -> Result<Vec<CornerRef>> {
        let tokens: Vec<&str> = rest.split_whitespace().collect();
        if tokens.len() < 3 {
            return Err(FormatError::parse(
                self.source_path,
                line,
                format!(
                    "face requires at least three corners, found {}",
                    tokens.len()
                ),
            ));
        }
        let counts = (self.positions.len(), self.uvs.len(), self.normals.len());
        let mut corners = Vec::with_capacity(tokens.len());
        for token in tokens {
            corners.push(parse_face_corner(token, counts, self.source_path, line)?);
        }
        Ok(corners)
    }

    fn emit_face(&mut self, corners: &[CornerRef], line: usize) -> Result<()> {
        if corners.len() < 3 {
            return Err(FormatError::parse(
                self.source_path,
                line,
                "face requires at least three corners",
            ));
        }

        let group_key = GroupKey {
            object: self.object_name.clone(),
            group: self.group_name.clone(),
        };
        if self.active.is_none() || self.pending_split {
            self.finish_active()?;
            let (builder_index, material_index) = match self.emitted_group_key.as_ref() {
                None => (0, 0),
                Some(previous) if *previous == group_key => {
                    (self.current_builder_index, self.current_material_index + 1)
                }
                Some(_) => (self.current_builder_index + 1, 0),
            };
            self.current_builder_index = builder_index;
            self.current_material_index = material_index;
            self.emitted_group_key = Some(group_key);
            let name = self.display_name();
            let first_line = self.pending_start_line.take().unwrap_or(line);
            self.active = Some(ActiveBatch {
                name,
                material_name: self.material_name.clone(),
                material_line: self.material_line,
                vertices: Vec::new(),
                lookup: HashMap::new(),
                faces: Vec::new(),
                first_line,
                last_line: line,
                builder_index,
                material_index,
            });
        }
        self.pending_split = false;

        let Some(mut active) = self.active.take() else {
            return Err(FormatError::parse(
                self.source_path,
                line,
                "internal error: no active Wavefront OBJ batch",
            ));
        };
        let Some(first) = corners.first().copied() else {
            self.active = Some(active);
            return Ok(());
        };
        let Some(tail) = corners.get(1..) else {
            self.active = Some(active);
            return Ok(());
        };

        for pair in tail.windows(2) {
            let [second, third] = pair else {
                continue;
            };
            let triangle = [first, *second, *third];

            let mut positions = [DVec3::ZERO; 3];
            for (slot, corner) in triangle.iter().enumerate() {
                positions[slot] = *self.positions.get(corner.position).ok_or_else(|| {
                    FormatError::parse(
                        self.source_path,
                        line,
                        format!(
                            "face references vertex {} but only {} vertices are defined",
                            corner.position + 1,
                            self.positions.len()
                        ),
                    )
                })?;
            }
            let geometric = geometric_normal(positions[0], positions[1], positions[2]);

            let mut indices = [0u32; 3];
            for (slot, corner) in triangle.iter().enumerate() {
                let normal = match corner.normal {
                    Some(index) => *self.normals.get(index).ok_or_else(|| {
                        FormatError::parse(
                            self.source_path,
                            line,
                            format!(
                                "face references normal {} but only {} normals are defined",
                                index + 1,
                                self.normals.len()
                            ),
                        )
                    })?,
                    None => geometric,
                };
                let uv = match corner.uv {
                    Some(index) => *self.uvs.get(index).ok_or_else(|| {
                        FormatError::parse(
                            self.source_path,
                            line,
                            format!(
                                "face references texture coordinate {} but only {} are defined",
                                index + 1,
                                self.uvs.len()
                            ),
                        )
                    })?,
                    None => DVec2::ZERO,
                };
                let vertex = Vertex::with_attributes(positions[slot], normal, uv);
                indices[slot] = intern_vertex(
                    &mut active.vertices,
                    &mut active.lookup,
                    vertex,
                    self.source_path,
                    line,
                )?;
            }

            active.faces.push(Face::triangle(indices));
            active.last_line = line;
        }

        self.active = Some(active);
        Ok(())
    }

    fn load_mtllib(&mut self, rest: &str, line: usize) -> Result<()> {
        let remainder = rest.trim();
        if remainder.is_empty() {
            return Err(FormatError::parse(
                self.source_path,
                line,
                "`mtllib` requires at least one material library file name",
            ));
        }
        let base_dir = self.source_path.parent().unwrap_or_else(|| Path::new(""));

        let mut names: Vec<String> = Vec::new();
        let whole = strip_wrapping_quotes(remainder);
        if resolve_referenced_file(base_dir, whole).is_some() {
            // "Handle spaces if whole remainder resolves": an unquoted file
            // name such as `my materials.mtl` is taken as one library.
            names.push(whole.to_owned());
        } else {
            for token in tokenize_quoted(remainder) {
                names.push(token.text);
            }
        }
        if names.is_empty() {
            return Err(FormatError::parse(
                self.source_path,
                line,
                "`mtllib` requires at least one material library file name",
            ));
        }

        for name in names {
            let Some(path) = resolve_referenced_file(base_dir, &name) else {
                return Err(FormatError::parse(
                    self.source_path,
                    line,
                    format!("cannot find material library `{name}` referenced by `mtllib`"),
                ));
            };
            let loaded = read_text_file(&path, self.mtl_encoding)?;
            let mut parsed = Vec::new();
            parse_mtl_text(&loaded.text, &path, &mut parsed)?;
            for material in parsed {
                upsert_material(&mut self.materials, material);
            }
        }
        Ok(())
    }

    fn finish_active(&mut self) -> Result<()> {
        let Some(active) = self.active.take() else {
            return Ok(());
        };
        let material = match active.material_name.as_deref() {
            Some(name) => {
                let Some(found) = self.materials.iter().find(|entry| entry.name == name) else {
                    let line = active.material_line.unwrap_or(active.first_line);
                    return Err(FormatError::parse(
                        self.source_path,
                        line,
                        format!(
                            "material `{name}` referenced by `usemtl` was not defined in any loaded MTL library"
                        ),
                    ));
                };
                found.material.clone()
            }
            None => Material::default(),
        };
        let provenance = BuilderProvenance {
            builder_index: active.builder_index,
            material_index: active.material_index,
            source_format: MeshSourceFormat::Obj,
            source_path: Some(self.source_path.to_path_buf()),
            first_line: active.first_line,
            last_line: active.last_line,
        };
        self.submeshes.push(SubMesh {
            name: active.name,
            vertices: active.vertices,
            faces: active.faces,
            material,
            provenance,
        });
        Ok(())
    }
}

fn non_empty_name(rest: &str) -> Option<String> {
    let trimmed = rest.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}
