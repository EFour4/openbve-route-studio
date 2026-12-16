//! Integration tests for the openBVE MeshBuilder CSV and B3D readers/writers.
//!
//! Every test returns `TestResult` so failures can use `?`; there is no
//! `unwrap()`/`expect()` in this file.

use std::path::Path;

use bve_core::encoding::TextEncoding;
use bve_formats::csv_b3d::{
    parse_b3d, parse_csv, read_b3d, read_b3d_with_encoding, read_csv, read_csv_with_encoding,
    read_mesh_file, serialize_b3d, serialize_csv, try_serialize_b3d, try_serialize_csv, write_b3d,
    write_b3d_with_encoding, write_csv, write_csv_with_encoding, write_mesh_file,
};
use bve_formats::{
    read_text_file, write_text_file, BlendMode, BuilderProvenance, Face, FormatError,
    GlowAttenuationMode, Material, Mesh, MeshSourceFormat, SubMesh, Vertex,
};
use glam::{DVec2, DVec3};
use tempfile::tempdir;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn assert_close(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() <= 1e-9,
        "{what}: expected {expected}, got {actual}"
    );
}

fn assert_vec(actual: DVec3, expected: DVec3, what: &str) {
    assert_vec_tol(actual, expected, 1e-9, what);
}

fn assert_vec_tol(actual: DVec3, expected: DVec3, tolerance: f64, what: &str) {
    assert!(
        (actual - expected).length() <= tolerance,
        "{what}: expected {expected:?}, got {actual:?} (tolerance {tolerance})"
    );
}

fn assert_unit(normal: DVec3, what: &str) {
    assert!(
        (normal.length() - 1.0).abs() <= 1e-9,
        "{what}: normal {normal:?} is not unit length"
    );
}

fn only_submesh(mesh: &Mesh) -> &SubMesh {
    assert_eq!(
        mesh.submeshes.len(),
        1,
        "expected exactly one submesh, found {}",
        mesh.submeshes.len()
    );
    &mesh.submeshes[0]
}

fn must_parse(text: &str) -> Mesh {
    match parse_csv(text, Path::new("memory.csv")) {
        Ok(mesh) => mesh,
        Err(error) => panic!("fixture failed to parse: {error}"),
    }
}

fn must_parse_b3d(text: &str) -> Mesh {
    match parse_b3d(text, Path::new("memory.b3d")) {
        Ok(mesh) => mesh,
        Err(error) => panic!("B3D fixture failed to parse: {error}"),
    }
}

/// Compares two meshes semantically: materials, vertices, UVs, normals within
/// `tolerance`, faces and submesh order. Provenance and names are excluded.
fn assert_mesh_equiv(left: &Mesh, right: &Mesh, tolerance: f64) {
    assert_eq!(
        left.submeshes.len(),
        right.submeshes.len(),
        "submesh count differs"
    );
    for (index, (a, b)) in left
        .submeshes
        .iter()
        .zip(right.submeshes.iter())
        .enumerate()
    {
        assert_eq!(
            a.material, b.material,
            "material mismatch in submesh {index}"
        );
        assert_eq!(
            a.vertices.len(),
            b.vertices.len(),
            "vertex count mismatch in submesh {index}"
        );
        for (vertex_index, (va, vb)) in a.vertices.iter().zip(b.vertices.iter()).enumerate() {
            assert_vec_tol(
                vb.position,
                va.position,
                tolerance,
                &format!("submesh {index} vertex {vertex_index} position"),
            );
            assert_vec_tol(
                vb.normal,
                va.normal,
                tolerance,
                &format!("submesh {index} vertex {vertex_index} normal"),
            );
            assert!(
                (vb.uv - va.uv).length() <= tolerance,
                "submesh {index} vertex {vertex_index} UV: expected {:?}, got {:?}",
                va.uv,
                vb.uv
            );
        }
        assert_eq!(a.faces, b.faces, "faces differ in submesh {index}");
    }
}

fn assert_parse_error(result: Result<Mesh, FormatError>, line: usize, path: &Path) -> FormatError {
    let error = match result {
        Ok(_) => panic!("expected a parse error at line {line}, but parsing succeeded"),
        Err(error) => error,
    };
    match &error {
        FormatError::Parse {
            path: actual_path,
            line: actual_line,
            ..
        } => {
            assert_eq!(actual_path, path, "error path");
            assert_eq!(*actual_line, line, "error line");
        }
        other => panic!("expected FormatError::Parse, got {other:?}"),
    }
    error
}

// ---------------------------------------------------------------------------
// Basic parsing, defaults, provenance
// ---------------------------------------------------------------------------

#[test]
fn csv_basic_parse_material_and_provenance() -> TestResult {
    let text = r#"; a comment before the first builder
CreateMeshBuilder
AddVertex,0,0,0,0,3,4
AddVertex,1,0,0
AddVertex,0,1,0
AddFace,0,1,2
LoadTexture,station.png,station_night.png
SetTextureCoordinates,0,0.25,0.5
SetTextureCoordinates,2,0,1
SetDecalTransparentColor,10,20,30
SetBlendMode,Additive,25,DivideExponent2
SetColor,100,150,200,128
SetEmissiveColor,5,6,7
"#;
    let path = Path::new("objects/basic.csv");
    let mesh = parse_csv(text, path)?;
    assert!(mesh.validate().is_ok());
    assert_eq!(mesh.submeshes.len(), 1);
    let submesh = only_submesh(&mesh);
    assert_eq!(submesh.vertices.len(), 3);
    assert_eq!(submesh.faces.len(), 1);
    assert_eq!(submesh.triangle_count(), 1);

    // AddVertex normal is normalised like openBVE's GetNextVertex; UVs default
    // to zero and Coordinates only touches the UV.
    let vertex0 = submesh.vertices[0];
    assert_vec(vertex0.position, DVec3::new(0.0, 0.0, 0.0), "v0 position");
    assert_vec(vertex0.normal, DVec3::new(0.0, 0.6, 0.8), "v0 normal");
    assert_eq!(vertex0.uv, DVec2::new(0.25, 0.5));
    let vertex1 = submesh.vertices[1];
    assert_vec(vertex1.position, DVec3::new(1.0, 0.0, 0.0), "v1 position");
    assert_eq!(vertex1.normal, DVec3::ZERO);
    assert_eq!(vertex1.uv, DVec2::ZERO);
    let vertex2 = submesh.vertices[2];
    assert_vec(vertex2.position, DVec3::new(0.0, 1.0, 0.0), "v2 position");
    assert_eq!(vertex2.normal, DVec3::ZERO);
    assert_eq!(vertex2.uv, DVec2::new(0.0, 1.0));

    assert_eq!(submesh.faces[0].indices, vec![0, 1, 2]);
    assert!(!submesh.faces[0].double_sided);

    let material = &submesh.material;
    assert_eq!(material.color, [100, 150, 200, 128]);
    assert_eq!(material.emissive_color, [5, 6, 7]);
    assert_eq!(material.blend_mode, BlendMode::Additive);
    assert_eq!(material.glow_half_distance, 25);
    assert_eq!(
        material.glow_attenuation,
        GlowAttenuationMode::DivideExponent2
    );
    assert_eq!(material.daytime_texture.as_deref(), Some("station.png"));
    assert_eq!(
        material.nighttime_texture.as_deref(),
        Some("station_night.png")
    );
    assert_eq!(material.transparent_color, Some([10, 20, 30]));
    assert_eq!(material.emissive_texture, None);
    assert_eq!(material.opacity_texture, None);

    let provenance = &submesh.provenance;
    assert_eq!(provenance.builder_index, 0);
    assert_eq!(provenance.material_index, 0);
    assert_eq!(provenance.source_format, MeshSourceFormat::Csv);
    assert_eq!(provenance.source_path.as_deref(), Some(path));
    assert_eq!(provenance.first_line, 2);
    assert_eq!(provenance.last_line, 13);
    Ok(())
}

