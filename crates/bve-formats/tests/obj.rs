//! Integration tests for the Wavefront OBJ/MTL reader and writer.

use std::error::Error;
use std::fs;
use std::path::Path;

use bve_core::encoding::TextEncoding;
use bve_formats::mesh::{
    BlendMode, Face, GlowAttenuationMode, Material, Mesh, MeshSourceFormat, SubMesh, Vertex,
};
use bve_formats::obj::{
    parse_mtl, parse_obj, read_obj, read_obj_with_encoding, serialize_obj, write_obj,
    write_obj_with_encoding, MtlMaterial,
};
use bve_formats::FormatError;
use glam::{DVec2, DVec3};
use tempfile::TempDir;

type TestResult = Result<(), Box<dyn Error>>;

const CUBE_OBJ: &str = "\
mtllib cube.mtl
o Cube
g Cube
usemtl cube_mat
v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
v 0 0 2
v 1 0 2
v 1 1 2
v 0 1 2
vt 0 0
vt 1 0
vt 1 1
vt 0 1
vn 0 0 -1
vn 0 0 1
vn -1 0 0
vn 1 0 0
vn 0 -1 0
vn 0 1 0
# back (-Z), front (+Z), left (-X), right (+X), bottom (-Y), top (+Y)
f 1/1/1 4/4/1 3/3/1 2/2/1
f 5/1/2 6/2/2 7/3/2 8/4/2
f 1/1/3 5/2/3 8/3/3 4/4/3
f 2/1/4 3/2/4 7/3/4 6/4/4
f 1/1/5 2/2/5 6/3/5 5/4/5
f 4/1/6 8/2/6 7/3/6 3/4/6
";

const CUBE_MTL: &str = "\
# cube material
newmtl cube_mat
Kd 0.5 0.25 1.0
Ke 0.2 0.4 0.6
d 0.5
map_Kd textures\\wood floor.png
map_Ke textures/glow.png
map_D -s 1 1 1 \"textures\\alpha mask.png\"
";

/// One triangulated corner, used to compare meshes semantically.
#[derive(Clone, Debug, PartialEq)]
struct Corner {
    position: DVec3,
    uv: DVec2,
    normal: DVec3,
}

fn vertex(position: [f64; 3], normal: [f64; 3], uv: [f64; 2]) -> Vertex {
    Vertex::with_attributes(
        DVec3::from_array(position),
        DVec3::from_array(normal),
        DVec2::from_array(uv),
    )
}

fn unit(values: [f64; 3]) -> DVec3 {
    DVec3::from_array(values).normalize()
}

fn write_text(path: &Path, text: &str) -> TestResult {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, text)?;
    Ok(())
}

/// Fan-triangulates every face so polygon and triangle inputs can be compared.
fn triangles(submesh: &SubMesh) -> Vec<[Corner; 3]> {
    let mut result = Vec::new();
    for face in &submesh.faces {
        if face.indices.len() < 3 {
            continue;
        }
        let first = face.indices[0] as usize;
        for pair in face.indices[1..].windows(2) {
            let mut triangle = Vec::with_capacity(3);
            for index in [first, pair[0] as usize, pair[1] as usize] {
                let source = &submesh.vertices[index];
                triangle.push(Corner {
                    position: source.position,
                    uv: source.uv,
                    normal: source.normal,
                });
            }
            if let [a, b, c] = triangle.as_slice() {
                result.push([a.clone(), b.clone(), c.clone()]);
            }
        }
    }
    result
}

fn assert_corners_match(
    actual: &[[Corner; 3]],
    expected: &[[Corner; 3]],
    tolerance: f64,
    context: &str,
) -> TestResult {
    assert_eq!(
        actual.len(),
        expected.len(),
        "{context}: triangle count mismatch"
    );
    for (triangle_index, (actual_triangle, expected_triangle)) in
        actual.iter().zip(expected).enumerate()
    {
        for (corner_index, (actual_corner, expected_corner)) in
            actual_triangle.iter().zip(expected_triangle).enumerate()
        {
            assert!(
                (actual_corner.position - expected_corner.position).length() <= tolerance,
                "{context}: triangle {triangle_index} corner {corner_index} position {:?} != {:?}",
                actual_corner.position,
                expected_corner.position
            );
            assert!(
                (actual_corner.uv - expected_corner.uv).length() <= tolerance,
                "{context}: triangle {triangle_index} corner {corner_index} uv {:?} != {:?}",
                actual_corner.uv,
                expected_corner.uv
            );
            assert!(
                (actual_corner.normal - expected_corner.normal).length() <= tolerance,
                "{context}: triangle {triangle_index} corner {corner_index} normal {:?} != {:?}",
                actual_corner.normal,
                expected_corner.normal
            );
        }
    }
    Ok(())
}

/// Name the writer is expected to emit for a submesh (trimmed, with the
/// `object_N` fallback for missing or blank authored names).
fn expected_written_name(expected: &SubMesh, index: usize) -> String {
    expected
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("object_{index}"))
}

/// Compares a mesh read back from disk with the mesh that was written.
fn assert_writer_round_trip(actual: &Mesh, expected: &Mesh) -> TestResult {
    assert_eq!(
        actual.submeshes.len(),
        expected.submeshes.len(),
        "submesh count"
    );
    for (index, (actual, expected)) in actual.submeshes.iter().zip(&expected.submeshes).enumerate()
    {
        let expected_name = expected_written_name(expected, index);
        assert_eq!(
            actual.name.as_deref(),
            Some(expected_name.as_str()),
            "submesh {index} name"
        );
        assert_eq!(
            actual.material, expected.material,
            "submesh {index} material"
        );
        assert!(
            actual
                .faces
                .iter()
                .all(|face| face.indices.len() == 3 && !face.double_sided),
            "submesh {index} should read back as single-sided triangles"
        );
        assert_corners_match(
            &triangles(actual),
            &triangles(expected),
            1e-12,
            &format!("submesh {index}"),
        )?;
    }
    Ok(())
}

fn expect_parse_error<T: std::fmt::Debug>(
    result: Result<T, FormatError>,
    expected_path: &Path,
    expected_line: usize,
    needle: &str,
) -> TestResult {
    match result {
        Err(FormatError::Parse {
            path,
            line,
            message,
        }) => {
            assert_eq!(path.as_path(), expected_path, "diagnostic path");
            assert_eq!(
                line, expected_line,
                "diagnostic line for message `{message}`"
            );
            assert!(
                message.contains(needle),
                "message `{message}` should contain `{needle}`"
            );
            Ok(())
        }
        Err(other) => Err(format!("expected FormatError::Parse, got {other:?}").into()),
        Ok(value) => Err(format!("expected a parse error, got {value:?}").into()),
    }
}

/// A small single-triangle mesh with a name and daytime texture, used by the
/// encoding tests.
fn named_mesh(name: &str, texture: &str) -> Mesh {
    let mut submesh = SubMesh::new(Some(name.to_owned()));
    submesh.vertices = vec![
        vertex([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0]),
        vertex([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0]),
        vertex([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0]),
    ];
    submesh.faces = vec![Face::triangle([0, 1, 2])];
    submesh.material.color = [12, 34, 56, 78];
    submesh.material.daytime_texture = Some(texture.to_owned());
    Mesh::from_submeshes(vec![submesh])
}

