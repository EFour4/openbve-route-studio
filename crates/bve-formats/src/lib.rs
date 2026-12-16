//! Readers and structured writers for openBVE 3D assets.
//!
//! Milestone 2 provides:
//! - legacy-aware text I/O (UTF-8 with/without BOM, Big5-HKSCS, Shift-JIS);
//! - the shared native left-handed [`Mesh`] model with builder provenance;
//! - `.csv` MeshBuilder and `.b3d` readers/writers with full procedural
//!   command execution;
//! - Wavefront `.obj` / `.mtl` reading and writing;
//! - `.animated` assembly parsing, lossless structured patching, and function
//!   expression tokenisation/validation/zero-state evaluation;
//! - texture loading and exact RGB colour-key alpha processing for GPU upload.
//!
//! All geometry stays in openBVE's native coordinates (`+X` right, `+Y` up,
//! `+Z` forward). Renderer handedness conversion belongs to Milestone 3.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![warn(missing_docs)]

pub mod animated;
pub mod csv_b3d;
pub mod error;
pub mod function;
pub mod interchange;
pub mod mesh;
pub mod obj;
pub mod text;
pub mod texture;

pub use animated::{
    parse_animated, read_animated, read_animated_with_encoding, AnimatedBlock, AnimatedDocument,
    AnimatedSectionKind, FunctionKey, IncludeBlock, ObjectBlock, PreservedBlock,
};
pub use csv_b3d::{
    parse_b3d, parse_csv, read_b3d, read_b3d_with_encoding, read_csv, read_csv_with_encoding,
    read_mesh_file, serialize_b3d, serialize_csv, try_serialize_b3d, try_serialize_csv, write_b3d,
    write_b3d_with_encoding, write_csv, write_csv_with_encoding, write_mesh_file,
};
pub use error::{FormatError, Result};
pub use function::{
    parse_function, tokenize_function, validate_function, FunctionContext, FunctionError,
    FunctionExpr, FunctionToken, FunctionTokenKind,
};
pub use mesh::{
    BlendMode, BuilderProvenance, Face, GlowAttenuationMode, Material, Mesh, MeshBounds,
    MeshSourceFormat, Normal, Position, SubMesh, Uv, Vertex,
};
pub use obj::{
    parse_mtl, parse_obj, read_obj, read_obj_with_encoding, serialize_obj, write_obj,
    write_obj_with_encoding, MtlMaterial, ObjOutput,
};
pub use text::{read_text_file, write_text_file, LoadedText};
pub use texture::{
    apply_color_key_rgba, decode_texture, load_texture, load_texture_with_key,
    load_texture_with_transparent, ColorKey, TextureImage,
};