#[test]
fn defaults_are_white_opaque_and_zero_normals() -> TestResult {
    let mesh = must_parse(
        "CreateMeshBuilder\nAddVertex,0,0,0\nAddVertex,1,0,0\nAddVertex,0,1,0\nAddFace,0,1,2\n",
    );
    let submesh = only_submesh(&mesh);
    assert_eq!(submesh.material, Material::default());
    assert_eq!(submesh.material.color, [255, 255, 255, 255]);
    assert_eq!(submesh.material.emissive_color, [0, 0, 0]);
    assert_eq!(submesh.material.blend_mode, BlendMode::Normal);
    assert_eq!(submesh.material.glow_half_distance, 0);
    assert_eq!(
        submesh.material.glow_attenuation,
        GlowAttenuationMode::DivideExponent4
    );
    assert_eq!(submesh.material.daytime_texture, None);
    assert_eq!(submesh.material.nighttime_texture, None);
    assert_eq!(submesh.material.transparent_color, None);
    for vertex in &submesh.vertices {
        assert_eq!(vertex.normal, DVec3::ZERO);
        assert_eq!(vertex.uv, DVec2::ZERO);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Material ordering semantics
// ---------------------------------------------------------------------------

#[test]
fn set_color_affects_only_existing_faces() -> TestResult {
    let mesh = must_parse(
        r#"CreateMeshBuilder
AddVertex,0,0,0
AddVertex,1,0,0
AddVertex,0,1,0
AddVertex,1,1,0
AddFace,0,1,2
SetColor,255,0,0
AddFace,1,2,3
"#,
    );
    // The colour command retroactively colours material 0 and pushes a fresh
    // default material, so the face after it is white and uses material index 1.
    assert_eq!(mesh.submeshes.len(), 2);
    let first = &mesh.submeshes[0];
    assert_eq!(first.provenance.material_index, 0);
    assert_eq!(first.material.color, [255, 0, 0, 255]);
    assert_eq!(first.faces[0].indices, vec![0, 1, 2]);
    assert_eq!(first.vertices.len(), 3);

    let second = &mesh.submeshes[1];
    assert_eq!(second.provenance.material_index, 1);
    assert_eq!(second.provenance.builder_index, 0);
    assert_eq!(second.material.color, [255, 255, 255, 255]);
    assert_eq!(second.faces[0].indices, vec![0, 1, 2]);
    assert_eq!(second.vertices.len(), 3);
    assert_vec(
        second.vertices[0].position,
        DVec3::new(1.0, 0.0, 0.0),
        "second batch v0",
    );
    assert_vec(
        second.vertices[1].position,
        DVec3::new(0.0, 1.0, 0.0),
        "second batch v1",
    );
    assert_vec(
        second.vertices[2].position,
        DVec3::new(1.0, 1.0, 0.0),
        "second batch v2",
    );

    for submesh in &mesh.submeshes {
        assert_eq!(submesh.provenance.first_line, 1);
        assert_eq!(submesh.provenance.last_line, 8);
    }

    // A colour command before any face only colours the initial (unused)
    // material; the faces bind to the freshly appended default material.
    let mesh = must_parse(
        "CreateMeshBuilder\nSetColor,255,0,0\nAddVertex,0,0,0\nAddVertex,1,0,0\nAddVertex,0,1,0\nAddFace,0,1,2\n",
    );
    let submesh = only_submesh(&mesh);
    assert_eq!(submesh.provenance.material_index, 1);
    assert_eq!(submesh.material.color, [255, 255, 255, 255]);
    Ok(())
}

#[test]
fn emissive_color_also_affects_only_existing_faces() -> TestResult {
    let mesh = must_parse(
        r#"CreateMeshBuilder
AddVertex,0,0,0
AddVertex,1,0,0
AddVertex,0,1,0
AddVertex,1,1,0
AddFace,0,1,2
SetEmissiveColor,9,8,7
AddFace,1,2,3
"#,
    );
    assert_eq!(mesh.submeshes.len(), 2);
    assert_eq!(mesh.submeshes[0].provenance.material_index, 0);
    assert_eq!(mesh.submeshes[0].material.emissive_color, [9, 8, 7]);
    assert_eq!(mesh.submeshes[0].material.color, [255, 255, 255, 255]);
    assert_eq!(mesh.submeshes[1].provenance.material_index, 1);
    assert_eq!(mesh.submeshes[1].material.emissive_color, [0, 0, 0]);
    Ok(())
}

#[test]
fn load_transparent_blend_apply_to_all_current_materials_only() -> TestResult {
    let mesh = must_parse(
        r#"CreateMeshBuilder
AddVertex,0,0,0
AddVertex,1,0,0
AddVertex,0,1,0
AddVertex,1,1,0
AddFace,0,1,2
SetColor,10,20,30
AddFace,1,2,3
LoadTexture,all.png,all_night.png
SetDecalTransparentColor,1,2,3
SetBlendMode,Additive,7,DivideExponent2
CreateMeshBuilder
AddVertex,0,0,0
AddVertex,1,0,0
AddVertex,0,1,0
AddFace,0,1,2
"#,
    );
    assert_eq!(mesh.submeshes.len(), 3);
    for submesh in &mesh.submeshes[..2] {
        assert_eq!(submesh.material.daytime_texture.as_deref(), Some("all.png"));
        assert_eq!(
            submesh.material.nighttime_texture.as_deref(),
            Some("all_night.png")
        );
        assert_eq!(submesh.material.transparent_color, Some([1, 2, 3]));
        assert_eq!(submesh.material.blend_mode, BlendMode::Additive);
        assert_eq!(submesh.material.glow_half_distance, 7);
        assert_eq!(
            submesh.material.glow_attenuation,
            GlowAttenuationMode::DivideExponent2
        );
    }
    assert_eq!(mesh.submeshes[0].material.color, [10, 20, 30, 255]);
    assert_eq!(mesh.submeshes[1].material.color, [255, 255, 255, 255]);
    assert_eq!(mesh.submeshes[0].provenance.material_index, 0);
    assert_eq!(mesh.submeshes[1].provenance.material_index, 1);

    // Material commands in builder 0 never leak into builder 1.
    let later = &mesh.submeshes[2];
    assert_eq!(later.provenance.builder_index, 1);
    assert_eq!(later.material, Material::default());
    Ok(())
}

#[test]
fn blend_mode_without_glow_arguments_uses_defaults() -> TestResult {
    let mesh = must_parse(
        "CreateMeshBuilder\nAddVertex,0,0,0\nAddVertex,1,0,0\nAddVertex,0,1,0\nAddFace,0,1,2\nBlendMode,Additive\n",
    );
    let material = &only_submesh(&mesh).material;
    assert_eq!(material.blend_mode, BlendMode::Additive);
    assert_eq!(material.glow_half_distance, 0);
    assert_eq!(
        material.glow_attenuation,
        GlowAttenuationMode::DivideExponent4
    );

    // `BlendMode` also resets a previous glow configuration.
    let mesh = must_parse(
        "CreateMeshBuilder\nAddVertex,0,0,0\nAddVertex,1,0,0\nAddVertex,0,1,0\nAddFace,0,1,2\nSetBlendMode,Additive,30,DivideExponent2\nBlendMode,Normal\n",
    );
    let material = &only_submesh(&mesh).material;
    assert_eq!(material.blend_mode, BlendMode::Normal);
    assert_eq!(material.glow_half_distance, 0);
    assert_eq!(
        material.glow_attenuation,
        GlowAttenuationMode::DivideExponent4
    );
    Ok(())
}

#[test]
fn color_all_and_emissive_all_affect_previous_builders() -> TestResult {
    let mesh = must_parse(
        r#"CreateMeshBuilder
AddVertex,0,0,0
AddVertex,1,0,0
AddVertex,0,1,0
AddFace,0,1,2
CreateMeshBuilder
AddVertex,0,0,0
AddVertex,1,0,0
AddVertex,0,1,0
AddFace,0,1,2
ColorAll,40,50,60
EmissiveColorAll,1,2,3
"#,
    );
    assert_eq!(mesh.submeshes.len(), 2);
    assert_eq!(mesh.submeshes[0].material.color, [40, 50, 60, 255]);
    assert_eq!(mesh.submeshes[0].material.emissive_color, [1, 2, 3]);
    // Current builder's material was coloured too; its face still uses the
    // coloured material 0.
    assert_eq!(mesh.submeshes[1].material.color, [40, 50, 60, 255]);
    assert_eq!(mesh.submeshes[1].material.emissive_color, [1, 2, 3]);
    assert_eq!(mesh.submeshes[1].provenance.material_index, 0);
    Ok(())
}

// ---------------------------------------------------------------------------
// Primitives
// ---------------------------------------------------------------------------

#[test]
fn cube_matches_official_vertex_order_and_winding() -> TestResult {
    let mesh = must_parse("CreateMeshBuilder\nCube,2,3,4\n");
    let submesh = only_submesh(&mesh);
    assert_eq!(submesh.vertices.len(), 8);
    assert_eq!(submesh.faces.len(), 6);
    assert_eq!(submesh.triangle_count(), 12);
    assert_eq!(mesh.triangle_count(), 12);

    let expected_positions = [
        (2.0, 3.0, -4.0),
        (2.0, -3.0, -4.0),
        (-2.0, -3.0, -4.0),
        (-2.0, 3.0, -4.0),
        (2.0, 3.0, 4.0),
        (2.0, -3.0, 4.0),
        (-2.0, -3.0, 4.0),
        (-2.0, 3.0, 4.0),
    ];
    for (index, (x, y, z)) in expected_positions.iter().enumerate() {
        assert_vec(
            submesh.vertices[index].position,
            DVec3::new(*x, *y, *z),
            &format!("cube vertex {index}"),
        );
        assert_eq!(submesh.vertices[index].normal, DVec3::ZERO);
        assert_eq!(submesh.vertices[index].uv, DVec2::ZERO);
    }

    let expected_faces: [[u32; 4]; 6] = [
        [0, 1, 2, 3],
        [0, 4, 5, 1],
        [0, 3, 7, 4],
        [6, 5, 4, 7],
        [6, 7, 3, 2],
        [6, 2, 1, 5],
    ];
    for (index, expected) in expected_faces.iter().enumerate() {
        assert_eq!(submesh.faces[index].indices, expected, "cube face {index}");
        assert!(!submesh.faces[index].double_sided);
    }

    let bounds = mesh.bounds().ok_or("cube has no bounds")?;
    assert_vec(bounds.min, DVec3::new(-2.0, -3.0, -4.0), "cube bounds min");
    assert_vec(bounds.max, DVec3::new(2.0, 3.0, 4.0), "cube bounds max");
    assert_vec(bounds.size(), DVec3::new(4.0, 6.0, 8.0), "cube bounds size");

    // Algebraic (Newell) normals of the official winding point outwards.
    let expected_normals = [
        DVec3::new(0.0, 0.0, -1.0),
        DVec3::new(1.0, 0.0, 0.0),
        DVec3::new(0.0, 1.0, 0.0),
        DVec3::new(0.0, 0.0, 1.0),
        DVec3::new(-1.0, 0.0, 0.0),
        DVec3::new(0.0, -1.0, 0.0),
    ];
    for (index, expected) in expected_normals.iter().enumerate() {
        let normal = submesh
            .face_normal(index)
            .ok_or("cube face has no normal")?;
        assert_vec(normal, *expected, &format!("cube face {index} normal"));
    }
    Ok(())
}

#[test]
fn cylinder_side_caps_indices_and_normals() -> TestResult {
    let mesh = must_parse("CreateMeshBuilder\nCylinder,8,1,1,2\n");
    let submesh = only_submesh(&mesh);
    assert_eq!(submesh.vertices.len(), 16);
    assert_eq!(submesh.faces.len(), 10, "8 side quads + 2 caps");
    assert_eq!(submesh.triangle_count(), 28);
    assert_eq!(mesh.vertex_count(), 16);

    let half_sqrt = std::f64::consts::FRAC_1_SQRT_2;
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(1.0, 1.0, 0.0),
        "upper vertex 0",
    );
    assert_vec(
        submesh.vertices[1].position,
        DVec3::new(1.0, -1.0, 0.0),
        "lower vertex 0",
    );
    assert_vec(
        submesh.vertices[2].position,
        DVec3::new(half_sqrt, 1.0, half_sqrt),
        "upper vertex 1",
    );
    assert_vec(
        submesh.vertices[3].position,
        DVec3::new(half_sqrt, -1.0, half_sqrt),
        "lower vertex 1",
    );
    assert_vec(
        submesh.vertices[14].position,
        DVec3::new(half_sqrt, 1.0, -half_sqrt),
        "upper vertex 7",
    );

    for vertex in &submesh.vertices {
        assert_unit(vertex.normal, "cylinder vertex normal");
        assert_close(vertex.normal.y, 0.0, "straight cylinder normal y");
    }
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(1.0, 0.0, 0.0),
        "normal at angle 0",
    );
    assert_vec(
        submesh.vertices[1].normal,
        DVec3::new(1.0, 0.0, 0.0),
        "lower normal at angle 0",
    );
    assert_vec(
        submesh.vertices[2].normal,
        DVec3::new(half_sqrt, 0.0, half_sqrt),
        "normal at angle pi/4",
    );

    // Official side quad i = [2i+2, 2i+3, 2i+1, 2i] (mod 2n).
    assert_eq!(submesh.faces[0].indices, vec![2, 3, 1, 0]);
    assert_eq!(submesh.faces[1].indices, vec![4, 5, 3, 2]);
    assert_eq!(submesh.faces[7].indices, vec![0, 1, 15, 14]);
    // Caps: lower ring in increasing angle order, upper ring reversed.
    assert_eq!(submesh.faces[8].indices, vec![1, 3, 5, 7, 9, 11, 13, 15]);
    assert_eq!(submesh.faces[9].indices, vec![14, 12, 10, 8, 6, 4, 2, 0]);
    for face in &submesh.faces {
        assert!(!face.double_sided);
    }

    let side_normal = submesh.face_normal(0).ok_or("side quad has no normal")?;
    assert_unit(side_normal, "side quad 0 normal");
    let eighth = std::f64::consts::FRAC_PI_8;
    assert_vec(
        side_normal,
        DVec3::new(eighth.cos(), 0.0, eighth.sin()),
        "side quad 0 normal direction",
    );
    let lower_normal = submesh.face_normal(8).ok_or("lower cap has no normal")?;
    assert_vec(lower_normal, DVec3::new(0.0, -1.0, 0.0), "lower cap normal");
    let upper_normal = submesh.face_normal(9).ok_or("upper cap has no normal")?;
    assert_vec(upper_normal, DVec3::new(0.0, 1.0, 0.0), "upper cap normal");
    Ok(())
}

#[test]
fn cylinder_cone_pyramid_and_radius_variants() -> TestResult {
    // Cone: apex at the top (upper radius 0) disables the upper cap.
    let cone = must_parse("CreateMeshBuilder\nCylinder,4,0,2,3\n");
    let submesh = only_submesh(&cone);
    assert_eq!(submesh.vertices.len(), 8);
    assert_eq!(submesh.faces.len(), 5, "4 side quads + lower cap only");
    assert_eq!(submesh.faces[4].indices, vec![1, 3, 5, 7]);
    let lower_cap = submesh.face_normal(4).ok_or("cone cap has no normal")?;
    assert_vec(
        lower_cap,
        DVec3::new(0.0, -1.0, 0.0),
        "cone lower cap normal",
    );
    // Apex ring vertices sit at (0, +1.5, 0) with their outward cone normals.
    let norm = (3.0_f64 * 3.0 + 2.0 * 2.0).sqrt();
    for index in [0_usize, 2, 4, 6] {
        assert_vec(
            submesh.vertices[index].position,
            DVec3::new(0.0, 1.5, 0.0),
            &format!("cone apex vertex {index}"),
        );
    }
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(3.0 / norm, 2.0 / norm, 0.0),
        "cone outward normal at angle 0",
    );
    assert_unit(submesh.vertices[0].normal, "cone normal");
    let side0 = submesh.face_normal(0).ok_or("cone side has no normal")?;
    assert!(
        side0.x > 0.0 && side0.y > 0.0,
        "cone side normal tilts outwards/up: {side0:?}"
    );
    assert_unit(side0, "cone side normal");

    // Inverted cone: wide at the top, apex at the bottom; only the upper cap.
    let inverted = must_parse("CreateMeshBuilder\nCylinder,4,2,0,3\n");
    let submesh = only_submesh(&inverted);
    assert_eq!(submesh.vertices.len(), 8);
    assert_eq!(submesh.faces.len(), 5);
    assert_eq!(submesh.faces[4].indices, vec![6, 4, 2, 0]);
    let upper_cap = submesh
        .face_normal(4)
        .ok_or("inverted cone cap has no normal")?;
    assert_vec(
        upper_cap,
        DVec3::new(0.0, 1.0, 0.0),
        "inverted cone upper cap normal",
    );
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(3.0 / norm, -2.0 / norm, 0.0),
        "inverted cone outward normal at angle 0",
    );

    // Negative radii disable both caps but still use the absolute radii.
    let tube = must_parse("CreateMeshBuilder\nCylinder,4,-2,-2,4\n");
    let submesh = only_submesh(&tube);
    assert_eq!(submesh.vertices.len(), 8);
    assert_eq!(submesh.faces.len(), 4, "negative radii -> no caps");
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(2.0, 2.0, 0.0),
        "negative-radius upper vertex",
    );
    assert_vec(
        submesh.vertices[1].position,
        DVec3::new(2.0, -2.0, 0.0),
        "negative-radius lower vertex",
    );
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(1.0, 0.0, 0.0),
        "negative-radius normal",
    );
    assert_unit(submesh.vertices[0].normal, "negative-radius normal length");
    Ok(())
}