/// A three-submesh mesh exercising names, quads, n-gons, and every MTL field.
fn round_trip_mesh() -> Mesh {
    let mut platform = SubMesh::new(Some("Platform 月台".to_owned()));
    platform.vertices = vec![
        vertex([0.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 0.0]),
        vertex([0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0]),
        vertex([1.0, 1.0, 2.0], [0.0, 0.0, -1.0], [1.0, 1.0]),
        vertex([1.0, 0.0, 2.0], [0.0, 0.0, -1.0], [1.0, 0.0]),
    ];
    platform.faces = vec![Face::quad([0, 1, 2, 3])];
    platform.material = Material {
        color: [128, 64, 32, 200],
        emissive_color: [10, 20, 30],
        daytime_texture: Some("textures/wood floor.png".to_owned()),
        emissive_texture: Some("textures/glow.png".to_owned()),
        opacity_texture: Some("textures/alpha mask.png".to_owned()),
        ..Material::default()
    };

    // A blank name falls back to `object_1` on write.
    let mut blank_named = SubMesh::new(Some(String::new()));
    let diagonal = unit([1.0, 1.0, 1.0]);
    blank_named.vertices = vec![
        vertex([1.0, 0.0, 0.0], diagonal.to_array(), [0.0, 0.0]),
        vertex([0.0, 1.0, 0.0], diagonal.to_array(), [0.5, 0.25]),
        vertex([0.0, 0.0, 1.0], diagonal.to_array(), [1.0, 1.0]),
    ];
    blank_named.faces = vec![Face::triangle([0, 1, 2])];
    blank_named.material = Material {
        daytime_texture: Some("tiles.png".to_owned()),
        ..Material::default()
    };

    let mut roof = SubMesh::new(Some("屋顶".to_owned()));
    roof.vertices = vec![
        vertex([-1.0, 2.0, 3.0], [0.0, 1.0, 0.0], [0.0, 0.0]),
        vertex([0.0, 2.0, 3.5], [0.0, 1.0, 0.0], [0.25, 0.0]),
        vertex([1.0, 2.0, 3.0], [0.0, 1.0, 0.0], [0.5, 0.0]),
        vertex([0.5, 2.0, 4.0], [0.0, 1.0, 0.0], [0.75, 0.0]),
        vertex([-0.5, 2.0, 4.0], [0.0, 1.0, 0.0], [1.0, 0.0]),
    ];
    roof.faces = vec![Face::new(vec![0, 1, 2, 3, 4])];
    roof.material = Material {
        color: [10, 20, 30, 255],
        emissive_color: [255, 255, 255],
        daytime_texture: Some("roof.png".to_owned()),
        ..Material::default()
    };

    Mesh::from_submeshes(vec![platform, blank_named, roof])
}

#[test]
fn parses_cube_with_uvs_normals_and_full_mtl() -> TestResult {
    let dir: TempDir = tempfile::tempdir()?;
    let obj_path = dir.path().join("cube.obj");
    let mtl_path = dir.path().join("cube.mtl");
    write_text(&obj_path, CUBE_OBJ)?;
    write_text(&mtl_path, CUBE_MTL)?;

    let mesh = read_obj(&obj_path)?;
    assert!(mesh.validate().is_ok());
    assert_eq!(mesh.submeshes.len(), 1);
    let submesh = mesh
        .submeshes
        .first()
        .ok_or("cube should produce one submesh")?;

    assert_eq!(submesh.name.as_deref(), Some("Cube"));
    assert_eq!(submesh.vertices.len(), 24);
    assert_eq!(submesh.faces.len(), 12);
    assert_eq!(submesh.triangle_count(), 12);
    assert!(submesh
        .faces
        .iter()
        .all(|face| face.indices.len() == 3 && !face.double_sided));

    let provenance = &submesh.provenance;
    assert_eq!(provenance.source_format, MeshSourceFormat::Obj);
    assert_eq!(provenance.source_path.as_deref(), Some(obj_path.as_path()));
    assert_eq!(provenance.builder_index, 0);
    assert_eq!(provenance.material_index, 0);
    assert_eq!(provenance.first_line, 2);
    assert_eq!(provenance.last_line, CUBE_OBJ.lines().count());

    let material = &submesh.material;
    assert_eq!(material.color, [128, 64, 255, 128]);
    assert_eq!(material.emissive_color, [51, 102, 153]);
    assert_eq!(
        material.daytime_texture.as_deref(),
        Some("textures/wood floor.png")
    );
    assert_eq!(
        material.emissive_texture.as_deref(),
        Some("textures/glow.png")
    );
    assert_eq!(
        material.opacity_texture.as_deref(),
        Some("textures/alpha mask.png")
    );
    assert_eq!(material.nighttime_texture, None);
    assert_eq!(material.transparent_color, None);
    assert_eq!(material.blend_mode, BlendMode::Normal);
    assert_eq!(material.glow_half_distance, 0);
    assert_eq!(
        material.glow_attenuation,
        GlowAttenuationMode::DivideExponent4
    );

    // +Z positions are kept positive, and normals remain unit-length.
    assert!(submesh.vertices.iter().all(|v| v.position.z >= 0.0));
    assert!(submesh.vertices.iter().any(|v| v.position.z == 2.0));
    assert!(submesh
        .vertices
        .iter()
        .all(|v| (v.normal.length() - 1.0).abs() < 1e-12));
    // All eight cube corners survived, with +Z as authored (never negated).
    assert!(submesh
        .vertices
        .iter()
        .any(|v| v.position == DVec3::new(1.0, 1.0, 2.0)));

    let all = triangles(submesh);
    assert_eq!(all.len(), 12);
    let expected_first = [
        Corner {
            position: DVec3::new(0.0, 0.0, 0.0),
            uv: DVec2::new(0.0, 0.0),
            normal: DVec3::new(0.0, 0.0, -1.0),
        },
        Corner {
            position: DVec3::new(0.0, 1.0, 0.0),
            uv: DVec2::new(0.0, 1.0),
            normal: DVec3::new(0.0, 0.0, -1.0),
        },
        Corner {
            position: DVec3::new(1.0, 1.0, 0.0),
            uv: DVec2::new(1.0, 1.0),
            normal: DVec3::new(0.0, 0.0, -1.0),
        },
    ];
    assert_eq!(all[0], expected_first);
    let expected_second = [
        Corner {
            position: DVec3::new(0.0, 0.0, 0.0),
            uv: DVec2::new(0.0, 0.0),
            normal: DVec3::new(0.0, 0.0, -1.0),
        },
        Corner {
            position: DVec3::new(1.0, 1.0, 0.0),
            uv: DVec2::new(1.0, 1.0),
            normal: DVec3::new(0.0, 0.0, -1.0),
        },
        Corner {
            position: DVec3::new(1.0, 0.0, 0.0),
            uv: DVec2::new(1.0, 0.0),
            normal: DVec3::new(0.0, 0.0, -1.0),
        },
    ];
    assert_eq!(all[1], expected_second);
    Ok(())
}