#[test]
fn cylinder_two_face_variant_omits_invalid_two_vertex_caps() -> TestResult {
    // Real legacy assets contain `Cylinder 2, ...`. Its caps would only have
    // two vertices, which cannot form a valid face, so only the side quads are
    // emitted; the mesh still validates and keeps its 2n vertices.
    let mesh = must_parse("CreateMeshBuilder\nCylinder,2,1,1,2\n");
    let submesh = only_submesh(&mesh);
    assert_eq!(submesh.vertices.len(), 4);
    assert_eq!(submesh.faces.len(), 2, "two side quads, no degenerate caps");
    assert_eq!(submesh.faces[0].indices, vec![2, 3, 1, 0]);
    assert_eq!(submesh.faces[1].indices, vec![0, 1, 3, 2]);
    assert_eq!(submesh.triangle_count(), 4);
    assert!(mesh.validate().is_ok());
    for face in &submesh.faces {
        assert!(
            face.indices.len() >= 3,
            "every emitted face is a valid polygon"
        );
    }
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(1.0, 1.0, 0.0),
        "n=2 v0",
    );
    assert_vec(
        submesh.vertices[2].position,
        DVec3::new(-1.0, 1.0, 0.0),
        "n=2 v2",
    );
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(1.0, 0.0, 0.0),
        "n=2 v0 normal",
    );
    assert_vec(
        submesh.vertices[2].normal,
        DVec3::new(-1.0, 0.0, 0.0),
        "n=2 v2 normal",
    );
    Ok(())
}

#[test]
fn cylinder_negative_height_flips_normals_and_orientation() -> TestResult {
    let positive = only_submesh(&must_parse("CreateMeshBuilder\nCylinder,4,1,1,4\n")).clone();
    let negative = only_submesh(&must_parse("CreateMeshBuilder\nCylinder,4,1,1,-4\n")).clone();
    assert_eq!(positive.vertices.len(), negative.vertices.len());
    assert_eq!(positive.faces.len(), negative.faces.len());
    assert_eq!(positive.faces.len(), 6, "4 quads + 2 caps");

    for (index, (pos_vertex, neg_vertex)) in positive
        .vertices
        .iter()
        .zip(negative.vertices.iter())
        .enumerate()
    {
        let expected_position = DVec3::new(
            pos_vertex.position.x,
            -pos_vertex.position.y,
            pos_vertex.position.z,
        );
        assert_vec(
            neg_vertex.position,
            expected_position,
            &format!("negative-height vertex {index} position"),
        );
        assert_vec(
            neg_vertex.normal,
            -pos_vertex.normal,
            &format!("negative-height vertex {index} normal"),
        );
    }
    // Vertex 0 of the positive cylinder is the upper ring at (1, 2, 0) with an
    // outward (+X) normal; with negative height it moves below with -X normal.
    assert_vec(
        positive.vertices[0].position,
        DVec3::new(1.0, 2.0, 0.0),
        "positive v0 position",
    );
    assert_vec(
        positive.vertices[0].normal,
        DVec3::new(1.0, 0.0, 0.0),
        "positive v0 normal",
    );
    assert_vec(
        negative.vertices[0].position,
        DVec3::new(1.0, -2.0, 0.0),
        "negative v0 position",
    );
    assert_vec(
        negative.vertices[0].normal,
        DVec3::new(-1.0, 0.0, 0.0),
        "negative v0 normal",
    );

    // Side faces keep the same index order, but their algebraic normal is
    // flipped; caps keep their own axis normal because the ring order is not
    // changed by a negative height (openBVE's official behaviour).
    for index in 0..4 {
        assert_eq!(positive.faces[index].indices, negative.faces[index].indices);
        let pos_normal = positive
            .face_normal(index)
            .ok_or("missing positive side normal")?;
        let neg_normal = negative
            .face_normal(index)
            .ok_or("missing negative side normal")?;
        assert_vec(
            neg_normal,
            -pos_normal,
            &format!("negative-height side {index} normal"),
        );
    }
    let pos_cap = positive
        .face_normal(4)
        .ok_or("missing positive cap normal")?;
    let neg_cap = negative
        .face_normal(4)
        .ok_or("missing negative cap normal")?;
    assert_vec(
        pos_cap,
        DVec3::new(0.0, -1.0, 0.0),
        "positive lower cap normal",
    );
    assert_vec(
        neg_cap,
        DVec3::new(0.0, -1.0, 0.0),
        "negative lower cap normal",
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Transforms
// ---------------------------------------------------------------------------

#[test]
fn rotate_quarter_turns_apply_to_positions_and_normals() -> TestResult {
    let mesh = must_parse(
        r#"CreateMeshBuilder
AddVertex,1,0,0,0,1,0
AddVertex,0,1,0,1,0,0
AddVertex,0,0,1,0,0,1
AddFace,0,1,2
Rotate,0,0,1,90
"#,
    );
    let submesh = only_submesh(&mesh);
    // +90 degrees around +Z maps +X -> +Y and +Y -> -X.
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(0.0, 1.0, 0.0),
        "Z-rot v0 position",
    );
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(-1.0, 0.0, 0.0),
        "Z-rot v0 normal",
    );
    assert_vec(
        submesh.vertices[1].position,
        DVec3::new(-1.0, 0.0, 0.0),
        "Z-rot v1 position",
    );
    assert_vec(
        submesh.vertices[1].normal,
        DVec3::new(0.0, 1.0, 0.0),
        "Z-rot v1 normal",
    );
    assert_vec(
        submesh.vertices[2].position,
        DVec3::new(0.0, 0.0, 1.0),
        "Z-rot v2 position",
    );
    assert_vec(
        submesh.vertices[2].normal,
        DVec3::new(0.0, 0.0, 1.0),
        "Z-rot v2 normal",
    );

    // +90 degrees around +X maps +Y -> +Z and +Z -> -Y.
    let mesh = must_parse(
        r#"CreateMeshBuilder
AddVertex,0,1,0,0,0,1
AddVertex,0,0,1,0,1,0
AddVertex,1,0,0
AddFace,0,1,2
Rotate,1,0,0,90
"#,
    );
    let submesh = only_submesh(&mesh);
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(0.0, 0.0, 1.0),
        "X-rot v0 position",
    );
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(0.0, -1.0, 0.0),
        "X-rot v0 normal",
    );
    assert_vec(
        submesh.vertices[1].position,
        DVec3::new(0.0, -1.0, 0.0),
        "X-rot v1 position",
    );
    assert_vec(
        submesh.vertices[1].normal,
        DVec3::new(0.0, 0.0, 1.0),
        "X-rot v1 normal",
    );
    assert_vec(
        submesh.vertices[2].position,
        DVec3::new(1.0, 0.0, 0.0),
        "X-rot v2 position",
    );

    // A zero axis defaults to (1, 0, 0), and a non-unit axis is normalised.
    let zero_axis = must_parse(
        "CreateMeshBuilder\nAddVertex,0,1,0,0,0,1\nAddVertex,1,0,0\nAddVertex,0,0,1\nAddFace,0,1,2\nRotate,0,0,0,90\n",
    );
    let submesh = only_submesh(&zero_axis);
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(0.0, 0.0, 1.0),
        "zero-axis v0 position",
    );
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(0.0, -1.0, 0.0),
        "zero-axis v0 normal",
    );

    let scaled_axis = must_parse(
        "CreateMeshBuilder\nAddVertex,1,0,0,0,1,0\nAddVertex,0,1,0\nAddVertex,0,0,1\nAddFace,0,1,2\nRotate,0,0,3,90\n",
    );
    let submesh = only_submesh(&scaled_axis);
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(0.0, 1.0, 0.0),
        "scaled-axis v0 position",
    );
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(-1.0, 0.0, 0.0),
        "scaled-axis v0 normal",
    );

    // A zero angle leaves geometry completely unchanged.
    let noop = must_parse(
        "CreateMeshBuilder\nAddVertex,1,2,3,0,0,1\nAddVertex,0,1,0\nAddVertex,0,0,1\nAddFace,0,1,2\nRotate,1,2,3,0\n",
    );
    let submesh = only_submesh(&noop);
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(1.0, 2.0, 3.0),
        "zero-angle v0 position",
    );
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(0.0, 0.0, 1.0),
        "zero-angle v0 normal",
    );
    Ok(())
}

#[test]
fn translate_only_affects_existing_vertices_and_translate_all_across_builders() -> TestResult {
    // Translate only moves vertices that already exist and leaves normals alone.
    let mesh = must_parse(
        r#"CreateMeshBuilder
AddVertex,0,0,0,0,0,1
Translate,1,0,0
AddVertex,0,0,0
AddVertex,0,1,0
AddFace,0,1,2
"#,
    );
    let submesh = only_submesh(&mesh);
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(1.0, 0.0, 0.0),
        "existing vertex moved",
    );
    assert_vec(
        submesh.vertices[1].position,
        DVec3::new(0.0, 0.0, 0.0),
        "later vertex untouched",
    );
    assert_vec(
        submesh.vertices[2].position,
        DVec3::new(0.0, 1.0, 0.0),
        "later vertex untouched",
    );
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(0.0, 0.0, 1.0),
        "translation leaves normals",
    );

    // TranslateAll moves all previous submeshes and the current builder, then a
    // plain Translate moves only the current builder.
    let mesh = must_parse(
        r#"CreateMeshBuilder
AddVertex,0,0,0,0,0,1
AddVertex,1,0,0
AddVertex,0,1,0
AddFace,0,1,2
CreateMeshBuilder
AddVertex,0,0,0,0,0,1
AddVertex,1,0,0
AddVertex,0,1,0
AddFace,0,1,2
TranslateAll,0,5,0
Translate,1,0,0
"#,
    );
    assert_eq!(mesh.submeshes.len(), 2);
    let first = &mesh.submeshes[0];
    assert_vec(
        first.vertices[0].position,
        DVec3::new(0.0, 5.0, 0.0),
        "first builder v0",
    );
    assert_vec(
        first.vertices[1].position,
        DVec3::new(1.0, 5.0, 0.0),
        "first builder v1",
    );
    assert_vec(
        first.vertices[2].position,
        DVec3::new(0.0, 6.0, 0.0),
        "first builder v2",
    );
    assert_vec(
        first.vertices[0].normal,
        DVec3::new(0.0, 0.0, 1.0),
        "translate-all normal",
    );
    let second = &mesh.submeshes[1];
    assert_vec(
        second.vertices[0].position,
        DVec3::new(1.0, 5.0, 0.0),
        "second builder v0",
    );
    assert_vec(
        second.vertices[1].position,
        DVec3::new(2.0, 5.0, 0.0),
        "second builder v1",
    );
    assert_vec(
        second.vertices[2].position,
        DVec3::new(1.0, 6.0, 0.0),
        "second builder v2",
    );
    assert_vec(
        second.vertices[0].normal,
        DVec3::new(0.0, 0.0, 1.0),
        "second builder normal",
    );
    Ok(())
}

#[test]
fn scale_uses_inverse_transpose_normals_and_flips_winding_on_negative_determinant() -> TestResult {
    // Non-uniform scale: normals are transformed by the inverse transpose and
    // renormalised (n = normalize(n.x/x, n.y/y, n.z/z)).
    let mesh = must_parse(
        r#"CreateMeshBuilder
AddVertex,1,2,3,1,1,1
AddVertex,2,2,3
AddVertex,1,3,3
AddFace,0,1,2
Scale,2,4,8
"#,
    );
    let submesh = only_submesh(&mesh);
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(2.0, 8.0, 24.0),
        "scaled v0 position",
    );
    assert_vec(
        submesh.vertices[1].position,
        DVec3::new(4.0, 8.0, 24.0),
        "scaled v1 position",
    );
    assert_eq!(
        submesh.faces[0].indices,
        vec![0, 1, 2],
        "positive determinant keeps winding"
    );
    let expected = DVec3::new(4.0, 2.0, 1.0).normalize();
    assert_vec(submesh.vertices[0].normal, expected, "scaled v0 normal");
    assert_unit(submesh.vertices[0].normal, "scaled v0 normal length");

    // Negative determinant reverses every face's winding.
    let base = "CreateMeshBuilder\nAddVertex,1,0,0,1,0,0\nAddVertex,0,1,0,0,1,0\nAddVertex,0,0,1,0,0,1\nAddFace,0,1,2\n";
    let flipped = must_parse(&format!("{base}Scale,-1,1,1\n"));
    let submesh = only_submesh(&flipped);
    assert_eq!(
        submesh.faces[0].indices,
        vec![2, 1, 0],
        "negative determinant reverses winding"
    );
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(-1.0, 0.0, 0.0),
        "flipped v0 position",
    );
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(-1.0, 0.0, 0.0),
        "flipped v0 normal",
    );
    assert_vec(
        submesh.vertices[1].normal,
        DVec3::new(0.0, 1.0, 0.0),
        "flipped v1 normal",
    );
    assert_vec(
        submesh.vertices[2].normal,
        DVec3::new(0.0, 0.0, 1.0),
        "flipped v2 normal",
    );

    // Two negative axes make a positive determinant: no winding change.
    let double_flip = must_parse(&format!("{base}Scale,-1,-1,1\n"));
    let submesh = only_submesh(&double_flip);
    assert_eq!(
        submesh.faces[0].indices,
        vec![0, 1, 2],
        "two flips keep winding"
    );
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(-1.0, 0.0, 0.0),
        "double-flip v0 position",
    );
    assert_vec(
        submesh.vertices[1].position,
        DVec3::new(0.0, -1.0, 0.0),
        "double-flip v1 position",
    );
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(-1.0, 0.0, 0.0),
        "double-flip v0 normal",
    );
    assert_vec(
        submesh.vertices[1].normal,
        DVec3::new(0.0, -1.0, 0.0),
        "double-flip v1 normal",
    );
    Ok(())
}

#[test]
fn shear_uses_official_displacement_and_normal_update() -> TestResult {
    let mesh = must_parse(
        r#"CreateMeshBuilder
AddVertex,0,2,0,1,1,0
AddVertex,1,0,0,0,1,0
AddVertex,0,0,1,0,0,1
AddFace,0,1,2
Shear,0,1,0,1,0,0,1
"#,
    );
    let submesh = only_submesh(&mesh);
    // p += s * (ratio * dot(d, p)) with d=(0,1,0), s=(1,0,0), ratio=1.
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(2.0, 2.0, 0.0),
        "sheared v0 position",
    );
    assert_vec(
        submesh.vertices[1].position,
        DVec3::new(1.0, 0.0, 0.0),
        "unsheared v1 position",
    );
    assert_vec(
        submesh.vertices[2].position,
        DVec3::new(0.0, 0.0, 1.0),
        "unsheared v2 position",
    );
    // n = normalize(n - d * (ratio * dot(s, n))).
    // v0 normal (1,1,0)/sqrt2 -> (1,1,0) - (0,1,0) = (1,0,0).
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(1.0, 0.0, 0.0),
        "sheared v0 normal",
    );
    assert_vec(
        submesh.vertices[1].normal,
        DVec3::new(0.0, 1.0, 0.0),
        "unsheared v1 normal",
    );
    assert_vec(
        submesh.vertices[2].normal,
        DVec3::new(0.0, 0.0, 1.0),
        "unsheared v2 normal",
    );
    assert_unit(submesh.vertices[0].normal, "sheared normal length");
    assert_eq!(
        submesh.faces[0].indices,
        vec![0, 1, 2],
        "shear keeps winding"
    );

    // A zero ratio is a no-op.
    let noop = must_parse(
        "CreateMeshBuilder\nAddVertex,0,2,0,0,1,0\nAddVertex,1,0,0\nAddVertex,0,0,1\nAddFace,0,1,2\nShear,0,1,0,1,0,0,0\n",
    );
    let submesh = only_submesh(&noop);
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(0.0, 2.0, 0.0),
        "zero-ratio shear position",
    );
    Ok(())
}

fn mirrored(transform: &str) -> Mesh {
    must_parse(&format!(
        "CreateMeshBuilder\nAddVertex,1,2,0,1,1,1\nAddVertex,0,1,0,0,1,0\nAddVertex,0,0,1,0,0,1\nAddFace,0,1,2\n{transform}\n"
    ))
}

#[test]
fn mirror_negates_axes_and_reverses_winding_for_odd_position_flips() -> TestResult {
    let one_third = 1.0 / 3.0_f64.sqrt();

    // One position axis and the matching normal axis: winding reverses.
    let mesh = mirrored("Mirror,1,0,0");
    let submesh = only_submesh(&mesh);
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(-1.0, 2.0, 0.0),
        "mirror-X v0 position",
    );
    assert_vec(
        submesh.vertices[1].position,
        DVec3::new(0.0, 1.0, 0.0),
        "mirror-X v1 position",
    );
    assert_vec(
        submesh.vertices[2].position,
        DVec3::new(0.0, 0.0, 1.0),
        "mirror-X v2 position",
    );
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(-one_third, one_third, one_third),
        "mirror-X v0 normal",
    );
    assert_vec(
        submesh.vertices[1].normal,
        DVec3::new(0.0, 1.0, 0.0),
        "mirror-X v1 normal",
    );
    assert_vec(
        submesh.vertices[2].normal,
        DVec3::new(0.0, 0.0, 1.0),
        "mirror-X v2 normal",
    );
    assert_eq!(
        submesh.faces[0].indices,
        vec![2, 1, 0],
        "odd flip reverses winding"
    );

    // Two position axes: even number of flips, winding stays.
    let mesh = mirrored("Mirror,1,1,0");
    let submesh = only_submesh(&mesh);
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(-1.0, -2.0, 0.0),
        "mirror-XY v0 position",
    );
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(-one_third, -one_third, one_third),
        "mirror-XY v0 normal",
    );
    assert_eq!(
        submesh.faces[0].indices,
        vec![0, 1, 2],
        "even flips keep winding"
    );

    // Position Z flipped but normals explicitly left alone: winding reverses,
    // normals do not.
    let mesh = mirrored("Mirror,0,0,1,0,0,0");
    let submesh = only_submesh(&mesh);
    assert_vec(
        submesh.vertices[2].position,
        DVec3::new(0.0, 0.0, -1.0),
        "mirror-Z v2 position",
    );
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(one_third, one_third, one_third),
        "mirror-Z unmirrored normal",
    );
    assert_eq!(
        submesh.faces[0].indices,
        vec![2, 1, 0],
        "position flip reverses winding"
    );

    // Position X flipped, normals Z flipped: winding reverses, normal X stays
    // and normal Z is negated (openBVE's ApplyMirror has a Z-normal typo this
    // implementation deliberately fixes).
    let mesh = mirrored("Mirror,1,0,0,0,0,1");
    let submesh = only_submesh(&mesh);
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(-1.0, 2.0, 0.0),
        "mirror-X/Z v0 position",
    );
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(one_third, one_third, -one_third),
        "mirror-X/Z v0 normal",
    );
    assert_eq!(
        submesh.faces[0].indices,
        vec![2, 1, 0],
        "X position flip reverses winding"
    );

    // Only normals flipped: winding depends on position flips only.
    let mesh = mirrored("Mirror,0,0,0,0,0,1");
    let submesh = only_submesh(&mesh);
    assert_vec(
        submesh.vertices[2].position,
        DVec3::new(0.0, 0.0, 1.0),
        "normal-only v2 position",
    );
    assert_vec(
        submesh.vertices[0].normal,
        DVec3::new(one_third, one_third, -one_third),
        "normal-only v0 normal",
    );
    assert_eq!(
        submesh.faces[0].indices,
        vec![0, 1, 2],
        "normal-only keeps winding"
    );

    // All-zero flags are a no-op.
    let mesh = mirrored("Mirror,0,0,0");
    let submesh = only_submesh(&mesh);
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(1.0, 2.0, 0.0),
        "no-op mirror v0 position",
    );
    assert_eq!(
        submesh.faces[0].indices,
        vec![0, 1, 2],
        "no-op mirror keeps winding"
    );
    Ok(())
}