#[test]
fn negative_relative_indices_match_positive_ones() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("indices.obj");
    let preamble = "\
v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
vt 0 0
vt 1 0
vt 1 1
vt 0 1
vn 0 0 1
";
    let positive = format!("{preamble}f 1/1/1 2/2/1 3/3/1 4/4/1\n");
    let negative = format!("{preamble}f -4/-4/-1 -3/-3/-1 -2/-2/-1 -1/-1/-1\n");
    let mixed = format!("{preamble}f 1/1/1 -3/-3/-1 -2/-2/-1 -1/-1/-1\n");

    let positive_mesh = parse_obj(&positive, &path)?;
    let negative_mesh = parse_obj(&negative, &path)?;
    let mixed_mesh = parse_obj(&mixed, &path)?;
    let positive_submesh = positive_mesh
        .submeshes
        .first()
        .ok_or("positive mesh needs a submesh")?;
    let negative_submesh = negative_mesh
        .submeshes
        .first()
        .ok_or("negative mesh needs a submesh")?;
    let mixed_submesh = mixed_mesh
        .submeshes
        .first()
        .ok_or("mixed mesh needs a submesh")?;

    assert_eq!(positive_submesh.vertices.len(), 4);
    assert_eq!(negative_submesh.vertices.len(), 4);
    assert_eq!(triangles(negative_submesh), triangles(positive_submesh));
    assert_eq!(triangles(mixed_submesh), triangles(positive_submesh));
    assert_eq!(negative_submesh.faces, positive_submesh.faces);
    Ok(())
}

#[test]
fn ngon_faces_are_fan_triangulated_and_flat_shaded() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("ngon.obj");

    // Planar pentagon: fan becomes three triangles sharing one flat normal.
    let pentagon = "\
v 0 0 0
v 2 0 0
v 3 1 0
v 1 2 0
v -1 1 0
f 1 2 3 4 5
";
    let mesh = parse_obj(pentagon, &path)?;
    let submesh = mesh.submeshes.first().ok_or("pentagon needs a submesh")?;
    assert_eq!(submesh.faces.len(), 3);
    assert_eq!(submesh.vertices.len(), 5);
    assert_eq!(
        submesh
            .faces
            .iter()
            .map(|face| face.indices.clone())
            .collect::<Vec<_>>(),
        vec![vec![0, 1, 2], vec![0, 2, 3], vec![0, 3, 4]]
    );
    let z_normal = DVec3::new(0.0, 0.0, 1.0);
    let planar_triangles = [
        [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [3.0, 1.0, 0.0]],
        [[0.0, 0.0, 0.0], [3.0, 1.0, 0.0], [1.0, 2.0, 0.0]],
        [[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [-1.0, 1.0, 0.0]],
    ];
    let expected: Vec<[Corner; 3]> = planar_triangles
        .iter()
        .map(|positions| {
            positions.map(|position| Corner {
                position: DVec3::from_array(position),
                uv: DVec2::ZERO,
                normal: z_normal,
            })
        })
        .collect();
    assert_eq!(triangles(submesh), expected);

    // Non-planar quad: the two fan triangles get different flat normals, so
    // their corners cannot share vertices.
    let folded_quad = "\
v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 1
f 1 2 3 4
";
    let mesh = parse_obj(folded_quad, &path)?;
    let submesh = mesh
        .submeshes
        .first()
        .ok_or("folded quad needs a submesh")?;
    assert_eq!(submesh.faces.len(), 2);
    assert_eq!(submesh.vertices.len(), 6);
    assert_eq!(
        submesh
            .faces
            .iter()
            .map(|face| face.indices.clone())
            .collect::<Vec<_>>(),
        vec![vec![0, 1, 2], vec![3, 4, 5]]
    );
    let first_normal = (DVec3::new(1.0, 0.0, 0.0)).cross(DVec3::new(1.0, 1.0, 0.0));
    let first_normal = first_normal / first_normal.length();
    let second_normal = DVec3::new(1.0, 1.0, 0.0).cross(DVec3::new(0.0, 1.0, 1.0));
    let second_normal = second_normal / second_normal.length();
    assert!((first_normal - z_normal).length() < 1e-12);
    let read = triangles(submesh);
    let first = read.first().ok_or("expected the first folded triangle")?;
    for corner in first {
        assert!((corner.normal - first_normal).length() < 1e-12);
    }
    let second = read.get(1).ok_or("expected the second folded triangle")?;
    for corner in second {
        assert!((corner.normal - second_normal).length() < 1e-12);
    }
    assert!((first[0].normal - second[0].normal).length() > 0.1);
    assert_eq!(second[0].position, DVec3::ZERO);
    assert_eq!(second[2].position, DVec3::new(0.0, 1.0, 1.0));
    Ok(())
}

#[test]
fn mixed_face_forms_fill_missing_attributes() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("mixed.obj");
    let text = "\
v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
vt 0.25 0.5
vt 1 0
vt 0 1
vt 1 1
vn 0 0 -1
f 1 2/2 3//1 4/4/1
o Slash
f 1/ 2/ 3/
";
    let mesh = parse_obj(text, &path)?;
    assert_eq!(mesh.submeshes.len(), 2);
    let first = mesh.submeshes.first().ok_or("first mixed submesh")?;
    let second = mesh.submeshes.get(1).ok_or("second mixed submesh")?;

    assert_eq!(first.name, None);
    assert_eq!(first.faces.len(), 2);
    // Corner 1 has no vt and no vn; corner 2 has vt but no vn; corners 3 and 4
    // carry the authored -Z normal.
    assert_eq!(first.vertices.len(), 4);
    assert_eq!(
        first
            .faces
            .iter()
            .map(|face| face.indices.clone())
            .collect::<Vec<_>>(),
        vec![vec![0, 1, 2], vec![0, 2, 3]]
    );
    let expected = vec![
        [
            Corner {
                position: DVec3::new(0.0, 0.0, 0.0),
                uv: DVec2::new(0.0, 0.0),
                normal: DVec3::new(0.0, 0.0, 1.0),
            },
            Corner {
                position: DVec3::new(1.0, 0.0, 0.0),
                uv: DVec2::new(1.0, 0.0),
                normal: DVec3::new(0.0, 0.0, 1.0),
            },
            Corner {
                position: DVec3::new(1.0, 1.0, 0.0),
                uv: DVec2::new(0.0, 0.0),
                normal: DVec3::new(0.0, 0.0, -1.0),
            },
        ],
        [
            Corner {
                position: DVec3::new(0.0, 0.0, 0.0),
                uv: DVec2::new(0.0, 0.0),
                normal: DVec3::new(0.0, 0.0, 1.0),
            },
            Corner {
                position: DVec3::new(1.0, 1.0, 0.0),
                uv: DVec2::new(0.0, 0.0),
                normal: DVec3::new(0.0, 0.0, -1.0),
            },
            Corner {
                position: DVec3::new(0.0, 1.0, 0.0),
                uv: DVec2::new(1.0, 1.0),
                normal: DVec3::new(0.0, 0.0, -1.0),
            },
        ],
    ];
    assert_eq!(triangles(first), expected);

    // `v/` means "no texture coordinate" and `o` started a second builder.
    assert_eq!(second.name.as_deref(), Some("Slash"));
    assert_eq!(second.faces.len(), 1);
    assert_eq!(second.vertices.len(), 3);
    assert_eq!(second.provenance.builder_index, 1);
    assert_eq!(second.provenance.material_index, 0);
    assert_eq!(second.provenance.first_line, 11);
    assert_eq!(second.provenance.last_line, 12);
    assert!(second.vertices.iter().all(|v| v.uv == DVec2::ZERO));
    assert!(second
        .vertices
        .iter()
        .all(|v| (v.normal - DVec3::new(0.0, 0.0, 1.0)).length() < 1e-12));
    Ok(())
}

#[test]
fn objects_groups_and_materials_split_into_batches() -> TestResult {
    let dir = tempfile::tempdir()?;
    let obj_path = dir.path().join("splits.obj");
    let mtl_path = dir.path().join("splits.mtl");
    let obj_text = "\
mtllib splits.mtl
o First
g Left
usemtl red
v 0 0 0
v 1 0 0
v 0 1 0
f 1 2 3
usemtl blue
f 1 2 3
g Right
usemtl green
f 1 2 3
o Second
usemtl red
f 1 2 3
";
    let mtl_text = "\
newmtl red
Kd 1 0 0
newmtl blue
Kd 0 0 1
newmtl green
Kd 0 1 0
";
    write_text(&obj_path, obj_text)?;
    write_text(&mtl_path, mtl_text)?;

    let mesh = read_obj(&obj_path)?;
    assert_eq!(mesh.submeshes.len(), 4);
    let expected = [
        ("Left", [255, 0, 0, 255], 0usize, 0usize, 2usize, 8usize),
        ("Left", [0, 0, 255, 255], 0, 1, 9, 10),
        ("Right", [0, 255, 0, 255], 1, 0, 11, 13),
        ("Second", [255, 0, 0, 255], 2, 0, 14, 16),
    ];
    for (index, (name, color, builder, material_index, first_line, last_line)) in
        expected.iter().enumerate()
    {
        let submesh = mesh
            .submeshes
            .get(index)
            .ok_or_else(|| format!("missing submesh {index}"))?;
        assert_eq!(submesh.name.as_deref(), Some(*name), "submesh {index} name");
        assert_eq!(submesh.material.color, *color, "submesh {index} color");
        assert_eq!(submesh.vertices.len(), 3, "submesh {index} vertices");
        assert_eq!(submesh.faces.len(), 1, "submesh {index} faces");
        let provenance = &submesh.provenance;
        assert_eq!(provenance.source_format, MeshSourceFormat::Obj);
        assert_eq!(provenance.source_path.as_deref(), Some(obj_path.as_path()));
        assert_eq!(provenance.builder_index, *builder);
        assert_eq!(provenance.material_index, *material_index);
        assert_eq!(provenance.first_line, *first_line);
        assert_eq!(provenance.last_line, *last_line);
    }
    Ok(())
}

#[test]
fn faces_without_usemtl_use_default_material() -> TestResult {
    let dir = tempfile::tempdir()?;
    let obj_path = dir.path().join("defaults.obj");
    let mtl_path = dir.path().join("defaults.mtl");
    write_text(&mtl_path, "newmtl unused\nKd 1 0 0\n")?;
    write_text(
        &obj_path,
        "mtllib defaults.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
    )?;
    let mesh = read_obj(&obj_path)?;
    let submesh = mesh.submeshes.first().ok_or("expected a submesh")?;
    assert_eq!(submesh.name, None);
    assert_eq!(submesh.material, Material::default());
    assert_eq!(submesh.provenance.first_line, 5);
    assert_eq!(submesh.provenance.last_line, 5);
    Ok(())
}

#[test]
fn writer_round_trips_geometry_materials_and_textures() -> TestResult {
    let dir = tempfile::tempdir()?;
    let obj_path = dir.path().join("scene.obj");
    let mtl_path = dir.path().join("scene.mtl");
    let expected = round_trip_mesh();

    write_obj(&obj_path, &expected)?;
    assert!(obj_path.is_file());
    assert!(mtl_path.is_file());

    let actual = read_obj(&obj_path)?;
    assert!(actual.validate().is_ok());
    assert_writer_round_trip(&actual, &expected)?;

    let explicit = read_obj_with_encoding(&obj_path, Some(TextEncoding::Utf8))?;
    assert_writer_round_trip(&explicit, &expected)?;

    let obj_text = fs::read_to_string(&obj_path)?;
    let mtl_text = fs::read_to_string(&mtl_path)?;
    assert!(obj_text.contains("mtllib scene.mtl"));
    assert!(obj_text.contains("left-handed"));
    assert!(obj_text.contains("+X right, +Y up, +Z forward"));
    assert!(obj_text.contains("o Platform 月台"));
    assert!(obj_text.contains("g Platform 月台"));
    assert!(obj_text.contains("o object_1"));
    assert!(obj_text.contains("g object_1"));
    assert!(obj_text.contains("o 屋顶"));
    assert!(obj_text.contains("usemtl material_0"));
    assert!(obj_text.contains("usemtl material_1"));
    assert!(obj_text.contains("usemtl material_2"));
    assert!(mtl_text.contains("newmtl material_0"));
    assert!(mtl_text.contains("newmtl material_1"));
    assert!(mtl_text.contains("newmtl material_2"));
    assert!(mtl_text.contains("map_Kd \"textures/wood floor.png\""));
    assert!(mtl_text.contains("map_Ke textures/glow.png"));
    assert!(mtl_text.contains("map_d \"textures/alpha mask.png\""));
    assert!(mtl_text.contains("map_Kd tiles.png"));
    assert!(mtl_text.contains("map_Kd roof.png"));
    assert_eq!(obj_text.matches("\nf ").count(), 2 + 1 + 3);

    for banned in ["blender", "sketchup", "blockbench"] {
        assert!(!obj_text.to_ascii_lowercase().contains(banned));
        assert!(!mtl_text.to_ascii_lowercase().contains(banned));
    }

    let parsed_mtl = parse_mtl(&mtl_text, &mtl_path)?;
    assert_eq!(parsed_mtl.len(), 3);
    for (index, submesh) in expected.submeshes.iter().enumerate() {
        let entry = parsed_mtl
            .get(index)
            .ok_or_else(|| format!("missing parsed MTL entry {index}"))?;
        assert_eq!(entry.name, format!("material_{index}"));
        assert_eq!(entry.material, submesh.material, "MTL entry {index}");
    }
    Ok(())
}