#[test]
fn all_transform_variants_also_affect_previously_flushed_submeshes() -> TestResult {
    // RotateAll then ScaleAll across two builders.
    let mesh = must_parse(
        r#"CreateMeshBuilder
AddVertex,1,0,0,0,1,0
AddVertex,2,0,0,0,1,0
AddVertex,1,1,0,0,1,0
AddFace,0,1,2
CreateMeshBuilder
AddVertex,3,0,0,0,1,0
AddVertex,4,0,0,0,1,0
AddVertex,3,1,0,0,1,0
AddFace,0,1,2
RotateAll,0,0,1,90
ScaleAll,2,2,2
"#,
    );
    assert_eq!(mesh.submeshes.len(), 2);
    let expected_positions = [
        [
            DVec3::new(0.0, 2.0, 0.0),
            DVec3::new(0.0, 4.0, 0.0),
            DVec3::new(-2.0, 2.0, 0.0),
        ],
        [
            DVec3::new(0.0, 6.0, 0.0),
            DVec3::new(0.0, 8.0, 0.0),
            DVec3::new(-2.0, 6.0, 0.0),
        ],
    ];
    for (submesh_index, submesh) in mesh.submeshes.iter().enumerate() {
        for (vertex_index, vertex) in submesh.vertices.iter().enumerate() {
            assert_vec(
                vertex.position,
                expected_positions[submesh_index][vertex_index],
                &format!("all-transform submesh {submesh_index} vertex {vertex_index} position"),
            );
            assert_vec(
                vertex.normal,
                DVec3::new(-1.0, 0.0, 0.0),
                &format!("all-transform submesh {submesh_index} vertex {vertex_index} normal"),
            );
        }
        assert_eq!(submesh.faces[0].indices, vec![0, 1, 2]);
    }

    // ShearAll across two builders.
    let mesh = must_parse(
        r#"CreateMeshBuilder
AddVertex,0,2,0,1,1,0
AddVertex,1,0,0
AddVertex,0,0,1
AddFace,0,1,2
CreateMeshBuilder
AddVertex,0,3,0,1,1,0
AddVertex,1,0,0
AddVertex,0,0,1
AddFace,0,1,2
ShearAll,0,1,0,1,0,0,1
"#,
    );
    assert_vec(
        mesh.submeshes[0].vertices[0].position,
        DVec3::new(2.0, 2.0, 0.0),
        "shear-all first",
    );
    assert_vec(
        mesh.submeshes[1].vertices[0].position,
        DVec3::new(3.0, 3.0, 0.0),
        "shear-all second",
    );
    assert_vec(
        mesh.submeshes[0].vertices[0].normal,
        DVec3::new(1.0, 0.0, 0.0),
        "shear-all first normal",
    );
    assert_vec(
        mesh.submeshes[1].vertices[0].normal,
        DVec3::new(1.0, 0.0, 0.0),
        "shear-all second normal",
    );

    // MirrorAll across two builders reverses winding in both.
    let mesh = must_parse(
        r#"CreateMeshBuilder
AddVertex,1,2,3,1,0,0
AddVertex,1,0,0
AddVertex,0,1,0
AddFace,0,1,2
CreateMeshBuilder
AddVertex,4,2,3,1,0,0
AddVertex,1,0,0
AddVertex,0,1,0
AddFace,0,1,2
MirrorAll,1,0,0
"#,
    );
    for (submesh_index, submesh) in mesh.submeshes.iter().enumerate() {
        let x = if submesh_index == 0 { -1.0 } else { -4.0 };
        assert_vec(
            submesh.vertices[0].position,
            DVec3::new(x, 2.0, 3.0),
            "mirror-all v0 position",
        );
        assert_vec(
            submesh.vertices[0].normal,
            DVec3::new(-1.0, 0.0, 0.0),
            "mirror-all v0 normal",
        );
        assert_eq!(
            submesh.faces[0].indices,
            vec![2, 1, 0],
            "mirror-all reverses winding"
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// GenerateNormals
// ---------------------------------------------------------------------------

#[test]
fn generate_normals_flat_quad_is_unit_and_outward() -> TestResult {
    let mesh = must_parse(
        r#"CreateMeshBuilder
AddVertex,0,0,0
AddVertex,1,0,0
AddVertex,1,1,0
AddVertex,0,1,0
AddFace,0,1,2,3
GenerateNormals,
"#,
    );
    let submesh = only_submesh(&mesh);
    for (index, vertex) in submesh.vertices.iter().enumerate() {
        assert_unit(vertex.normal, &format!("flat quad vertex {index} normal"));
        assert_vec(
            vertex.normal,
            DVec3::new(0.0, 0.0, 1.0),
            &format!("flat quad vertex {index} normal direction"),
        );
    }
    let geometric = submesh.face_normal(0).ok_or("quad has no normal")?;
    assert_vec(
        geometric,
        DVec3::new(0.0, 0.0, 1.0),
        "quad geometric normal",
    );
    Ok(())
}

#[test]
fn generate_normals_is_area_weighted_and_ignores_unreferenced_vertices() -> TestResult {
    // Face A: area 2, Newell vector (0,0,4). Face B: area 0.5, Newell vector
    // (-1,0,0). They share vertex 0, so its area-weighted normal is
    // normalize((-1,0,4)); the other vertices keep their face's normal.
    let mesh = must_parse(
        r#"CreateMeshBuilder
AddVertex,0,0,0
AddVertex,2,0,0
AddVertex,0,2,0
AddVertex,0,0,1
AddVertex,0,1,0
AddVertex,5,5,5
AddFace,0,1,2
AddFace,0,3,4
GenerateNormals
"#,
    );
    let submesh = only_submesh(&mesh);
    let shared = DVec3::new(-1.0, 0.0, 4.0).normalize();
    assert_vec(
        submesh.vertices[0].normal,
        shared,
        "shared area-weighted normal",
    );
    for index in [1_usize, 2] {
        assert_vec(
            submesh.vertices[index].normal,
            DVec3::new(0.0, 0.0, 1.0),
            &format!("face A vertex {index} normal"),
        );
    }
    for index in [3_usize, 4] {
        assert_vec(
            submesh.vertices[index].normal,
            DVec3::new(-1.0, 0.0, 0.0),
            &format!("face B vertex {index} normal"),
        );
    }
    // Vertex 5 is not referenced by any face, so it has no generated normal
    // and is dropped from the local submesh vertex list.
    assert_eq!(submesh.vertices.len(), 5);
    for (index, vertex) in submesh.vertices.iter().enumerate() {
        assert_unit(vertex.normal, &format!("weighted vertex {index} normal"));
    }
    Ok(())
}

#[test]
fn generate_normals_covers_all_material_batches() -> TestResult {
    let mesh = must_parse(
        r#"CreateMeshBuilder
AddVertex,0,0,0
AddVertex,1,0,0
AddVertex,1,1,0
AddVertex,0,1,0
AddFace,0,1,2,3
SetColor,200,100,50
AddVertex,0.5,0,0
AddVertex,0.5,0.5,0
AddFace,0,4,5
GenerateNormals
"#,
    );
    assert_eq!(mesh.submeshes.len(), 2);
    // The first batch's four vertices are all unit and point +Z.
    for vertex in &mesh.submeshes[0].vertices {
        assert_unit(vertex.normal, "first batch normal");
        assert_vec(
            vertex.normal,
            DVec3::new(0.0, 0.0, 1.0),
            "first batch normal direction",
        );
    }
    // The second batch's face uses builder vertices 0, 4, 5: vertex 0 is shared
    // with the first face and receives both face contributions (both faces are
    // in the XY plane facing +Z).
    for vertex in &mesh.submeshes[1].vertices {
        assert_unit(vertex.normal, "second batch normal");
        assert_vec(
            vertex.normal,
            DVec3::new(0.0, 0.0, 1.0),
            "second batch normal direction",
        );
    }
    let shared = mesh.submeshes[1].vertices[0].normal;
    assert_vec(
        shared,
        DVec3::new(0.0, 0.0, 1.0),
        "shared normal across batches",
    );
    Ok(())
}

#[test]
fn real_style_across_object_applies_normals_colour_and_all_transforms() -> TestResult {
    // Modelled on real routes (drl_n/beacon/across_01.csv): GenerateNormals
    // before SetColor, colour command after the faces, then RotateAll and
    // TranslateAll at the end.
    let mesh = must_parse(
        r#"CreateMeshBuilder,
AddVertex,-2.2,-0.1,-0.5,
AddVertex,-2.2,-0.1,0.5,
AddVertex,2.2,-0.1,0.5,
AddVertex,2.2,-0.1,-0.5,
AddVertex,-2.2,-0.1,-0.5,
AddVertex,2.2,-0.1,-0.5,
AddVertex,2.2,-0.3,-0.5,
AddVertex,-2.2,-0.3,-0.5,
AddFace2,0,1,2,3,
AddFace2,4,5,6,7,
GenerateNormals,
LoadTexture,concrete1.bmp,
SetTextureCoordinates,0,0,1,
SetTextureCoordinates,1,1,1,
SetTextureCoordinates,2,1,0,
SetTextureCoordinates,3,0,0,
SetTextureCoordinates,4,0,0,
SetTextureCoordinates,5,0,1,
SetTextureCoordinates,6,1,1,
SetTextureCoordinates,7,1,0,
SetColor,125,125,125,
RotateAll,1,0,0,180,
TranslateAll,0,-0.4,0
"#,
    );
    let submesh = only_submesh(&mesh);
    assert_eq!(submesh.vertices.len(), 8);
    assert_eq!(submesh.faces.len(), 2);
    assert!(submesh.faces.iter().all(|face| face.double_sided));
    assert_eq!(submesh.provenance.material_index, 0);
    assert_eq!(submesh.material.color, [125, 125, 125, 255]);
    assert_eq!(
        submesh.material.daytime_texture.as_deref(),
        Some("concrete1.bmp")
    );

    // GenerateNormals ran before the colour command but over both faces.
    let expected_normals = [
        DVec3::new(0.0, -1.0, 0.0),
        DVec3::new(0.0, -1.0, 0.0),
        DVec3::new(0.0, -1.0, 0.0),
        DVec3::new(0.0, -1.0, 0.0),
        DVec3::new(0.0, 0.0, 1.0),
        DVec3::new(0.0, 0.0, 1.0),
        DVec3::new(0.0, 0.0, 1.0),
        DVec3::new(0.0, 0.0, 1.0),
    ];
    for (index, expected) in expected_normals.iter().enumerate() {
        assert_unit(
            submesh.vertices[index].normal,
            &format!("across vertex {index} normal"),
        );
        assert_vec(
            submesh.vertices[index].normal,
            *expected,
            &format!("across vertex {index} normal direction"),
        );
    }

    // Positions: original (-2.2, -0.1, -0.5) -> Rotate X 180 -> (-2.2, 0.1, 0.5)
    // -> TranslateAll (0, -0.4, 0) -> (-2.2, -0.3, 0.5).
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(-2.2, -0.3, 0.5),
        "across transformed v0 position",
    );
    assert_vec(
        submesh.vertices[1].position,
        DVec3::new(-2.2, -0.3, -0.5),
        "across transformed v1 position",
    );
    assert_vec(
        submesh.vertices[4].position,
        DVec3::new(-2.2, -0.3, 0.5),
        "across transformed v4 position",
    );
    assert_eq!(submesh.vertices[0].uv, DVec2::new(0.0, 1.0));
    assert_eq!(submesh.vertices[1].uv, DVec2::new(1.0, 1.0));
    assert_eq!(submesh.vertices[2].uv, DVec2::new(1.0, 0.0));
    assert_eq!(submesh.vertices[3].uv, DVec2::new(0.0, 0.0));
    assert_eq!(submesh.vertices[4].uv, DVec2::new(0.0, 0.0));
    assert_eq!(submesh.vertices[5].uv, DVec2::new(0.0, 1.0));
    assert_eq!(submesh.vertices[6].uv, DVec2::new(1.0, 1.0));
    assert_eq!(submesh.vertices[7].uv, DVec2::new(1.0, 0.0));

    let top_face = submesh
        .face_normal(0)
        .ok_or("first across face has no normal")?;
    assert_vec(
        top_face,
        DVec3::new(0.0, -1.0, 0.0),
        "rotated top face normal",
    );
    let end_face = submesh
        .face_normal(1)
        .ok_or("second across face has no normal")?;
    assert_vec(
        end_face,
        DVec3::new(0.0, 0.0, 1.0),
        "rotated end face normal",
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// CSV / B3D round trips
// ---------------------------------------------------------------------------

fn roundtrip_fixture() -> Mesh {
    must_parse(
        r#"; round-trip fixture
CreateMeshBuilder
AddVertex,-2,0,-1,0,0,-1
AddVertex,2,0,-1,0,0,-1
AddVertex,2,0,1,0,0,-1
AddVertex,-2,0,1,0,0,-1
AddFace2,0,1,2,3
LoadTexture,floor.png,floor_night.png
SetTextureCoordinates,0,0,0
SetTextureCoordinates,1,1,0
SetTextureCoordinates,2,1,1
SetTextureCoordinates,3,0,1
SetDecalTransparentColor,1,2,3
SetBlendMode,Additive,15,DivideExponent2
SetColor,100,110,120,130
SetEmissiveColor,5,6,7
CreateMeshBuilder
AddVertex,0,1,0
AddVertex,1,1,0
AddVertex,0,2,0
AddFace,0,1,2
LoadTexture,,sign_night.png
GenerateNormals
CreateMeshBuilder
AddVertex,5,5,5
AddVertex,6,5,5
AddVertex,5,6,5
AddFace,0,1,2
"#,
    )
}

fn assert_written_provenance(
    mesh: &Mesh,
    format: MeshSourceFormat,
    path: &Path,
    line_count: usize,
) {
    let mut previous_last = 0_usize;
    for (index, submesh) in mesh.submeshes.iter().enumerate() {
        let provenance = &submesh.provenance;
        assert_eq!(provenance.builder_index, index, "sequential builder index");
        assert_eq!(
            provenance.material_index, 0,
            "writer emits one material batch per builder"
        );
        assert_eq!(provenance.source_format, format);
        assert_eq!(provenance.source_path.as_deref(), Some(path));
        assert!(provenance.first_line >= 1, "first_line is one-based");
        assert!(
            provenance.last_line >= provenance.first_line,
            "last_line must not precede first_line"
        );
        if index == 0 {
            assert_eq!(
                provenance.first_line, 1,
                "first emitted builder starts on line 1"
            );
        } else {
            assert_eq!(
                provenance.first_line,
                previous_last + 1,
                "emitted builders are contiguous"
            );
        }
        previous_last = provenance.last_line;
    }
    if !mesh.submeshes.is_empty() {
        assert_eq!(
            mesh.submeshes
                .last()
                .map(|submesh| submesh.provenance.last_line),
            Some(line_count),
            "last emitted builder ends on the final line"
        );
    }
}

#[test]
fn csv_round_trip_is_semantic_and_canonical() -> TestResult {
    let mesh = roundtrip_fixture();
    assert_eq!(mesh.submeshes.len(), 3);
    assert_eq!(mesh.submeshes[0].provenance.material_index, 0);
    assert_eq!(mesh.submeshes[1].provenance.material_index, 0);
    assert_eq!(mesh.submeshes[2].material, Material::default());
    assert_eq!(mesh.submeshes[1].material.daytime_texture, None);
    assert_eq!(
        mesh.submeshes[1].material.nighttime_texture.as_deref(),
        Some("sign_night.png")
    );

    let text = serialize_csv(&mesh);
    assert!(text.ends_with('\n'), "canonical CSV ends with a newline");
    assert!(text.starts_with("CreateMeshBuilder\n"));
    for expected in [
        "LoadTexture,floor.png,floor_night.png",
        "SetBlendMode,Additive,15,DivideExponent2",
        "SetDecalTransparentColor,1,2,3",
        "AddVertex,-2,0,-1,0,0,-1",
        "AddFace2,0,1,2,3",
        "SetTextureCoordinates,1,1,0",
        "SetTextureCoordinates,2,1,1",
        "SetTextureCoordinates,3,0,1",
        "SetColor,100,110,120,130",
        "SetEmissiveColor,5,6,7",
        "LoadTexture,,sign_night.png",
        "AddFace,0,1,2",
    ] {
        assert!(
            text.contains(expected),
            "CSV writer must emit `{expected}`:\n{text}"
        );
    }
    assert!(
        !text.contains("SetTextureCoordinates,0,0,0"),
        "zero UVs are omitted"
    );
    assert!(
        !text.contains("GenerateNormals"),
        "writer never emits GenerateNormals"
    );
    assert!(!text.contains("Name,"), "no non-command header comments");

    // SetColor/SetEmissiveColor must follow the faces of their builder.
    let add_face2 = text
        .lines()
        .position(|line| line.starts_with("AddFace2,"))
        .ok_or("missing AddFace2 line")?;
    let set_color = text
        .lines()
        .position(|line| line == "SetColor,100,110,120,130")
        .ok_or("missing SetColor line")?;
    let set_emissive = text
        .lines()
        .position(|line| line == "SetEmissiveColor,5,6,7")
        .ok_or("missing SetEmissiveColor line")?;
    assert!(
        add_face2 < set_color,
        "SetColor must follow the faces it colours"
    );
    assert!(
        set_color < set_emissive,
        "SetEmissiveColor follows SetColor"
    );

    let reparse_path = Path::new("roundtrip.csv");
    let reparsed = parse_csv(&text, reparse_path)?;
    assert_mesh_equiv(&mesh, &reparsed, 1e-12);
    assert_written_provenance(
        &reparsed,
        MeshSourceFormat::Csv,
        reparse_path,
        text.lines().count(),
    );

    // The second builder's normals were generated, written explicitly and
    // survive the round trip as unit +Z normals.
    for vertex in &reparsed.submeshes[1].vertices {
        assert_unit(vertex.normal, "generated normal round trip");
        assert_vec(
            vertex.normal,
            DVec3::new(0.0, 0.0, 1.0),
            "generated normal direction",
        );
    }

    let directory = tempdir()?;
    let csv_path = directory.path().join("roundtrip.csv");
    write_csv(&csv_path, &mesh)?;
    let from_disk = read_csv(&csv_path)?;
    assert_mesh_equiv(&mesh, &from_disk, 1e-12);
    assert_eq!(
        from_disk.submeshes[0].provenance.source_format,
        MeshSourceFormat::Csv
    );
    assert_eq!(
        from_disk.submeshes[0].provenance.source_path.as_deref(),
        Some(csv_path.as_path())
    );
    Ok(())
}

#[test]
fn b3d_round_trip_is_semantic_and_canonical() -> TestResult {
    let mesh = roundtrip_fixture();
    let text = serialize_b3d(&mesh);
    assert!(text.ends_with('\n'));
    assert!(text.starts_with("[MeshBuilder]\n"));
    assert!(!text.contains("CreateMeshBuilder"));
    for expected in [
        "Vertex -2, 0, -1, 0, 0, -1",
        "Face2 0, 1, 2, 3",
        "Load floor.png, floor_night.png",
        "Coordinates 1, 1, 0",
        "BlendMode Additive, 15, DivideExponent2",
        "Transparent 1, 2, 3",
        "Color 100, 110, 120, 130",
        "EmissiveColor 5, 6, 7",
        "Load , sign_night.png",
        "Face 0, 1, 2",
    ] {
        assert!(
            text.contains(expected),
            "B3D writer must emit `{expected}`:\n{text}"
        );
    }
    assert!(!text.contains("GenerateNormals"));
    assert!(!text.contains("AddVertex"));
    assert!(!text.contains("SetColor"));
    let add_face2 = text
        .lines()
        .position(|line| line.starts_with("Face2 "))
        .ok_or("missing Face2 line")?;
    let color = text
        .lines()
        .position(|line| line == "Color 100, 110, 120, 130")
        .ok_or("missing Color line")?;
    assert!(add_face2 < color, "Color must follow the faces it colours");

    let reparse_path = Path::new("roundtrip.b3d");
    let reparsed = parse_b3d(&text, reparse_path)?;
    assert_mesh_equiv(&mesh, &reparsed, 1e-12);
    assert_written_provenance(
        &reparsed,
        MeshSourceFormat::B3d,
        reparse_path,
        text.lines().count(),
    );

    let directory = tempdir()?;
    let b3d_path = directory.path().join("roundtrip.b3d");
    write_b3d(&b3d_path, &mesh)?;
    let from_disk = read_b3d(&b3d_path)?;
    assert_mesh_equiv(&mesh, &from_disk, 1e-12);
    assert_eq!(
        from_disk.submeshes[0].provenance.source_format,
        MeshSourceFormat::B3d
    );
    assert_eq!(
        from_disk.submeshes[0].provenance.source_path.as_deref(),
        Some(b3d_path.as_path())
    );
    Ok(())
}

#[test]
fn b3d_legacy_spelling_texture_section_and_transforms() -> TestResult {
    let mesh = must_parse_b3d(
        r#"; legacy B3D spelling
[Meshbuilder]
Vertex 0, 9, 5,
Vertex 4, 9, 5,
Vertex 4, 0, 5,
Vertex 0, 0, 5,
Face 0,1,2,3
[Texture]
Load tree1.bmp,
Coordinates 0, 0, 0,
Coordinates 1, 1, 0,
Coordinates 2, 1, 1,
Coordinates 3, 0, 1,
Transparent 0,0,0
Emissive 255,255,255
Blendmode Additive,2
[MeshBuilder]
Cylinder 4,-1,-1,2
Rotate 1,0,0,90
Translate 0,0,-2
Color 120, 120, 120
"#,
    );
    assert_eq!(mesh.submeshes.len(), 2);

    let first = &mesh.submeshes[0];
    assert_eq!(first.vertices.len(), 4);
    assert_eq!(first.faces.len(), 1);
    assert_eq!(first.faces[0].indices, vec![0, 1, 2, 3]);
    assert!(!first.faces[0].double_sided);
    assert_vec(
        first.vertices[0].position,
        DVec3::new(0.0, 9.0, 5.0),
        "legacy vertex 0",
    );
    assert_eq!(first.vertices[0].uv, DVec2::ZERO);
    assert_eq!(first.vertices[1].uv, DVec2::new(1.0, 0.0));
    assert_eq!(first.vertices[2].uv, DVec2::new(1.0, 1.0));
    assert_eq!(first.vertices[3].uv, DVec2::new(0.0, 1.0));
    assert_eq!(first.provenance.builder_index, 0);
    assert_eq!(first.provenance.source_format, MeshSourceFormat::B3d);
    assert_eq!(first.material.daytime_texture.as_deref(), Some("tree1.bmp"));
    assert_eq!(first.material.nighttime_texture, None);
    assert_eq!(first.material.transparent_color, Some([0, 0, 0]));
    assert_eq!(first.material.emissive_color, [255, 255, 255]);
    assert_eq!(first.material.blend_mode, BlendMode::Additive);
    assert_eq!(first.material.glow_half_distance, 2);
    assert_eq!(
        first.material.glow_attenuation,
        GlowAttenuationMode::DivideExponent4
    );
    assert_eq!(first.material.color, [255, 255, 255, 255]);

    let second = &mesh.submeshes[1];
    assert_eq!(second.provenance.builder_index, 1);
    assert_eq!(second.vertices.len(), 8);
    assert_eq!(second.faces.len(), 4, "negative radii remove both caps");
    assert_eq!(second.material.color, [120, 120, 120, 255]);
    assert_eq!(second.provenance.material_index, 0);
    // Vertex 0: (1, 1, 0) -> Rotate X +90 -> (1, 0, 1) -> Translate (0,0,-2) -> (1, 0, -1).
    assert_vec(
        second.vertices[0].position,
        DVec3::new(1.0, 0.0, -1.0),
        "legacy cylinder v0",
    );
    assert_vec(
        second.vertices[0].normal,
        DVec3::new(1.0, 0.0, 0.0),
        "legacy cylinder v0 normal",
    );
    // Vertex 2: original (0, 1, 1) with normal (0, 0, 1) -> (0, -1, -1) with normal (0, -1, 0).
    assert_vec(
        second.vertices[2].position,
        DVec3::new(0.0, -1.0, -1.0),
        "legacy cylinder v2",
    );
    assert_vec(
        second.vertices[2].normal,
        DVec3::new(0.0, -1.0, 0.0),
        "legacy cylinder v2 normal",
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Encodings
// ---------------------------------------------------------------------------

fn legacy_encoding_round_trip(
    text: &str,
    encoding: TextEncoding,
    expected_texture: &str,
) -> TestResult {
    let directory = tempdir()?;
    let source = directory.path().join("legacy.csv");
    write_text_file(&source, text, encoding)?;

    // Auto-detection on a realistic file (comment plus a non-ASCII texture path).
    let loaded = read_text_file(&source, None)?;
    assert_eq!(loaded.encoding, encoding, "auto-detected source encoding");
    let mesh = read_csv(&source)?;
    let submesh = only_submesh(&mesh);
    assert_eq!(
        submesh.material.daytime_texture.as_deref(),
        Some(expected_texture)
    );
    let explicit = read_csv_with_encoding(&source, Some(encoding))?;
    assert_mesh_equiv(&mesh, &explicit, 1e-12);

    // Saving with the original/explicit encoding writes legacy bytes, not UTF-8.
    let saved_path = directory.path().join("legacy_saved.csv");
    write_csv_with_encoding(&saved_path, &mesh, loaded.encoding)?;
    let canonical = serialize_csv(&mesh);
    let saved_bytes = std::fs::read(&saved_path)?;
    assert_eq!(
        saved_bytes,
        bve_core::encoding::encode_text(&canonical, encoding)?,
        "saved file must use the requested legacy encoding"
    );
    let decoded = read_text_file(&saved_path, Some(encoding))?;
    assert_eq!(decoded.encoding, encoding);
    assert_eq!(decoded.text, canonical);
    let reread = read_csv_with_encoding(&saved_path, Some(encoding))?;
    assert_mesh_equiv(&mesh, &reread, 1e-12);
    assert_eq!(
        only_submesh(&reread).material.daytime_texture.as_deref(),
        Some(expected_texture)
    );

    // The default writer remains UTF-8 without a BOM.
    let utf8_path = directory.path().join("utf8.csv");
    write_csv(&utf8_path, &mesh)?;
    let utf8_bytes = std::fs::read(&utf8_path)?;
    assert!(!utf8_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    assert_eq!(std::str::from_utf8(&utf8_bytes)?, canonical);
    assert_eq!(
        read_text_file(&utf8_path, None)?.encoding,
        TextEncoding::Utf8
    );
    Ok(())
}

#[test]
fn big5_csv_read_and_save_round_trip() -> TestResult {
    let text = "; 港鐵東鐵線；羅湖往尖東；香港站\nCreateMeshBuilder\nAddVertex,0,0,0\nAddVertex,1,0,0\nAddVertex,0,1,0\nAddFace,0,1,2\nLoadTexture,香港站.png\n";
    legacy_encoding_round_trip(text, TextEncoding::Big5, "香港站.png")
}

#[test]
fn shift_jis_csv_read_and_save_round_trip() -> TestResult {
    let text = "; 東海道線；東京駅から新大阪駅；ようこそ\nCreateMeshBuilder\nAddVertex,0,0,0\nAddVertex,1,0,0\nAddVertex,0,1,0\nAddFace,0,1,2\nLoadTexture,東京駅.png\n";
    legacy_encoding_round_trip(text, TextEncoding::ShiftJis, "東京駅.png")
}

// ---------------------------------------------------------------------------
// Writer: manually built meshes, limitations and validation
// ---------------------------------------------------------------------------

fn manual_mesh() -> Mesh {
    let mut textured = SubMesh::new(Some("ignored object name".to_owned()));
    textured.vertices = vec![
        Vertex::with_attributes(
            DVec3::new(1.5, -2.0, 3.25),
            DVec3::ZERO,
            DVec2::new(0.0, 0.0),
        ),
        Vertex::with_attributes(
            DVec3::new(1.5, 2.0, 3.25),
            DVec3::new(0.0, 1.0, 0.0),
            DVec2::new(0.25, 0.75),
        ),
        Vertex::with_attributes(
            DVec3::new(-1.0, 0.0, 0.5),
            DVec3::new(1.0, 0.0, 0.0),
            DVec2::new(1.0, 0.0),
        ),
        Vertex::with_attributes(
            DVec3::new(0.0, 0.0, -1.0),
            DVec3::new(0.0, 0.0, 1.0),
            DVec2::new(0.5, 0.5),
        ),
    ];
    textured.faces = vec![
        Face::quad([0, 1, 2, 3]),
        Face::double_sided_triangle([0, 2, 3]),
    ];
    textured.material = Material {
        color: [10, 20, 30, 128],
        emissive_color: [1, 2, 3],
        blend_mode: BlendMode::Additive,
        glow_half_distance: 12,
        glow_attenuation: GlowAttenuationMode::DivideExponent2,
        daytime_texture: Some("day.png".to_owned()),
        nighttime_texture: Some("night.png".to_owned()),
        transparent_color: Some([7, 8, 9]),
        emissive_texture: Some("emissive.png".to_owned()),
        opacity_texture: Some("opacity.png".to_owned()),
    };
    textured.provenance = BuilderProvenance {
        builder_index: 9,
        material_index: 4,
        source_format: MeshSourceFormat::Generated,
        source_path: None,
        first_line: 100,
        last_line: 200,
    };

    let mut plain = SubMesh::new(None);
    plain.vertices = vec![
        Vertex::new(DVec3::new(0.0, 0.0, 0.0)),
        Vertex::new(DVec3::new(1.0, 0.0, 0.0)),
        Vertex::new(DVec3::new(0.0, 1.0, 0.0)),
    ];
    plain.faces = vec![Face::triangle([0, 1, 2])];
    plain.provenance = BuilderProvenance {
        builder_index: 11,
        material_index: 2,
        source_format: MeshSourceFormat::Generated,
        source_path: None,
        first_line: 300,
        last_line: 400,
    };

    Mesh::from_submeshes(vec![textured, plain])
}

#[test]
fn manual_mesh_writer_round_trip_documents_obj_only_fields() -> TestResult {
    let mesh = manual_mesh();
    let csv = serialize_csv(&mesh);
    assert!(csv.starts_with("CreateMeshBuilder\n"));
    for expected in [
        "LoadTexture,day.png,night.png",
        "SetBlendMode,Additive,12,DivideExponent2",
        "SetDecalTransparentColor,7,8,9",
        "AddVertex,1.5,-2,3.25,0,0,0",
        "AddVertex,1.5,2,3.25,0,1,0",
        "AddFace,0,1,2,3",
        "AddFace2,0,2,3",
        "SetTextureCoordinates,1,0.25,0.75",
        "SetTextureCoordinates,2,1,0",
        "SetTextureCoordinates,3,0.5,0.5",
        "SetColor,10,20,30,128",
        "SetEmissiveColor,1,2,3",
        "AddVertex,0,0,0,0,0,0",
    ] {
        assert!(
            csv.contains(expected),
            "CSV writer must emit `{expected}`:\n{csv}"
        );
    }
    assert!(
        !csv.contains("SetTextureCoordinates,0,"),
        "zero UV is omitted"
    );
    assert!(
        !csv.contains("emissive.png"),
        "OBJ-only emissive texture cannot be written"
    );
    assert!(
        !csv.contains("opacity.png"),
        "OBJ-only opacity texture cannot be written"
    );
    assert!(
        !csv.contains("ignored object name"),
        "SubMesh names are OBJ-only"
    );
    assert!(
        !csv.contains("GenerateNormals"),
        "writer never alters authored normals"
    );

    // The second builder is plain: no material commands at all.
    let mut builders = csv.split("CreateMeshBuilder\n").skip(1);
    let _first = builders.next().ok_or("missing first builder")?;
    let second = builders.next().ok_or("missing second builder")?;
    assert!(!second.contains("SetColor"));
    assert!(!second.contains("SetEmissiveColor"));
    assert!(!second.contains("SetBlendMode"));
    assert!(!second.contains("LoadTexture"));
    assert!(second.contains("AddVertex,0,0,0,0,0,0"));
    assert!(second.contains("AddFace,0,1,2"));

    let mut expected_material = mesh.submeshes[0].material.clone();
    expected_material.emissive_texture = None;
    expected_material.opacity_texture = None;

    // CSV reparse.
    let csv_path = Path::new("manual.csv");
    let reparsed = parse_csv(&csv, csv_path)?;
    assert_eq!(reparsed.submeshes.len(), 2);
    let first = &reparsed.submeshes[0];
    assert_eq!(first.name, None);
    assert_eq!(first.material, expected_material);
    assert_eq!(first.faces, mesh.submeshes[0].faces);
    assert_eq!(first.vertices.len(), 4);
    assert_eq!(
        first.vertices[0].normal,
        DVec3::ZERO,
        "zero normal preserved"
    );
    assert_vec(
        first.vertices[1].normal,
        DVec3::new(0.0, 1.0, 0.0),
        "unit normal preserved",
    );
    assert_eq!(first.vertices[1].uv, DVec2::new(0.25, 0.75));
    assert_eq!(first.provenance.builder_index, 0);
    assert_eq!(first.provenance.material_index, 0);
    assert_eq!(first.provenance.source_format, MeshSourceFormat::Csv);
    assert_eq!(first.provenance.source_path.as_deref(), Some(csv_path));
    assert_eq!(first.provenance.first_line, 1);
    assert!(first.provenance.last_line > first.provenance.first_line);
    let second = &reparsed.submeshes[1];
    assert_eq!(second.material, Material::default());
    assert_eq!(second.faces[0].indices, vec![0, 1, 2]);
    assert!(!second.faces[0].double_sided);
    for vertex in &second.vertices {
        assert_eq!(
            vertex.normal,
            DVec3::ZERO,
            "plain batch zero normal preserved"
        );
    }
    assert_eq!(second.provenance.builder_index, 1);
    assert_eq!(second.provenance.material_index, 0);

    // B3D serialisation of the same mesh.
    let b3d = serialize_b3d(&mesh);
    assert!(b3d.starts_with("[MeshBuilder]\n"));
    for expected in [
        "Load day.png, night.png",
        "BlendMode Additive, 12, DivideExponent2",
        "Transparent 7, 8, 9",
        "Vertex 1.5, -2, 3.25, 0, 0, 0",
        "Face 0, 1, 2, 3",
        "Face2 0, 2, 3",
        "Coordinates 1, 0.25, 0.75",
        "Color 10, 20, 30, 128",
        "EmissiveColor 1, 2, 3",
        "Vertex 0, 0, 0, 0, 0, 0",
    ] {
        assert!(
            b3d.contains(expected),
            "B3D writer must emit `{expected}`:\n{b3d}"
        );
    }
    assert!(!b3d.contains("emissive.png"));
    assert!(!b3d.contains("opacity.png"));
    assert!(!b3d.contains("GenerateNormals"));
    assert!(!b3d.contains("ignored object name"));

    let b3d_path = Path::new("manual.b3d");
    let reparsed_b3d = parse_b3d(&b3d, b3d_path)?;
    assert_eq!(reparsed_b3d.submeshes.len(), 2);
    assert_eq!(reparsed_b3d.submeshes[0].material, expected_material);
    assert_eq!(reparsed_b3d.submeshes[0].faces, mesh.submeshes[0].faces);
    assert_eq!(
        reparsed_b3d.submeshes[0].provenance.source_format,
        MeshSourceFormat::B3d
    );
    assert_eq!(reparsed_b3d.submeshes[0].provenance.builder_index, 0);
    assert_eq!(reparsed_b3d.submeshes[1].material, Material::default());
    Ok(())
}

#[test]
fn writers_validate_before_serialising() -> TestResult {
    let mut mesh = Mesh::new();
    let mut submesh = SubMesh::new(None);
    submesh.vertices = vec![
        Vertex::new(DVec3::new(0.0, 0.0, 0.0)),
        Vertex::new(DVec3::new(1.0, 0.0, 0.0)),
        Vertex::new(DVec3::new(0.0, 1.0, 0.0)),
    ];
    submesh.faces = vec![Face::triangle([0, 1, 5])];
    mesh.submeshes.push(submesh);

    let directory = tempdir()?;
    let csv_path = directory.path().join("invalid.csv");
    let b3d_path = directory.path().join("invalid.b3d");

    match write_csv(&csv_path, &mesh) {
        Err(FormatError::InvalidData { message }) => {
            assert!(
                message.contains("face"),
                "validation message mentions the face: {message}"
            );
        }
        other => panic!("expected InvalidData from write_csv, got {other:?}"),
    }
    assert!(
        !csv_path.exists(),
        "invalid mesh must not create a CSV file"
    );
    match write_b3d(&b3d_path, &mesh) {
        Err(FormatError::InvalidData { .. }) => {}
        other => panic!("expected InvalidData from write_b3d, got {other:?}"),
    }
    assert!(
        !b3d_path.exists(),
        "invalid mesh must not create a B3D file"
    );
    assert!(matches!(
        try_serialize_csv(&mesh),
        Err(FormatError::InvalidData { .. })
    ));
    assert!(matches!(
        try_serialize_b3d(&mesh),
        Err(FormatError::InvalidData { .. })
    ));
    assert!(matches!(
        write_csv_with_encoding(&csv_path, &mesh, TextEncoding::Utf8),
        Err(FormatError::InvalidData { .. })
    ));
    assert!(matches!(
        write_b3d_with_encoding(&b3d_path, &mesh, TextEncoding::Utf8),
        Err(FormatError::InvalidData { .. })
    ));

    // Non-finite attributes are also rejected by Mesh::validate.
    let mut non_finite = manual_mesh();
    non_finite.submeshes[0].vertices[0].position.x = f64::NAN;
    assert!(matches!(
        try_serialize_csv(&non_finite),
        Err(FormatError::InvalidData { .. })
    ));
    assert!(try_serialize_csv(&manual_mesh()).is_ok());
    Ok(())
}

// ---------------------------------------------------------------------------
// Errors, line numbers and tolerant handling
// ---------------------------------------------------------------------------

#[test]
fn malformed_csv_commands_report_path_and_one_based_line() -> TestResult {
    let path = Path::new("broken.csv");
    let cases: [(&str, usize); 22] = [
        ("CreateMeshBuilder\nAddVertex,abc,0,0\n", 2),
        ("CreateMeshBuilder\nAddVertex,0,0\n", 2),
        ("CreateMeshBuilder\nAddVertex,0,0,0,0,1,banana\n", 2),
        (
            "CreateMeshBuilder\nAddVertex,0,0,0\nAddVertex,1,0,0\nAddVertex,0,1,0\nAddFace,0,1\n",
            5,
        ),
        (
            "CreateMeshBuilder\nAddVertex,0,0,0\nAddVertex,1,0,0\nAddVertex,0,1,0\nAddFace,0,1,7\n",
            5,
        ),
        (
            "CreateMeshBuilder\nAddVertex,0,0,0\nAddVertex,1,0,0\nAddVertex,0,1,0\nAddFace,0,1,-1\n",
            5,
        ),
        (
            "CreateMeshBuilder\nAddVertex,0,0,0\nAddVertex,1,0,0\nAddVertex,0,1,0\nSetTextureCoordinates,3,0,0\n",
            5,
        ),
        ("CreateMeshBuilder\nCylinder,1,1,1,1\n", 2),
        ("CreateMeshBuilder\nCylinder,4,1,1\n", 2),
        ("CreateMeshBuilder\nAddVertex,0,0,0\nScale,0,1,1\n", 3),
        ("CreateMeshBuilder\nAddVertex,0,0,0\nSetColor,300,0,0\n", 3),
        ("CreateMeshBuilder\nAddVertex,0,0,0\nSetColor,1,2\n", 3),
        ("CreateMeshBuilder\nAddVertex,0,0,0\nBlendMode,Sideways,0\n", 3),
        ("CreateMeshBuilder\nAddVertex,0,0,0\nBlendMode,Additive,5000\n", 3),
        ("CreateMeshBuilder\nAddVertex,0,0,0\nSetBlendMode,Additive,5,Wat\n", 3),
        ("CreateMeshBuilder\nAddVertex,0,0,0\nRotate,0,0,1\n", 3),
        ("CreateMeshBuilder\nAddVertex,0,0,0\nMirror,1,0\n", 3),
        ("CreateMeshBuilder\nAddVertex,0,0,0\nSetDecalTransparentColor,1,2\n", 3),
        ("CreateMeshBuilder\nAddVertex,0,0,0\nShear,0,0,0,0,0,0\n", 3),
        ("AddFace,0,1,2\n", 1),
        ("CreateMeshBuilder\nCube,1,2\n", 2),
        ("CreateMeshBuilder\nAddVertex,0,0,0\nCoordinates,0,0\n", 3),
    ];
    for (text, line) in cases {
        let error = assert_parse_error(parse_csv(text, path), line, path);
        let rendered = format!("{error}");
        assert!(
            rendered.starts_with("broken.csv:"),
            "error display includes the path: {rendered}"
        );
        assert!(
            rendered.contains(&format!(":{line}:")),
            "error display includes the one-based line: {rendered}"
        );
    }

    // A few representative messages for readability/diagnostic quality.
    let error = assert_parse_error(
        parse_csv("CreateMeshBuilder\nAddVertex,abc,0,0\n", path),
        2,
        path,
    );
    let rendered = format!("{error}");
    assert!(
        rendered.contains("AddVertex"),
        "message names the command: {rendered}"
    );
    assert!(
        rendered.contains("abc"),
        "message quotes the bad token: {rendered}"
    );
    let error = assert_parse_error(
        parse_csv(
            "CreateMeshBuilder\nAddVertex,0,0,0\nAddVertex,1,0,0\nAddVertex,0,1,0\nAddFace,0,1,9\n",
            path,
        ),
        5,
        path,
    );
    let rendered = format!("{error}");
    assert!(
        rendered.contains("AddFace"),
        "message names AddFace: {rendered}"
    );
    assert!(
        rendered.contains('9'),
        "message names the bad index: {rendered}"
    );
    Ok(())
}

#[test]
fn malformed_b3d_commands_report_path_and_one_based_line() -> TestResult {
    let path = Path::new("broken.b3d");
    let cases: [(&str, usize); 4] = [
        (
            "[MeshBuilder]\nVertex 0, 0, 0\nVertex 1, 0, 0\nVertex 0, 1, 0\nFace 0, 1, 9\n",
            5,
        ),
        ("[MeshBuilder]\nVertex nope, 0, 0\n", 2),
        ("[MeshBuilder]\nCylinder 1, 1, 1, 1\n", 2),
        ("[MeshBuilder]\nVertex 0, 0, 0\nCube 1, 1\n", 3),
    ];
    for (text, line) in cases {
        let error = assert_parse_error(parse_b3d(text, path), line, path);
        let rendered = format!("{error}");
        assert!(
            rendered.starts_with("broken.b3d:"),
            "error display includes the B3D path: {rendered}"
        );
        assert!(
            rendered.contains(&format!(":{line}:")),
            "error display includes the one-based line: {rendered}"
        );
    }
    Ok(())
}

#[test]
fn empty_comments_bom_unknown_commands_and_crlf() -> TestResult {
    let path = Path::new("empty.csv");
    assert!(parse_csv("", path)?.is_empty());
    assert!(parse_csv("; only a comment\n\n   \n; another\n", path)?.is_empty());
    assert!(parse_csv("CreateMeshBuilder\n", path)?.is_empty());
    assert!(parse_csv("Mystery,1,2,3\n[Texture]\nLoad,foo.png\n", path)?.is_empty());
    assert!(parse_b3d("; comment\n[Texture]\nLoad foo.png\n", path)?.is_empty());
    assert!(parse_b3d("", path)?.is_empty());

    // Unknown commands and section headers are skipped without failing; inline
    // comments and CRLF line endings are understood, and line numbers remain
    // physical-line based.
    let text = "\u{feff}CreateMeshBuilder ; header comment\r\nAddVertex,0,0,0 ; point\r\nAddVertex,1,0,0\r\nAddVertex,0,1,0\r\nAddFace,0,1,2\r\nMystery,1,2,3\r\n[Texture]\r\nLoadLightMap,ignored.png\r\n";
    let mesh = parse_csv(text, path)?;
    let submesh = only_submesh(&mesh);
    assert_eq!(submesh.vertices.len(), 3);
    assert_eq!(submesh.provenance.first_line, 1);
    assert_eq!(submesh.provenance.last_line, 5);

    // A B3D builder that begins with a stray translated section still parses.
    let mesh = must_parse_b3d(
        "TranslateAll 1,2,3\n[MeshBuilder]\nVertex 0,0,0\nVertex 1,0,0\nVertex 0,1,0\nFace 0,1,2\n",
    );
    let submesh = only_submesh(&mesh);
    assert_eq!(submesh.provenance.builder_index, 1);
    assert_vec(
        submesh.vertices[0].position,
        DVec3::new(0.0, 0.0, 0.0),
        "implicit builder is empty",
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// File dispatch and encoding-aware readers/writers
// ---------------------------------------------------------------------------

#[test]
fn read_and_write_mesh_file_dispatch_by_extension() -> TestResult {
    let directory = tempdir()?;
    let mesh = roundtrip_fixture();

    let csv_path = directory.path().join("object.CSV");
    write_mesh_file(&csv_path, &mesh)?;
    let from_csv = read_mesh_file(&csv_path)?;
    assert_mesh_equiv(&mesh, &from_csv, 1e-12);
    assert_eq!(
        from_csv.submeshes[0].provenance.source_format,
        MeshSourceFormat::Csv
    );
    assert_eq!(
        from_csv.submeshes[0].provenance.source_path.as_deref(),
        Some(csv_path.as_path())
    );

    let b3d_path = directory.path().join("object.B3D");
    write_mesh_file(&b3d_path, &mesh)?;
    let from_b3d = read_mesh_file(&b3d_path)?;
    assert_mesh_equiv(&mesh, &from_b3d, 1e-12);
    assert_eq!(
        from_b3d.submeshes[0].provenance.source_format,
        MeshSourceFormat::B3d
    );
    assert_eq!(
        from_b3d.submeshes[0].provenance.source_path.as_deref(),
        Some(b3d_path.as_path())
    );

    let unknown = directory.path().join("object.obj");
    match read_mesh_file(&unknown) {
        Err(FormatError::Unsupported { path, .. }) => assert_eq!(path, unknown),
        other => panic!("expected Unsupported for .obj read, got {other:?}"),
    }
    match write_mesh_file(&unknown, &mesh) {
        Err(FormatError::Unsupported { path, .. }) => assert_eq!(path, unknown),
        other => panic!("expected Unsupported for .obj write, got {other:?}"),
    }

    // UTF-8 BOM output is accepted by the auto-detecting readers for both formats.
    let csv_bom = directory.path().join("bom.csv");
    write_csv_with_encoding(&csv_bom, &mesh, TextEncoding::Utf8Bom)?;
    assert!(std::fs::read(&csv_bom)?.starts_with(&[0xEF, 0xBB, 0xBF]));
    assert_mesh_equiv(&mesh, &read_csv(&csv_bom)?, 1e-12);
    assert_mesh_equiv(
        &mesh,
        &read_csv_with_encoding(&csv_bom, Some(TextEncoding::Utf8Bom))?,
        1e-12,
    );

    let b3d_bom = directory.path().join("bom.b3d");
    write_b3d_with_encoding(&b3d_bom, &mesh, TextEncoding::Utf8Bom)?;
    assert!(std::fs::read(&b3d_bom)?.starts_with(&[0xEF, 0xBB, 0xBF]));
    assert_mesh_equiv(&mesh, &read_b3d(&b3d_bom)?, 1e-12);
    assert_mesh_equiv(
        &mesh,
        &read_b3d_with_encoding(&b3d_bom, Some(TextEncoding::Utf8Bom))?,
        1e-12,
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Lenient legacy compatibility (read_* fallback; parse_* stays strict)
// ---------------------------------------------------------------------------

#[test]
fn read_csv_recovers_malformed_legacy_content_while_parse_stays_strict() -> TestResult {
    let text = r#"CreateMeshBuilder
AddVertex,0,0,0
AddVertex,1,0,0
AddVertex,0,1,0
AddVertex,1,1,0
Face,0,1,2
Face,0,1,20
Face,0,1
SetTextureCoordinates,1,140,
SetTextureCoordinates,2,0.5
SetColor,300,-5,128,256
SetColor
AddFace,1,2,3
Transparent
Transparent,1,2
BlendMode
BlendMode,Additive,2
"#;
    // The strict text parser still reports the first out-of-range face.
    let error = assert_parse_error(
        parse_csv(text, Path::new("legacy.csv")),
        7,
        Path::new("legacy.csv"),
    );
    assert!(
        format!("{error}").contains("20"),
        "strict diagnostic names the bad index"
    );

    let directory = tempdir()?;
    let path = directory.path().join("legacy.csv");
    std::fs::write(&path, text)?;
    let mesh = read_csv(&path)?;
    assert_eq!(mesh.submeshes.len(), 2);

    // Batch 0: one valid face, colour clamped from (300,-5,128,256) to
    // (255,0,128,255), UV components defaulted, short face/transparent/blend
    // commands skipped, BlendMode applied to every current material.
    let first = &mesh.submeshes[0];
    assert_eq!(first.provenance.material_index, 0);
    assert_eq!(
        first.faces.len(),
        1,
        "out-of-range and short faces are skipped"
    );
    assert_eq!(first.faces[0].indices, vec![0, 1, 2]);
    assert_eq!(first.vertices.len(), 3);
    assert_eq!(first.material.color, [255, 0, 128, 255]);
    assert_eq!(first.material.blend_mode, BlendMode::Additive);
    assert_eq!(first.material.glow_half_distance, 2);
    assert_eq!(first.material.transparent_color, None);
    assert_eq!(first.vertices[0].uv, DVec2::ZERO);
    assert_eq!(first.vertices[1].uv, DVec2::new(140.0, 0.0));
    assert_eq!(first.vertices[2].uv, DVec2::new(0.5, 0.0));

    // The empty SetColor did not append a material; the face after it bound to
    // the default material created by the previous colour command.
    let second = &mesh.submeshes[1];
    assert_eq!(second.provenance.material_index, 1);
    assert_eq!(second.material.color, [255, 255, 255, 255]);
    assert_eq!(second.material.blend_mode, BlendMode::Additive);
    assert_eq!(second.faces[0].indices, vec![0, 1, 2]);
    assert_eq!(second.vertices.len(), 3);
    assert_vec(
        second.vertices[0].position,
        DVec3::new(1.0, 0.0, 0.0),
        "second batch v0",
    );
    assert_eq!(second.vertices[0].uv, DVec2::new(140.0, 0.0));
    assert_eq!(second.vertices[1].uv, DVec2::new(0.5, 0.0));
    assert_eq!(second.vertices[2].uv, DVec2::ZERO);

    // Explicitly encoding-aware reads and extension dispatch use the fallback.
    let explicit = read_csv_with_encoding(&path, Some(TextEncoding::Utf8))?;
    assert_mesh_equiv(&mesh, &explicit, 1e-12);
    let dispatched = read_mesh_file(&path)?;
    assert_mesh_equiv(&mesh, &dispatched, 1e-12);
    Ok(())
}

#[test]
fn compatible_mode_recovers_malformed_numbers_short_vectors_and_quoted_colours() -> TestResult {
    let text = r#"CreateMeshBuilder
AddVertex,0,0,0
AddVertex,25.2.,0,0
AddVertex,0,8.1.3,0
AddVertex,-0.95.0,0,0
AddVertex,1,2,3
Face,0,1,2
SetColor,"	100",100,100
Cube,1,2
"#;
    assert!(parse_csv(text, Path::new("numbers.csv")).is_err());
    let directory = tempdir()?;
    let path = directory.path().join("numbers.csv");
    std::fs::write(&path, text)?;
    let mesh = read_csv(&path)?;
    assert_eq!(mesh.submeshes.len(), 2);

    // Malformed numbers fall back to their longest numeric prefix, like
    // openBVE's VB6-compatible parser: 25.2., 8.1.3 and -0.95.0 become
    // 25.2, 8.1 and -0.95.
    let first = &mesh.submeshes[0];
    assert_eq!(first.faces[0].indices, vec![0, 1, 2]);
    assert_eq!(first.vertices.len(), 3);
    assert_vec(
        first.vertices[0].position,
        DVec3::new(0.0, 0.0, 0.0),
        "prefix v0",
    );
    assert_vec(
        first.vertices[1].position,
        DVec3::new(25.2, 0.0, 0.0),
        "prefix v1",
    );
    assert_vec(
        first.vertices[2].position,
        DVec3::new(0.0, 8.1, 0.0),
        "prefix v2",
    );
    assert_eq!(
        first.material.color,
        [100, 100, 100, 255],
        "quoted colour channel accepted"
    );
    assert_eq!(first.provenance.material_index, 0);

    // `Cube,1,2` is a short vector: z defaults to 0 and the cube is created
    // under the default material appended by SetColor.
    let second = &mesh.submeshes[1];
    assert_eq!(second.provenance.material_index, 1);
    assert_eq!(second.vertices.len(), 8);
    assert_eq!(second.faces.len(), 6);
    assert_eq!(second.material.color, [255, 255, 255, 255]);
    let bounds = Mesh::from_submeshes(vec![second.clone()])
        .bounds()
        .ok_or("cube has no bounds")?;
    assert_vec(
        bounds.min,
        DVec3::new(-1.0, -2.0, 0.0),
        "short cube bounds min",
    );
    assert_vec(
        bounds.max,
        DVec3::new(1.0, 2.0, 0.0),
        "short cube bounds max",
    );

    // Short vectors pad their missing components with 0.
    let short = "CreateMeshBuilder\nCube,1,1,1\nTranslate,1\n";
    assert!(parse_csv(short, Path::new("short.csv")).is_err());
    let short_path = directory.path().join("short.csv");
    std::fs::write(&short_path, short)?;
    let shifted = read_csv(&short_path)?;
    let bounds = shifted.bounds().ok_or("shifted cube has no bounds")?;
    assert_vec(
        bounds.min,
        DVec3::new(0.0, -1.0, -1.0),
        "short translate bounds min",
    );
    assert_vec(
        bounds.max,
        DVec3::new(2.0, 1.0, 1.0),
        "short translate bounds max",
    );

    // An unusable Cylinder face count falls back to openBVE's 8 faces, and
    // missing radii/height default to 1.
    let cylinder = "CreateMeshBuilder\nCylinder,abc,1,1,2\n";
    assert!(parse_csv(cylinder, Path::new("cylinder.csv")).is_err());
    let cylinder_path = directory.path().join("cylinder.csv");
    std::fs::write(&cylinder_path, cylinder)?;
    let mesh = read_csv(&cylinder_path)?;
    let submesh = only_submesh(&mesh);
    assert_eq!(submesh.vertices.len(), 16, "8 faces -> 2n vertices");
    assert_eq!(submesh.faces.len(), 10, "8 side quads + 2 caps");
    Ok(())
}

#[test]
fn read_b3d_recovers_malformed_legacy_content_while_parse_stays_strict() -> TestResult {
    let text = r#"[MeshBuilder]
Vertex 0, 0, 0
Vertex 1, 0, 0
Vertex 0, 1, 0
Vertex 9
Face 0, 1, 9
Face 0, 1, 2
Color 300, 0, 0
"#;
    // Strict B3D parsing rejects the short Vertex on line 5.
    let error = assert_parse_error(
        parse_b3d(text, Path::new("legacy.b3d")),
        5,
        Path::new("legacy.b3d"),
    );
    assert!(
        format!("{error}").contains("Vertex"),
        "strict diagnostic names the command"
    );

    let directory = tempdir()?;
    let path = directory.path().join("legacy.b3d");
    std::fs::write(&path, text)?;
    let mesh = read_b3d(&path)?;
    let submesh = only_submesh(&mesh);
    assert_eq!(submesh.vertices.len(), 3);
    assert_eq!(submesh.faces.len(), 1, "out-of-range face skipped");
    assert_eq!(submesh.faces[0].indices, vec![0, 1, 2]);
    assert_eq!(
        submesh.material.color,
        [255, 0, 0, 255],
        "colour channels clamp"
    );
    assert_eq!(submesh.provenance.source_format, MeshSourceFormat::B3d);
    assert_mesh_equiv(&mesh, &read_mesh_file(&path)?, 1e-12);
    assert_mesh_equiv(&mesh, &read_b3d_with_encoding(&path, None)?, 1e-12);
    Ok(())
}