#[test]
fn writer_preserves_native_left_handed_coordinates_and_winding() -> TestResult {
    let dir = tempfile::tempdir()?;
    let obj_path = dir.path().join("winding.obj");
    let a = DVec3::new(1.0, 2.0, 3.0);
    let b = DVec3::new(2.0, 2.0, 4.0);
    let c = DVec3::new(1.0, 3.0, 5.0);
    let normal = (b - a).cross(c - a).normalize();
    assert!(normal.z > 0.0);

    let mut submesh = SubMesh::new(Some("Winding".to_owned()));
    submesh.vertices = vec![
        Vertex::with_attributes(a, normal, DVec2::new(0.0, 0.0)),
        Vertex::with_attributes(b, normal, DVec2::new(1.0, 0.0)),
        Vertex::with_attributes(c, normal, DVec2::new(0.0, 1.0)),
    ];
    submesh.faces = vec![Face::triangle([0, 1, 2])];
    let mesh = Mesh::from_submeshes(vec![submesh]);

    write_obj(&obj_path, &mesh)?;
    let text = fs::read_to_string(&obj_path)?;
    assert!(text.contains("v 1 2 3\n"));
    assert!(text.contains("v 2 2 4\n"));
    assert!(text.contains("v 1 3 5\n"));
    assert!(text.contains("f 1/1/1 2/2/2 3/3/3\n"));
    // No Z axis was negated while writing.
    assert!(!text.contains("-3\n"));
    assert!(!text.contains("-4\n"));
    assert!(!text.contains("-5\n"));

    let read_back = read_obj(&obj_path)?;
    let submesh = read_back
        .submeshes
        .first()
        .ok_or("expected one read-back submesh")?;
    let read_triangles = triangles(submesh);
    let triangle = read_triangles
        .first()
        .ok_or("expected one read-back triangle")?;
    assert_eq!(triangle[0].position, a);
    assert_eq!(triangle[1].position, b);
    assert_eq!(triangle[2].position, c);
    assert!(triangle.iter().all(|corner| corner.position.z > 0.0));
    assert!(triangle.iter().all(|corner| corner.position.x > 0.0));
    // Corner order (winding) is unchanged, so the geometric normal matches the
    // authored +Z-facing normal instead of being reversed.
    let geometric = (triangle[1].position - triangle[0].position)
        .cross(triangle[2].position - triangle[0].position)
        .normalize();
    assert!((geometric - normal).length() < 1e-12);
    assert!(geometric.z > 0.0);
    assert!(triangle
        .iter()
        .all(|corner| (corner.normal - normal).length() < 1e-12));
    Ok(())
}

#[test]
fn zero_normals_are_replaced_by_valid_geometric_normals() -> TestResult {
    let dir = tempfile::tempdir()?;
    let obj_path = dir.path().join("zero_normals.obj");

    let mut submesh = SubMesh::new(Some("ZeroNormals".to_owned()));
    submesh.vertices = vec![
        vertex([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0]),
        vertex([1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.0, 0.0]),
        vertex([1.0, 1.0, 0.0], [0.0, 0.0, 0.0], [1.0, 1.0]),
        vertex([0.0, 1.0, 1.0], [0.0, 0.0, 0.0], [0.0, 1.0]),
    ];
    submesh.faces = vec![Face::quad([0, 1, 2, 3])];
    let mesh = Mesh::from_submeshes(vec![submesh]);
    let before = mesh.clone();
    assert!(mesh
        .submeshes
        .first()
        .is_some_and(|sm| sm.vertices.iter().all(|v| !v.has_normal())));

    write_obj(&obj_path, &mesh)?;
    // The source mesh is not modified by normal generation.
    assert_eq!(mesh, before);

    let text = fs::read_to_string(&obj_path)?;
    assert_eq!(
        text.lines().filter(|line| line.starts_with("vn ")).count(),
        2
    );
    assert!(text.contains("f 1/1/1 2/2/1 3/3/1\n"));
    assert!(text.contains("f 1/1/2 3/3/2 4/4/2\n"));

    let read_back = read_obj(&obj_path)?;
    assert!(read_back.validate().is_ok());
    let submesh = read_back
        .submeshes
        .first()
        .ok_or("expected one read-back submesh")?;
    assert_eq!(submesh.faces.len(), 2);
    assert_eq!(submesh.vertices.len(), 6);

    let first_normal = DVec3::new(1.0, 0.0, 0.0).cross(DVec3::new(1.0, 1.0, 0.0));
    let first_normal = first_normal / first_normal.length();
    let second_normal = DVec3::new(1.0, 1.0, 0.0).cross(DVec3::new(0.0, 1.0, 1.0));
    let second_normal = second_normal / second_normal.length();

    let read_triangles = triangles(submesh);
    let first = read_triangles
        .first()
        .ok_or("expected the first zero-normal triangle")?;
    let second = read_triangles
        .get(1)
        .ok_or("expected the second zero-normal triangle")?;
    for corner in first {
        assert!(corner.normal.is_finite());
        assert!((corner.normal.length() - 1.0).abs() < 1e-12);
        assert!((corner.normal - first_normal).length() < 1e-12);
    }
    for corner in second {
        assert!(corner.normal.is_finite());
        assert!((corner.normal.length() - 1.0).abs() < 1e-12);
        assert!((corner.normal - second_normal).length() < 1e-12);
    }
    // Corners shared by the two differently-oriented triangles must not share
    // one smooth normal or one vertex.
    assert!((first[0].normal - second[0].normal).length() > 0.1);
    assert_eq!(first[0].position, second[0].position);
    Ok(())
}

#[test]
fn degenerate_faces_get_valid_fallback_normals() -> TestResult {
    let dir = tempfile::tempdir()?;
    let obj_path = dir.path().join("degenerate.obj");

    let mut submesh = SubMesh::new(Some("Degenerate".to_owned()));
    submesh.vertices = vec![
        vertex([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0]),
        vertex([1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.5, 0.0]),
        vertex([2.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.0, 0.0]),
    ];
    submesh.faces = vec![Face::triangle([0, 1, 2])];
    let mesh = Mesh::from_submeshes(vec![submesh]);

    write_obj(&obj_path, &mesh)?;
    let read_back = read_obj(&obj_path)?;
    let submesh = read_back
        .submeshes
        .first()
        .ok_or("expected one read-back submesh")?;
    assert_eq!(submesh.faces.len(), 1);
    assert_eq!(submesh.vertices.len(), 3);
    for vertex in &submesh.vertices {
        assert!(vertex.normal.is_finite());
        assert!((vertex.normal.length() - 1.0).abs() < 1e-12);
        assert_eq!(vertex.normal, DVec3::new(0.0, 1.0, 0.0));
    }
    Ok(())
}

#[test]
fn missing_mtllib_and_undefined_material_are_diagnostics() -> TestResult {
    let dir = tempfile::tempdir()?;

    // Missing material library: parse diagnostic at the `mtllib` line.
    let missing_obj = dir.path().join("missing_mtl.obj");
    write_text(
        &missing_obj,
        "v 0 0 0\nmtllib does_not_exist.mtl\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
    )?;
    expect_parse_error(
        read_obj(&missing_obj),
        &missing_obj,
        2,
        "does_not_exist.mtl",
    )?;

    // Missing library also fails even when no material is referenced.
    let unreferenced_obj = dir.path().join("unreferenced_mtl.obj");
    write_text(
        &unreferenced_obj,
        "mtllib absent.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
    )?;
    expect_parse_error(
        read_obj(&unreferenced_obj),
        &unreferenced_obj,
        1,
        "absent.mtl",
    )?;

    // `usemtl` naming a material the libraries do not define.
    let obj_path = dir.path().join("undefined_material.obj");
    let mtl_path = dir.path().join("lib.mtl");
    write_text(&mtl_path, "newmtl present\nKd 1 1 1\n")?;
    write_text(
        &obj_path,
        "mtllib lib.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl ghost\nf 1 2 3\n",
    )?;
    expect_parse_error(read_obj(&obj_path), &obj_path, 5, "ghost")?;
    Ok(())
}

#[test]
fn invalid_face_indices_are_diagnostics_with_line_numbers() -> TestResult {
    let dir = tempfile::tempdir()?;
    let obj_path = dir.path().join("bad_indices.obj");
    let prefix = "\
v 0 0 0
v 1 0 0
v 0 1 0
vt 0 0
vt 1 0
vn 0 0 1
";
    let cases = [
        ("f 1 2 9", "out of range"),
        ("f 0 1 2", "1-based"),
        ("f -4 1 2", "out of range"),
        ("f 1/3 2/1 3/1", "out of range"),
        ("f 1//2 2//1 3//1", "out of range"),
        ("f 1/x 2 3", "invalid texture coordinate index"),
        ("f 1/2/3/4 2 3", "malformed face vertex"),
        ("f 1 2", "at least three corners"),
    ];
    for (face_line, needle) in cases {
        let text = format!("{prefix}{face_line}\n");
        expect_parse_error(parse_obj(&text, &obj_path), &obj_path, 7, needle)?;
    }

    // A valid face mixing absolute and negative relative indices still parses.
    let valid = format!("{prefix}f 1/1/1 -2/-2/-1 -1/-1/-1\n");
    let mesh = parse_obj(&valid, &obj_path)?;
    assert_eq!(mesh.triangle_count(), 1);
    Ok(())
}

#[test]
fn malformed_geometry_and_mtl_are_diagnostics() -> TestResult {
    let dir = tempfile::tempdir()?;
    let obj_path = dir.path().join("malformed.obj");

    expect_parse_error(
        parse_obj("v 0 0 0\nv 1 2\n", &obj_path),
        &obj_path,
        2,
        "requires at least 3",
    )?;
    expect_parse_error(
        parse_obj("v 1 2 x\n", &obj_path),
        &obj_path,
        1,
        "invalid number",
    )?;
    expect_parse_error(
        parse_obj("v 0 0 0\nv NaN 1 1\n", &obj_path),
        &obj_path,
        2,
        "non-finite",
    )?;
    expect_parse_error(
        parse_obj("v 0 0 0\nvt\n", &obj_path),
        &obj_path,
        2,
        "requires at least 1",
    )?;
    expect_parse_error(
        parse_obj("f 1 2 3\n", &obj_path),
        &obj_path,
        1,
        "out of range",
    )?;

    let mtl_path = dir.path().join("bad.mtl");
    expect_parse_error(
        parse_mtl("Kd 1 1 1\n", &mtl_path),
        &mtl_path,
        1,
        "before any `newmtl`",
    )?;
    expect_parse_error(
        parse_mtl("newmtl x\nKd 1 2\n", &mtl_path),
        &mtl_path,
        2,
        "Kd",
    )?;
    expect_parse_error(
        parse_mtl("newmtl\n", &mtl_path),
        &mtl_path,
        1,
        "material name",
    )?;
    expect_parse_error(
        parse_mtl("newmtl x\nmap_Kd -s 1\n", &mtl_path),
        &mtl_path,
        2,
        "texture file path",
    )?;
    // A full set of numeric option arguments with no file name is still an
    // error rather than a texture named `1`.
    expect_parse_error(
        parse_mtl("newmtl x\nmap_Kd -s 1 1 1\n", &mtl_path),
        &mtl_path,
        2,
        "texture file path",
    )?;

    // MTL diagnostics reached through an OBJ point at the MTL file and line.
    let mtl_ref_path = dir.path().join("ref.mtl");
    write_text(&mtl_ref_path, "newmtl ok\nKd 1 2\n")?;
    let ref_obj_path = dir.path().join("ref.obj");
    write_text(
        &ref_obj_path,
        "mtllib ref.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl ok\nf 1 2 3\n",
    )?;
    expect_parse_error(read_obj(&ref_obj_path), &mtl_ref_path, 2, "Kd")?;
    Ok(())
}

#[test]
fn reading_a_missing_obj_is_an_io_error() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("does-not-exist.obj");
    match read_obj(&path) {
        Err(FormatError::Io {
            path: reported,
            source,
        }) => {
            assert_eq!(reported, path);
            assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
        }
        Err(other) => return Err(format!("expected FormatError::Io, got {other:?}").into()),
        Ok(_) => return Err("expected an error for a missing OBJ".into()),
    }
    match read_obj_with_encoding(&path, Some(TextEncoding::Utf8)) {
        Err(FormatError::Io { path: reported, .. }) => assert_eq!(reported, path),
        other => return Err(format!("expected FormatError::Io, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn mtl_defaults_overrides_and_map_options() -> TestResult {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("materials.mtl");
    let text = "\
# comment
newmtl full
Kd 1 0.5 0
Ke 0.1 0.2 0.3
d 0.25 -halo
map_Kd -s 1 1 1 -clamp on \"textures\\wood floor.png\"
map_Ke -o -0.5 -0.5 textures/glow.png
map_D textures/mask.png
newmtl tr
Tr 0.25
newmtl negd
d -0.5
newmtl defaults
map_Kd map.tga
newmtl clamped
Kd -0.5 2 0.5
newmtl hashmap
map_Kd \"textures/wood #1.png\"
newmtl override
Kd 1 0 0
newmtl override
Kd 0 0 1
";
    let materials: Vec<MtlMaterial> = parse_mtl(text, &path)?;
    assert_eq!(materials.len(), 7);

    let full = materials
        .iter()
        .find(|entry| entry.name == "full")
        .ok_or("missing `full` material")?;
    assert_eq!(full.material.color, [255, 128, 0, 64]);
    assert_eq!(full.material.emissive_color, [26, 51, 77]);
    assert_eq!(
        full.material.daytime_texture.as_deref(),
        Some("textures/wood floor.png")
    );
    assert_eq!(
        full.material.emissive_texture.as_deref(),
        Some("textures/glow.png")
    );
    assert_eq!(
        full.material.opacity_texture.as_deref(),
        Some("textures/mask.png")
    );
    assert_eq!(full.material.blend_mode, BlendMode::Normal);

    let tr = materials
        .iter()
        .find(|entry| entry.name == "tr")
        .ok_or("missing `tr` material")?;
    assert_eq!(tr.material.color, [255, 255, 255, 191]);
    assert_eq!(tr.material.emissive_color, [0, 0, 0]);
    assert_eq!(tr.material.daytime_texture, None);

    let negd = materials
        .iter()
        .find(|entry| entry.name == "negd")
        .ok_or("missing `negd` material")?;
    assert_eq!(negd.material.color, [255, 255, 255, 128]);

    let defaults = materials
        .iter()
        .find(|entry| entry.name == "defaults")
        .ok_or("missing `defaults` material")?;
    assert_eq!(defaults.material.color, [255, 255, 255, 255]);
    assert_eq!(defaults.material.emissive_color, [0, 0, 0]);
    assert_eq!(
        defaults.material.daytime_texture.as_deref(),
        Some("map.tga")
    );
    assert_eq!(defaults.material.emissive_texture, None);
    assert_eq!(defaults.material.opacity_texture, None);
    assert_eq!(defaults.material.nighttime_texture, None);
    assert_eq!(defaults.material.transparent_color, None);

    let clamped = materials
        .iter()
        .find(|entry| entry.name == "clamped")
        .ok_or("missing `clamped` material")?;
    assert_eq!(clamped.material.color, [0, 255, 128, 255]);

    // A `#` inside a quoted map path is part of the file name, not a comment.
    let hashmap = materials
        .iter()
        .find(|entry| entry.name == "hashmap")
        .ok_or("missing `hashmap` material")?;
    assert_eq!(
        hashmap.material.daytime_texture.as_deref(),
        Some("textures/wood #1.png")
    );
    assert_eq!(hashmap.material.color, [255, 255, 255, 255]);

    // Duplicate `newmtl` names keep only the last definition.
    assert_eq!(
        materials
            .iter()
            .filter(|entry| entry.name == "override")
            .count(),
        1
    );
    let overridden = materials
        .iter()
        .find(|entry| entry.name == "override")
        .ok_or("missing `override` material")?;
    assert_eq!(overridden.material.color, [0, 0, 255, 255]);
    Ok(())
}

#[test]
fn mtllib_handles_multiple_names_spaces_and_case() -> TestResult {
    let dir = tempfile::tempdir()?;
    let materials_dir = dir.path().join("Materials");
    fs::create_dir_all(&materials_dir)?;
    write_text(
        &materials_dir.join("One.MTL"),
        "newmtl from_one\nKd 1 0 0\n",
    )?;
    write_text(
        &materials_dir.join("Two.mtl"),
        "newmtl from_two\nKd 0 1 0\n",
    )?;
    write_text(
        &dir.path().join("my materials.mtl"),
        "newmtl spaced\nKd 0 0 1\n",
    )?;
    write_text(
        &dir.path().join("quoted lib.mtl"),
        "newmtl quoted\nKd 0.5 0.5 0.5\n",
    )?;

    // Multiple libraries, backslash path, and authored case differing from disk.
    let combined_path = dir.path().join("combined.obj");
    write_text(
        &combined_path,
        "\
mtllib materials\\one.mtl Materials/Two.mtl
v 0 0 0
v 1 0 0
v 0 1 0
usemtl from_one
f 1 2 3
usemtl from_two
f 1 2 3
",
    )?;
    let mesh = read_obj(&combined_path)?;
    assert_eq!(mesh.submeshes.len(), 2);
    let first = mesh.submeshes.first().ok_or("missing first submesh")?;
    let second = mesh.submeshes.get(1).ok_or("missing second submesh")?;
    assert_eq!(first.name, None);
    assert_eq!(first.material.color, [255, 0, 0, 255]);
    assert_eq!(second.material.color, [0, 255, 0, 255]);
    assert_eq!(first.provenance.builder_index, 0);
    assert_eq!(first.provenance.material_index, 0);
    assert_eq!(first.provenance.first_line, 5);
    assert_eq!(first.provenance.last_line, 6);
    assert_eq!(second.provenance.builder_index, 0);
    assert_eq!(second.provenance.material_index, 1);
    assert_eq!(second.provenance.first_line, 7);
    assert_eq!(second.provenance.last_line, 8);

    // An unquoted file name containing spaces resolves as one library.
    let spaced_path = dir.path().join("spaced.obj");
    write_text(
        &spaced_path,
        "mtllib my materials.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl spaced\nf 1 2 3\n",
    )?;
    let mesh = read_obj(&spaced_path)?;
    let submesh = mesh.submeshes.first().ok_or("missing spaced submesh")?;
    assert_eq!(submesh.material.color, [0, 0, 255, 255]);

    // A quoted file name containing spaces resolves as one library too.
    let quoted_path = dir.path().join("quoted.obj");
    write_text(
        &quoted_path,
        "mtllib \"quoted lib.mtl\"\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl quoted\nf 1 2 3\n",
    )?;
    let mesh = read_obj(&quoted_path)?;
    let submesh = mesh.submeshes.first().ok_or("missing quoted submesh")?;
    assert_eq!(submesh.material.color, [128, 128, 128, 255]);
    Ok(())
}

#[test]
fn unicode_names_round_trip_as_utf8_without_bom() -> TestResult {
    let dir = tempfile::tempdir()?;
    let obj_path = dir.path().join("unicode.obj");
    let mesh = named_mesh("香港站 月台", "textures/月台.png");

    write_obj(&obj_path, &mesh)?;
    let obj_bytes = fs::read(&obj_path)?;
    assert!(!obj_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    let obj_text = std::str::from_utf8(&obj_bytes)?;
    assert!(obj_text.contains("香港站 月台"));
    let mtl_bytes = fs::read(dir.path().join("unicode.mtl"))?;
    assert!(!mtl_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    assert!(std::str::from_utf8(&mtl_bytes)?.contains("textures/月台.png"));

    let read_back = read_obj(&obj_path)?;
    assert_writer_round_trip(&read_back, &mesh)?;

    // A UTF-8 BOM on input is accepted and stripped.
    let bom_bytes = bve_core::encode_text(obj_text, TextEncoding::Utf8Bom)?;
    assert!(bom_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    let bom_path = dir.path().join("bom.obj");
    fs::write(&bom_path, &bom_bytes)?;
    let from_bom = read_obj(&bom_path)?;
    assert_writer_round_trip(&from_bom, &mesh)?;
    Ok(())
}

#[test]
fn legacy_encodings_round_trip_and_reject_unrepresentable_text() -> TestResult {
    let dir = tempfile::tempdir()?;

    // Big5-HKSCS: explicit encoding applies to the OBJ and its MTL alike.
    let big5_path = dir.path().join("big5.obj");
    let big5_mesh = named_mesh("香港站月台", "textures/月台.png");
    write_obj_with_encoding(&big5_path, &big5_mesh, TextEncoding::Big5)?;
    let big5_obj_bytes = fs::read(&big5_path)?;
    let decoded_obj = bve_core::decode_bytes_as(&big5_obj_bytes, TextEncoding::Big5);
    assert!(!decoded_obj.had_errors);
    assert!(decoded_obj.text.contains("香港站月台"));
    let big5_mtl_bytes = fs::read(dir.path().join("big5.mtl"))?;
    let decoded_mtl = bve_core::decode_bytes_as(&big5_mtl_bytes, TextEncoding::Big5);
    assert!(!decoded_mtl.had_errors);
    assert!(decoded_mtl.text.contains("textures/月台.png"));

    assert_writer_round_trip(
        &read_obj_with_encoding(&big5_path, Some(TextEncoding::Big5))?,
        &big5_mesh,
    )?;
    assert_writer_round_trip(&read_obj(&big5_path)?, &big5_mesh)?;

    // Shift-JIS with kana: explicit and auto-detected reads both round-trip.
    let sjis_path = dir.path().join("sjis.obj");
    let sjis_mesh = named_mesh("駅のホーム", "textures/ホーム.png");
    write_obj_with_encoding(&sjis_path, &sjis_mesh, TextEncoding::ShiftJis)?;
    assert_writer_round_trip(
        &read_obj_with_encoding(&sjis_path, Some(TextEncoding::ShiftJis))?,
        &sjis_mesh,
    )?;
    assert_writer_round_trip(&read_obj(&sjis_path)?, &sjis_mesh)?;

    // Auto-detection applies to the OBJ and the MTL independently: Big5 OBJ
    // text with a UTF-8 MTL library still resolves.
    let mixed_path = dir.path().join("mixed_encoding.obj");
    write_obj_with_encoding(&mixed_path, &big5_mesh, TextEncoding::Big5)?;
    let utf8_mtl = decoded_mtl.text.as_bytes();
    fs::write(dir.path().join("mixed_encoding.mtl"), utf8_mtl)?;
    assert_writer_round_trip(&read_obj(&mixed_path)?, &big5_mesh)?;

    // Unrepresentable characters in an OBJ name are an encoding diagnostic.
    let bad_path = dir.path().join("emoji.obj");
    let bad_mesh = named_mesh("Station 🚉", "textures/track.png");
    match write_obj_with_encoding(&bad_path, &bad_mesh, TextEncoding::ShiftJis) {
        Err(FormatError::Encoding { path, message }) => {
            assert_eq!(path, bad_path);
            assert!(message.contains("Shift-JIS"));
        }
        other => return Err(format!("expected encoding error, got {other:?}").into()),
    }
    // The failed OBJ preflight happened before either file was written.
    assert!(!bad_path.exists());
    assert!(!dir.path().join("emoji.mtl").exists());

    // Unrepresentable characters in an MTL texture path report the MTL file.
    let bad_mtl_path = dir.path().join("emoji_mtl.obj");
    let bad_mtl_mesh = named_mesh("Station", "textures/🚉.png");
    match write_obj_with_encoding(&bad_mtl_path, &bad_mtl_mesh, TextEncoding::Big5) {
        Err(FormatError::Encoding { path, .. }) => {
            assert_eq!(path, dir.path().join("emoji_mtl.mtl"));
        }
        other => return Err(format!("expected encoding error, got {other:?}").into()),
    }
    assert!(!bad_mtl_path.exists());
    assert!(!dir.path().join("emoji_mtl.mtl").exists());
    Ok(())
}

#[test]
fn obj_output_defaults_names_and_is_deterministic() -> TestResult {
    let mut named = SubMesh::new(Some("Named".to_owned()));
    named.vertices = vec![
        vertex([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0]),
        vertex([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0]),
        vertex([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0]),
    ];
    named.faces = vec![Face::triangle([0, 1, 2])];

    let mut unnamed = SubMesh::new(None);
    unnamed.vertices = named.vertices.clone();
    unnamed.faces = vec![Face::triangle([0, 1, 2])];

    let mut blank = SubMesh::new(Some("   ".to_owned()));
    blank.vertices = named.vertices.clone();
    blank.faces = vec![Face::triangle([0, 1, 2])];
    blank.material.color = [1, 2, 3, 4];

    let mesh = Mesh::from_submeshes(vec![named, unnamed, blank]);
    let output = serialize_obj(&mesh);

    assert_eq!(output.mtl_file_name, "material.mtl");
    assert!(output.obj.contains("mtllib material.mtl"));
    assert!(output.obj.contains("\no Named\n"));
    assert!(output.obj.contains("\ng Named\n"));
    assert!(output.obj.contains("\no object_1\n"));
    assert!(output.obj.contains("\ng object_1\n"));
    assert!(output.obj.contains("\no object_2\n"));
    for index in 0..3 {
        assert!(output.obj.contains(&format!("usemtl material_{index}")));
        assert!(output.mtl.contains(&format!("newmtl material_{index}")));
    }
    assert_eq!(output.mtl.matches("newmtl material_").count(), 3);
    assert!(output.obj.contains("left-handed"));
    assert!(output.obj.contains("+Z forward"));

    let combined = format!("{}\n{}", output.obj, output.mtl).to_ascii_lowercase();
    for banned in ["blender", "sketchup", "blockbench"] {
        assert!(!combined.contains(banned));
    }
    assert_eq!(serialize_obj(&mesh), output);

    // Empty meshes serialize to headers and read back as empty meshes.
    let empty_output = serialize_obj(&Mesh::default());
    assert_eq!(empty_output.mtl_file_name, "material.mtl");
    assert!(empty_output.obj.contains("mtllib material.mtl"));
    assert!(!empty_output.mtl.contains("newmtl"));

    let dir = tempfile::tempdir()?;
    let empty_path = dir.path().join("empty.obj");
    write_obj(&empty_path, &Mesh::default())?;
    let empty_read = read_obj(&empty_path)?;
    assert!(empty_read.is_empty());
    assert!(dir.path().join("empty.mtl").is_file());
    Ok(())
}

#[test]
fn writer_rejects_invalid_meshes_before_writing() -> TestResult {
    let dir = tempfile::tempdir()?;
    let obj_path = dir.path().join("invalid.obj");
    let mtl_path = dir.path().join("invalid.mtl");

    let mut submesh = SubMesh::new(Some("Broken".to_owned()));
    submesh.vertices = vec![
        vertex([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0]),
        vertex([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0]),
        vertex([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0]),
    ];
    submesh.faces = vec![Face::triangle([0, 1, 7])];
    let mesh = Mesh::from_submeshes(vec![submesh]);

    match write_obj(&obj_path, &mesh) {
        Err(FormatError::InvalidData { message }) => {
            assert!(message.contains("references vertex 7"));
        }
        other => return Err(format!("expected InvalidData, got {other:?}").into()),
    }
    assert!(!obj_path.exists());
    assert!(!mtl_path.exists());

    // The infallible serializer skips the bad triangle instead of panicking.
    let output = serialize_obj(&mesh);
    assert!(output.obj.contains("o Broken"));
    assert!(!output.obj.contains("\nf "));

    // Non-finite attributes and short polygons are rejected before writing too.
    let mut nan_submesh = SubMesh::new(Some("NaN".to_owned()));
    nan_submesh.vertices = vec![
        vertex([f64::NAN, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0]),
        vertex([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0]),
        vertex([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0]),
    ];
    nan_submesh.faces = vec![Face::triangle([0, 1, 2])];
    let nan_mesh = Mesh::from_submeshes(vec![nan_submesh]);
    let nan_path = dir.path().join("nan.obj");
    match write_obj(&nan_path, &nan_mesh) {
        Err(FormatError::InvalidData { message }) => {
            assert!(message.contains("non-finite"));
        }
        other => return Err(format!("expected InvalidData, got {other:?}").into()),
    }
    assert!(!nan_path.exists());

    let mut short_submesh = SubMesh::new(Some("Short".to_owned()));
    short_submesh.vertices = vec![
        vertex([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0]),
        vertex([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0]),
    ];
    short_submesh.faces = vec![Face::new(vec![0, 1])];
    let short_mesh = Mesh::from_submeshes(vec![short_submesh]);
    let short_path = dir.path().join("short.obj");
    match write_obj(&short_path, &short_mesh) {
        Err(FormatError::InvalidData { message }) => {
            assert!(message.contains("fewer than three"));
        }
        other => return Err(format!("expected InvalidData, got {other:?}").into()),
    }
    assert!(!short_path.exists());
    Ok(())
}

#[test]
fn repeated_identical_group_and_material_do_not_split_batches() -> TestResult {
    let dir = tempfile::tempdir()?;
    write_text(&dir.path().join("repeat.mtl"), "newmtl mat\nKd 1 1 1\n")?;
    let source = "\
mtllib repeat.mtl
g same
usemtl mat
v 0 0 0
v 1 0 0
v 0 1 0
f 1 2 3
g same
usemtl mat
v 0 0 1
v 1 0 1
v 0 1 1
f 4 5 6
";
    let mesh = parse_obj(source, &dir.path().join("repeat.obj"))?;
    assert_eq!(mesh.submeshes.len(), 1);
    let submesh = &mesh.submeshes[0];
    assert_eq!(submesh.faces.len(), 2);
    assert_eq!(submesh.name.as_deref(), Some("same"));
    assert_eq!(submesh.provenance.builder_index, 0);
    assert_eq!(submesh.provenance.material_index, 0);
    assert_eq!(submesh.material.daytime_texture, None);
    assert_eq!(submesh.material.color, [255, 255, 255, 255]);
    Ok(())
}
