//! Integration tests for the mesh editing primitives in `bve_mesh_ops::edit`.
//!
//! Coverage: selection resolution and validation, affine transforms with
//! pivots and inverse-transpose normals, reflection winding, Newell normals,
//! area-weighted normal recomputation, flipping, double-sided toggling, planar
//! and box UV projection, UV edit operations, and the procedural box, plane,
//! and cylinder primitives.

use std::collections::{BTreeSet, HashSet};

use bve_formats::mesh::{
    BuilderProvenance, Face, Material, Mesh, MeshSourceFormat, SubMesh, Vertex,
};
use bve_mesh_ops::edit::{
    create_box, create_cylinder, create_plane, face_normal, flip_faces, offset_uv, project_box_uv,
    project_planar_uv, recompute_normals, rotate, scale, scale_uv, set_double_sided, set_uv,
    toggle_double_sided, translate, FaceId, ProjectionAxis, Selection, VertexId,
};
use bve_mesh_ops::MeshOpError;
use glam::{DVec2, DVec3};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const EPS: f64 = 1e-9;

fn approx_scalar(actual: f64, expected: f64, context: &str) {
    assert!(
        (actual - expected).abs() <= EPS,
        "{context}: expected {expected}, got {actual}"
    );
}

fn approx_vec3(actual: DVec3, expected: DVec3, context: &str) {
    assert!(
        (actual - expected).length() <= EPS,
        "{context}: expected {expected:?}, got {actual:?}"
    );
}

fn approx_vec2(actual: DVec2, expected: DVec2, context: &str) {
    assert!(
        (actual - expected).length() <= EPS,
        "{context}: expected {expected:?}, got {actual:?}"
    );
}

fn assert_invalid<T: std::fmt::Debug>(result: Result<T, MeshOpError>, context: &str) {
    match result {
        Err(MeshOpError::InvalidData { .. }) => {}
        other => panic!("{context}: expected MeshOpError::InvalidData, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Test mesh builders
// ---------------------------------------------------------------------------

/// A vertex with the supplied position and normal and a zero UV.
fn at(position: DVec3, normal: DVec3) -> Vertex {
    Vertex::with_attributes(position, normal, DVec2::ZERO)
}

/// Builds a test submesh with the default material and provenance.
fn test_submesh(vertices: Vec<Vertex>, faces: Vec<Face>) -> SubMesh {
    SubMesh {
        name: None,
        vertices,
        faces,
        material: Material::default(),
        provenance: BuilderProvenance::default(),
    }
}

fn custom_material() -> Material {
    Material {
        color: [10, 20, 30, 200],
        emissive_color: [1, 2, 3],
        daytime_texture: Some("texture.png".to_string()),
        nighttime_texture: Some("night.png".to_string()),
        transparent_color: Some([4, 5, 6]),
        ..Material::default()
    }
}

fn select_submesh_only(submesh: usize) -> Selection {
    let mut selection = Selection::new();
    selection.select_submesh(submesh);
    selection
}

fn select_face_only(submesh: usize, face: usize) -> Selection {
    let mut selection = Selection::new();
    selection.select_face(submesh, face);
    selection
}

fn select_vertex_only(submesh: usize, vertex: usize) -> Selection {
    let mut selection = Selection::new();
    selection.select_vertex(submesh, vertex);
    selection
}

/// A mesh with two submeshes:
/// * submesh 0: four vertices in the XY plane (0,0), (1,0), (0,1), (1,1),
///   two triangles with normal +Z, four vertices;
/// * submesh 1: three vertices in the YZ plane at x = 5, one triangle with
///   normal +X.
fn two_submesh_mesh() -> Mesh {
    let first = test_submesh(
        vec![
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::Z),
            at(DVec3::new(1.0, 0.0, 0.0), DVec3::Z),
            at(DVec3::new(0.0, 1.0, 0.0), DVec3::Z),
            at(DVec3::new(1.0, 1.0, 0.0), DVec3::Z),
        ],
        vec![Face::triangle([0, 1, 2]), Face::triangle([1, 3, 2])],
    );
    let second = test_submesh(
        vec![
            at(DVec3::new(5.0, 0.0, 0.0), DVec3::X),
            at(DVec3::new(5.0, 1.0, 0.0), DVec3::X),
            at(DVec3::new(5.0, 0.0, 1.0), DVec3::X),
        ],
        vec![Face::triangle([0, 1, 2])],
    );
    Mesh::from_submeshes(vec![first, second])
}

fn cube_mesh() -> Result<Mesh, Box<dyn std::error::Error>> {
    Ok(Mesh::from_submeshes(vec![create_box(
        DVec3::splat(2.0),
        Material::default(),
    )?]))
}

/// Two triangles sharing vertex 0 and face 0's edge:
/// * `[0, 1, 2]` lies in the XY plane and faces +Z (Newell vector `(0, 0, 1)`,
///   area 0.5);
/// * `[0, 3, 4]` lies in the XZ plane and faces +Y (Newell vector `(0, 4, 0)`,
///   area 2).
///
/// Vertices carry distinctive junk normals so tests can detect whenever a
/// normal is left untouched.
fn tent_mesh() -> Mesh {
    let vertices = vec![
        at(DVec3::new(0.0, 0.0, 0.0), DVec3::new(9.0, 9.0, 9.0)),
        at(DVec3::new(1.0, 0.0, 0.0), DVec3::new(8.0, 8.0, 8.0)),
        at(DVec3::new(0.0, 1.0, 0.0), DVec3::new(7.0, 7.0, 7.0)),
        at(DVec3::new(0.0, 0.0, 2.0), DVec3::new(6.0, 6.0, 6.0)),
        at(DVec3::new(2.0, 0.0, 0.0), DVec3::new(5.0, 5.0, 5.0)),
    ];
    let faces = vec![Face::triangle([0, 1, 2]), Face::triangle([0, 3, 4])];
    Mesh::from_submeshes(vec![test_submesh(vertices, faces)])
}

/// Expected area-weighted smooth normal at vertex 0 of [`tent_mesh`].
fn tent_shared_normal() -> DVec3 {
    DVec3::new(0.0, 4.0, 1.0).normalize()
}

/// Mesh used by planar UV projection tests. Submesh 0 has four vertices at
/// known positions; submesh 1 has a triangle whose UVs must stay untouched.
fn projection_mesh() -> Mesh {
    let first = test_submesh(
        vec![
            Vertex::with_attributes(DVec3::new(1.0, 2.0, 3.0), DVec3::Z, DVec2::new(0.1, 0.2)),
            Vertex::with_attributes(DVec3::new(-2.0, 4.0, -5.0), DVec3::Z, DVec2::new(0.3, 0.4)),
            Vertex::with_attributes(DVec3::new(0.0, 0.0, 0.0), DVec3::Z, DVec2::new(0.5, 0.6)),
            Vertex::with_attributes(DVec3::new(0.5, -1.5, 2.25), DVec3::Z, DVec2::new(0.7, 0.8)),
        ],
        vec![Face::quad([0, 1, 2, 3])],
    );
    let second = test_submesh(
        vec![
            Vertex::with_attributes(DVec3::new(7.0, 8.0, 9.0), DVec3::Z, DVec2::new(0.25, 0.75)),
            Vertex::with_attributes(DVec3::new(8.0, 8.0, 9.0), DVec3::Z, DVec2::new(0.25, 0.75)),
            Vertex::with_attributes(DVec3::new(7.0, 9.0, 9.0), DVec3::Z, DVec2::new(0.25, 0.75)),
        ],
        vec![Face::triangle([0, 1, 2])],
    );
    Mesh::from_submeshes(vec![first, second])
}

fn mesh_vertex(
    mesh: &Mesh,
    submesh: usize,
    vertex: usize,
) -> Result<&Vertex, Box<dyn std::error::Error>> {
    mesh.submeshes
        .get(submesh)
        .ok_or_else(|| format!("missing submesh {submesh}"))?
        .vertices
        .get(vertex)
        .ok_or_else(|| format!("missing vertex {submesh}:{vertex}").into())
}

fn mesh_face(
    mesh: &Mesh,
    submesh: usize,
    face: usize,
) -> Result<&Face, Box<dyn std::error::Error>> {
    mesh.submeshes
        .get(submesh)
        .ok_or_else(|| format!("missing submesh {submesh}"))?
        .faces
        .get(face)
        .ok_or_else(|| format!("missing face {submesh}:{face}").into())
}

// ---------------------------------------------------------------------------
// Selection behaviour and validation
// ---------------------------------------------------------------------------

#[test]
fn selection_builders_getters_and_deselect() {
    let mut selection = Selection::new();
    assert!(selection.is_empty());
    assert_eq!(selection, Selection::default());
    assert_eq!(selection.submeshes().count(), 0);
    assert_eq!(selection.faces().count(), 0);
    assert_eq!(selection.vertices().count(), 0);

    selection
        .select_submesh(2)
        .select_face(1, 3)
        .select_vertex(0, 4)
        .select_face(1, 3)
        .select_vertex(0, 4);
    assert!(!selection.is_empty());
    assert_eq!(selection.submeshes().collect::<Vec<_>>(), vec![2]);
    assert_eq!(
        selection.faces().collect::<Vec<_>>(),
        vec![FaceId::new(1, 3)]
    );
    assert_eq!(
        selection.vertices().collect::<Vec<_>>(),
        vec![VertexId::new(0, 4)]
    );

    // Getters iterate in ascending order regardless of insertion order.
    selection
        .select_submesh(0)
        .select_submesh(1)
        .select_face(0, 2)
        .select_face(0, 1);
    assert_eq!(selection.submeshes().collect::<Vec<_>>(), vec![0, 1, 2]);
    assert_eq!(
        selection.faces().collect::<Vec<_>>(),
        vec![FaceId::new(0, 1), FaceId::new(0, 2), FaceId::new(1, 3)]
    );

    selection.deselect_submesh(2).deselect_face(1, 3);
    assert_eq!(selection.submeshes().collect::<Vec<_>>(), vec![0, 1]);
    assert_eq!(
        selection.faces().collect::<Vec<_>>(),
        vec![FaceId::new(0, 1), FaceId::new(0, 2)]
    );

    selection.deselect_vertex(0, 4);
    assert_eq!(selection.vertices().count(), 0);
    assert!(!selection.is_empty());

    selection.clear();
    assert!(selection.is_empty());
    assert_eq!(selection.submeshes().count(), 0);
    assert_eq!(selection.faces().count(), 0);
    assert_eq!(selection.vertices().count(), 0);

    // Ids are ordered and hashable so callers can keep them in sets.
    let mut ordered = BTreeSet::new();
    ordered.insert(FaceId::new(1, 0));
    ordered.insert(FaceId::new(0, 2));
    ordered.insert(FaceId::new(1, 0));
    assert_eq!(
        ordered.into_iter().collect::<Vec<_>>(),
        vec![FaceId::new(0, 2), FaceId::new(1, 0)]
    );
    let mut hashed = HashSet::new();
    hashed.insert(VertexId::new(2, 1));
    assert!(hashed.contains(&VertexId::new(2, 1)));
    assert!(!hashed.contains(&VertexId::new(1, 2)));
    assert!(FaceId::new(0, 0) < FaceId::new(0, 1));
    assert!(VertexId::new(0, 9) < VertexId::new(1, 0));
}

#[test]
fn selection_all_selects_everything() -> TestResult {
    let mesh = two_submesh_mesh();
    let all = Selection::all(&mesh);
    assert_eq!(all.submeshes().collect::<Vec<_>>(), vec![0, 1]);
    assert_eq!(
        all.faces().collect::<Vec<_>>(),
        vec![FaceId::new(0, 0), FaceId::new(0, 1), FaceId::new(1, 0)]
    );
    assert_eq!(
        all.vertices().collect::<Vec<_>>(),
        vec![
            VertexId::new(0, 0),
            VertexId::new(0, 1),
            VertexId::new(0, 2),
            VertexId::new(0, 3),
            VertexId::new(1, 0),
            VertexId::new(1, 1),
            VertexId::new(1, 2),
        ]
    );
    assert_eq!(all.resolve_faces(&mesh)?.len(), mesh.face_count());
    assert_eq!(all.resolve_vertices(&mesh)?.len(), mesh.vertex_count());

    assert!(Selection::all(&Mesh::default()).is_empty());
    // An empty submesh is still a submesh: `all` selects its index, but it
    // contributes no faces or vertices.
    let empty_submeshes = Selection::all(&Mesh::from_submeshes(vec![SubMesh::new(None)]));
    assert_eq!(empty_submeshes.submeshes().collect::<Vec<_>>(), vec![0]);
    assert_eq!(empty_submeshes.faces().count(), 0);
    assert_eq!(empty_submeshes.vertices().count(), 0);
    Ok(())
}

#[test]
fn selection_resolution_expands_submeshes_faces_and_vertices() -> TestResult {
    let mesh = two_submesh_mesh();

    // A selected submesh implies all of its faces and vertices.
    let submesh = select_submesh_only(0);
    assert_eq!(
        submesh.resolve_faces(&mesh)?,
        BTreeSet::from([FaceId::new(0, 0), FaceId::new(0, 1)])
    );
    assert_eq!(
        submesh.resolve_vertices(&mesh)?,
        BTreeSet::from([
            VertexId::new(0, 0),
            VertexId::new(0, 1),
            VertexId::new(0, 2),
            VertexId::new(0, 3),
        ])
    );

    // A selected face implies its vertices (and no other faces).
    let face = select_face_only(1, 0);
    assert_eq!(
        face.resolve_faces(&mesh)?,
        BTreeSet::from([FaceId::new(1, 0)])
    );
    assert_eq!(
        face.resolve_vertices(&mesh)?,
        BTreeSet::from([
            VertexId::new(1, 0),
            VertexId::new(1, 1),
            VertexId::new(1, 2),
        ])
    );

    // A selected vertex applies directly and implies no faces.
    let vertex = select_vertex_only(0, 3);
    assert!(vertex.resolve_faces(&mesh)?.is_empty());
    assert_eq!(
        vertex.resolve_vertices(&mesh)?,
        BTreeSet::from([VertexId::new(0, 3)])
    );

    // Union of all three is additive.
    let mut combined = Selection::new();
    combined
        .select_submesh(0)
        .select_face(1, 0)
        .select_vertex(1, 2);
    assert_eq!(
        combined.resolve_faces(&mesh)?,
        BTreeSet::from([FaceId::new(0, 0), FaceId::new(0, 1), FaceId::new(1, 0),])
    );
    assert_eq!(combined.resolve_vertices(&mesh)?.len(), 7);
    assert!(combined
        .resolve_vertices(&mesh)?
        .contains(&VertexId::new(1, 2)));
    assert_eq!(
        combined.resolve_faces(&mesh)?,
        combined.resolve_faces(&mesh)?
    );

    // An empty selection resolves to empty sets.
    assert!(Selection::new().resolve_faces(&mesh)?.is_empty());
    assert!(Selection::new().resolve_vertices(&mesh)?.is_empty());
    Ok(())
}

#[test]
fn selection_resolution_is_additive_after_deselect() -> TestResult {
    let mesh = two_submesh_mesh();

    // `deselect_*` only removes explicit entries; implied coverage remains
    // while the parent submesh is selected.
    let mut selection = select_submesh_only(0);
    selection.deselect_face(0, 0).deselect_vertex(0, 0);
    assert!(selection.resolve_faces(&mesh)?.contains(&FaceId::new(0, 0)));
    assert!(selection
        .resolve_vertices(&mesh)?
        .contains(&VertexId::new(0, 0)));

    selection.deselect_submesh(0);
    assert!(selection.is_empty());
    assert!(selection.resolve_faces(&mesh)?.is_empty());
    assert!(selection.resolve_vertices(&mesh)?.is_empty());

    // Dropping the only explicit face removes its implied vertices.
    let mut face_selection = select_face_only(0, 0);
    face_selection.deselect_face(0, 0);
    assert!(face_selection.resolve_faces(&mesh)?.is_empty());
    assert!(face_selection.resolve_vertices(&mesh)?.is_empty());

    // Dropping the only explicit vertex removes it.
    let mut vertex_selection = select_vertex_only(1, 1);
    vertex_selection.deselect_vertex(1, 1);
    assert!(vertex_selection.resolve_vertices(&mesh)?.is_empty());

    // `Selection::all` selects every submesh, face, and vertex explicitly;
    // deselecting entries only removes those explicit entries.
    let mut all = Selection::all(&mesh);
    all.deselect_face(0, 0)
        .deselect_submesh(0)
        .deselect_submesh(1);
    let faces = all.resolve_faces(&mesh)?;
    assert!(!faces.contains(&FaceId::new(0, 0)));
    assert!(
        faces.contains(&FaceId::new(0, 1)),
        "other explicitly selected faces remain"
    );
    assert!(
        all.resolve_vertices(&mesh)?.contains(&VertexId::new(0, 3)),
        "vertices remain explicitly selected by `all`"
    );
    all.deselect_face(0, 1).deselect_face(1, 0);
    assert!(all.resolve_faces(&mesh)?.is_empty());
    for vertex_index in 0..4 {
        all.deselect_vertex(0, vertex_index);
    }
    for vertex_index in 0..3 {
        all.deselect_vertex(1, vertex_index);
    }
    assert!(all.resolve_vertices(&mesh)?.is_empty());
    assert!(all.is_empty());
    Ok(())
}

#[test]
fn selection_resolution_rejects_invalid_indices() {
    let mesh = two_submesh_mesh();
    let invalid = [
        select_submesh_only(2),
        select_face_only(0, 2),
        select_face_only(2, 0),
        select_vertex_only(0, 4),
        select_vertex_only(2, 0),
        select_vertex_only(usize::MAX, 0),
    ];
    for selection in &invalid {
        assert_invalid(selection.resolve_faces(&mesh), "resolve_faces invalid");
        assert_invalid(
            selection.resolve_vertices(&mesh),
            "resolve_vertices invalid",
        );
    }
}

fn assert_every_operation_rejects_invalid_selection(mesh: &mut Mesh, selection: &Selection) {
    assert_invalid(translate(mesh, selection, DVec3::X), "translate");
    assert_invalid(
        rotate(mesh, selection, DVec3::Y, 0.5, DVec3::ZERO),
        "rotate",
    );
    assert_invalid(
        scale(mesh, selection, DVec3::splat(2.0), DVec3::ZERO),
        "scale",
    );
    assert_invalid(recompute_normals(mesh, selection), "recompute_normals");
    assert_invalid(flip_faces(mesh, selection), "flip_faces");
    assert_invalid(set_double_sided(mesh, selection, true), "set_double_sided");
    assert_invalid(toggle_double_sided(mesh, selection), "toggle_double_sided");
    assert_invalid(
        project_planar_uv(mesh, selection, ProjectionAxis::X, DVec2::ONE, DVec2::ZERO),
        "project_planar_uv",
    );
    assert_invalid(
        project_box_uv(mesh, selection, DVec2::ONE, DVec2::ZERO),
        "project_box_uv",
    );
    assert_invalid(offset_uv(mesh, selection, DVec2::X), "offset_uv");
    assert_invalid(
        scale_uv(mesh, selection, DVec2::splat(2.0), DVec2::ZERO),
        "scale_uv",
    );
    assert_invalid(set_uv(mesh, selection, DVec2::ONE), "set_uv");
}

#[test]
fn every_operation_rejects_invalid_selection_indices() {
    let mut invalid_all = Selection::all(&two_submesh_mesh());
    invalid_all.select_submesh(99);
    let invalid = [
        select_submesh_only(2),
        select_face_only(0, 2),
        select_face_only(2, 0),
        select_vertex_only(0, 4),
        select_vertex_only(2, 0),
        invalid_all,
    ];
    for selection in &invalid {
        let original = two_submesh_mesh();
        let mut mesh = original.clone();
        assert_every_operation_rejects_invalid_selection(&mut mesh, selection);
        assert_eq!(
            mesh, original,
            "a rejected selection must not mutate the mesh"
        );
    }
}

#[test]
fn selection_resolution_rejects_malformed_topology() -> TestResult {
    // Face references a vertex that does not exist.
    let malformed = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::ZERO, DVec3::Z),
            at(DVec3::X, DVec3::Z),
            at(DVec3::Y, DVec3::Z),
        ],
        vec![Face::triangle([0, 1, 7])],
    )]);

    // Resolution scans every face, so even an empty selection rejects the mesh.
    assert_invalid(Selection::new().resolve_faces(&malformed), "resolve_faces");
    assert_invalid(
        Selection::new().resolve_vertices(&malformed),
        "resolve_vertices",
    );
    let mut copy = malformed.clone();
    assert_invalid(
        translate(&mut copy, &Selection::new(), DVec3::X),
        "empty selection still validates topology",
    );
    assert_invalid(
        face_normal(&malformed, FaceId::new(0, 0)),
        "face_normal missing vertex",
    );

    // Selecting the malformed face or one of its valid vertices also errors.
    assert_invalid(
        select_face_only(0, 0).resolve_faces(&malformed),
        "malformed selected face",
    );
    assert_invalid(
        select_vertex_only(0, 0).resolve_vertices(&malformed),
        "malformed mesh with valid vertex selection",
    );

    // A face index that cannot be converted to usize is also invalid.
    let huge = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::ZERO, DVec3::Z),
            at(DVec3::X, DVec3::Z),
            at(DVec3::Y, DVec3::Z),
        ],
        vec![Face {
            indices: vec![0, 1, u32::MAX],
            double_sided: false,
        }],
    )]);
    assert_invalid(Selection::new().resolve_faces(&huge), "huge index");
    Ok(())
}

// ---------------------------------------------------------------------------
// Translation
// ---------------------------------------------------------------------------

#[test]
fn translate_moves_only_selected_vertices_and_keeps_normals() -> TestResult {
    let original = two_submesh_mesh();
    let mut mesh = original.clone();
    let selection = select_face_only(0, 0);
    let delta = DVec3::new(1.5, -2.0, 3.25);

    let count = translate(&mut mesh, &selection, delta)?;
    assert_eq!(count, 3);

    for vertex_index in 0..3 {
        let before = mesh_vertex(&original, 0, vertex_index)?;
        let after = mesh_vertex(&mesh, 0, vertex_index)?;
        approx_vec3(
            after.position,
            before.position + delta,
            "translated position",
        );
        assert_eq!(after.normal, before.normal, "translate must leave normals");
        assert_eq!(after.uv, before.uv, "translate must leave UVs");
    }
    // Vertex 3 of submesh 0 and all of submesh 1 are unselected.
    assert_eq!(mesh_vertex(&mesh, 0, 3)?, mesh_vertex(&original, 0, 3)?);
    assert_eq!(mesh.submeshes.get(1), original.submeshes.get(1));

    // A selected submesh translates every one of its vertices.
    let mut mesh = original.clone();
    let count = translate(&mut mesh, &select_submesh_only(0), delta)?;
    assert_eq!(count, 4);
    for vertex_index in 0..4 {
        let before = mesh_vertex(&original, 0, vertex_index)?;
        let after = mesh_vertex(&mesh, 0, vertex_index)?;
        approx_vec3(after.position, before.position + delta, "submesh position");
    }
    assert_eq!(mesh.submeshes.get(1), original.submeshes.get(1));

    // A single selected vertex moves alone.
    let mut mesh = original.clone();
    let count = translate(&mut mesh, &select_vertex_only(0, 1), delta)?;
    assert_eq!(count, 1);
    let moved = mesh_vertex(&mesh, 0, 1)?;
    let before = mesh_vertex(&original, 0, 1)?;
    approx_vec3(moved.position, before.position + delta, "single vertex");
    for vertex_index in [0, 2, 3] {
        assert_eq!(
            mesh_vertex(&mesh, 0, vertex_index)?,
            mesh_vertex(&original, 0, vertex_index)?
        );
    }

    // An empty selection is a no-op and reports zero vertices.
    let state = mesh.clone();
    assert_eq!(translate(&mut mesh, &Selection::new(), delta)?, 0);
    assert_eq!(mesh, state);
    Ok(())
}

#[test]
fn translate_validates_delta() {
    let mut mesh = two_submesh_mesh();
    let original = mesh.clone();
    let selection = select_submesh_only(0);
    for delta in [
        DVec3::NAN,
        DVec3::INFINITY,
        DVec3::new(1.0, f64::NEG_INFINITY, 0.0),
    ] {
        assert_invalid(
            translate(&mut mesh, &selection, delta),
            "non-finite translation delta",
        );
    }
    assert_eq!(mesh, original);
}

// ---------------------------------------------------------------------------
// Rotation
// ---------------------------------------------------------------------------

fn rotation_mesh() -> Mesh {
    // Valid triangle; the normals are chosen to make the rotation sign obvious.
    let vertices = vec![
        Vertex::with_attributes(
            DVec3::new(0.0, 0.0, 1.0),
            DVec3::new(0.0, 0.0, 1.0),
            DVec2::ZERO,
        ),
        Vertex::with_attributes(
            DVec3::new(2.0, 0.0, 0.0),
            DVec3::new(1.0, 0.0, 0.0),
            DVec2::ZERO,
        ),
        Vertex::with_attributes(
            DVec3::new(1.0, 0.0, 1.0),
            DVec3::ZERO,
            DVec2::new(0.25, 0.5),
        ),
    ];
    Mesh::from_submeshes(vec![test_submesh(
        vertices,
        vec![Face::triangle([0, 1, 2])],
    )])
}

#[test]
fn rotate_quarter_turn_about_y_maps_plus_z_to_plus_x() -> TestResult {
    let quarter_turn = std::f64::consts::FRAC_PI_2;

    for axis in [
        DVec3::Y,
        DVec3::new(0.0, 5.0, 0.0),
        DVec3::new(0.0, 1e-300, 0.0),
    ] {
        let mut mesh = rotation_mesh();
        let count = rotate(
            &mut mesh,
            &select_submesh_only(0),
            axis,
            quarter_turn,
            DVec3::ZERO,
        )?;
        assert_eq!(count, 3);

        let first = mesh_vertex(&mesh, 0, 0)?;
        approx_vec3(
            first.position,
            DVec3::new(1.0, 0.0, 0.0),
            "+Z -> +X position",
        );
        approx_vec3(first.normal, DVec3::new(1.0, 0.0, 0.0), "+Z -> +X normal");

        let second = mesh_vertex(&mesh, 0, 1)?;
        approx_vec3(
            second.position,
            DVec3::new(0.0, 0.0, -2.0),
            "+X -> -Z position",
        );
        approx_vec3(second.normal, DVec3::new(0.0, 0.0, -1.0), "+X -> -Z normal");

        let third = mesh_vertex(&mesh, 0, 2)?;
        approx_vec3(
            third.position,
            DVec3::new(1.0, 0.0, -1.0),
            "general position",
        );
        assert_eq!(third.normal, DVec3::ZERO, "zero normal stays zero");
        assert_eq!(third.uv, DVec2::new(0.25, 0.5), "UVs are untouched");
    }

    // A negative angle rotates the other way.
    let mut mesh = rotation_mesh();
    rotate(
        &mut mesh,
        &select_submesh_only(0),
        DVec3::Y,
        -quarter_turn,
        DVec3::ZERO,
    )?;
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.position,
        DVec3::new(-1.0, 0.0, 0.0),
        "-90 degrees about +Y maps +Z to -X",
    );
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.normal,
        DVec3::new(-1.0, 0.0, 0.0),
        "-90 degrees about +Y normal",
    );

    // A full turn restores the original position (within floating tolerance).
    let mut mesh = rotation_mesh();
    rotate(
        &mut mesh,
        &select_submesh_only(0),
        DVec3::new(1.0, -2.0, 3.0),
        std::f64::consts::TAU,
        DVec3::ZERO,
    )?;
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.position,
        DVec3::new(0.0, 0.0, 1.0),
        "full turn is identity",
    );
    approx_scalar(
        mesh_vertex(&mesh, 0, 1)?.normal.length(),
        1.0,
        "rotation preserves normal length",
    );
    Ok(())
}

#[test]
fn rotate_about_x_z_and_diagonal_axes_follows_right_handed_convention() -> TestResult {
    let quarter_turn = std::f64::consts::FRAC_PI_2;

    // +90 degrees about +X: +Y -> +Z and +Z -> -Y.
    let mut mesh = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(0.0, 1.0, 0.0), DVec3::new(0.0, 0.0, 1.0)),
            at(DVec3::new(0.0, 0.0, 1.0), DVec3::new(0.0, 1.0, 0.0)),
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::ZERO),
        ],
        vec![Face::triangle([0, 1, 2])],
    )]);
    rotate(
        &mut mesh,
        &select_submesh_only(0),
        DVec3::X,
        quarter_turn,
        DVec3::ZERO,
    )?;
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.position,
        DVec3::new(0.0, 0.0, 1.0),
        "+90 about +X maps +Y to +Z",
    );
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.normal,
        DVec3::new(0.0, -1.0, 0.0),
        "+90 about +X maps +Z normal to -Y",
    );
    approx_vec3(
        mesh_vertex(&mesh, 0, 1)?.position,
        DVec3::new(0.0, -1.0, 0.0),
        "+90 about +X maps +Z to -Y",
    );

    // +90 degrees about +Z: +X -> +Y.
    let mut mesh = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(1.0, 0.0, 0.0), DVec3::new(1.0, 0.0, 0.0)),
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::ZERO),
            at(DVec3::new(0.0, 1.0, 0.0), DVec3::ZERO),
        ],
        vec![Face::triangle([0, 1, 2])],
    )]);
    rotate(
        &mut mesh,
        &select_submesh_only(0),
        DVec3::Z,
        quarter_turn,
        DVec3::ZERO,
    )?;
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.position,
        DVec3::new(0.0, 1.0, 0.0),
        "+90 about +Z maps +X to +Y",
    );
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.normal,
        DVec3::new(0.0, 1.0, 0.0),
        "+90 about +Z normal",
    );

    // +120 degrees about (1,1,1) cycles +X -> +Y -> +Z -> +X.
    let mut mesh = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(1.0, 0.0, 0.0), DVec3::X),
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::ZERO),
            at(DVec3::new(0.0, 1.0, 0.0), DVec3::ZERO),
        ],
        vec![Face::triangle([0, 1, 2])],
    )]);
    rotate(
        &mut mesh,
        &select_submesh_only(0),
        DVec3::splat(1.0),
        std::f64::consts::TAU / 3.0,
        DVec3::ZERO,
    )?;
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.position,
        DVec3::new(0.0, 1.0, 0.0),
        "120 degrees about diagonal maps +X to +Y",
    );
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.normal,
        DVec3::new(0.0, 1.0, 0.0),
        "120 degrees about diagonal normal",
    );
    Ok(())
}

#[test]
fn rotate_uses_pivot_and_leaves_unselected_untouched() -> TestResult {
    // Plane with four vertices in the XY plane and +Z normals.
    let original = mesh_from_plane(2.0, 2.0);
    let mut mesh = original.clone();
    let selection = select_vertex_only(0, 0);
    let pivot = DVec3::new(0.0, 0.0, 1.0);
    let quarter_turn = std::f64::consts::FRAC_PI_2;

    let count = rotate(&mut mesh, &selection, DVec3::Y, quarter_turn, pivot)?;
    assert_eq!(count, 1);

    // (-1, -1, 0) is rotated around pivot (0, 0, 1).
    let moved = mesh_vertex(&mesh, 0, 0)?;
    approx_vec3(
        moved.position,
        DVec3::new(-1.0, -1.0, 2.0),
        "pivot rotation position",
    );
    approx_vec3(
        moved.normal,
        DVec3::new(1.0, 0.0, 0.0),
        "pivot does not translate normals",
    );

    for vertex_index in 1..4 {
        assert_eq!(
            mesh_vertex(&mesh, 0, vertex_index)?,
            mesh_vertex(&original, 0, vertex_index)?,
            "unselected vertex {vertex_index} must be untouched"
        );
    }

    // Rotating around the origin with the same angle maps positions directly:
    // +90 degrees about +Y sends (x, z) to (z, -x), so (-1, -1, 0) -> (0, -1, 1).
    let mut mesh = original.clone();
    rotate(
        &mut mesh,
        &select_submesh_only(0),
        DVec3::Y,
        quarter_turn,
        DVec3::ZERO,
    )?;
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.position,
        DVec3::new(0.0, -1.0, 1.0),
        "origin rotation position",
    );
    approx_scalar(
        mesh_vertex(&mesh, 0, 3)?.normal.length(),
        1.0,
        "unit normal stays unit",
    );
    Ok(())
}

fn mesh_from_plane(width: f64, height: f64) -> Mesh {
    let mut submesh = SubMesh::new(None);
    let half_width = width * 0.5;
    let half_height = height * 0.5;
    submesh.vertices = vec![
        at(DVec3::new(-half_width, -half_height, 0.0), DVec3::Z),
        at(DVec3::new(half_width, -half_height, 0.0), DVec3::Z),
        at(DVec3::new(half_width, half_height, 0.0), DVec3::Z),
        at(DVec3::new(-half_width, half_height, 0.0), DVec3::Z),
    ];
    submesh.faces = vec![Face::quad([0, 1, 2, 3])];
    Mesh::from_submeshes(vec![submesh])
}

#[test]
fn rotate_validates_axis_angle_and_pivot() {
    let original = rotation_mesh();
    let selection = select_submesh_only(0);

    let mut mesh = original.clone();
    assert_invalid(
        rotate(&mut mesh, &selection, DVec3::ZERO, 1.0, DVec3::ZERO),
        "zero axis",
    );
    assert_invalid(
        rotate(
            &mut mesh,
            &selection,
            DVec3::new(0.0, f64::NAN, 0.0),
            1.0,
            DVec3::ZERO,
        ),
        "NaN axis",
    );
    assert_invalid(
        rotate(&mut mesh, &selection, DVec3::INFINITY, 1.0, DVec3::ZERO),
        "infinite axis",
    );
    assert_invalid(
        rotate(&mut mesh, &selection, DVec3::Y, f64::NAN, DVec3::ZERO),
        "NaN angle",
    );
    assert_invalid(
        rotate(&mut mesh, &selection, DVec3::Y, f64::INFINITY, DVec3::ZERO),
        "infinite angle",
    );
    assert_invalid(
        rotate(
            &mut mesh,
            &selection,
            DVec3::Y,
            1.0,
            DVec3::new(0.0, f64::NAN, 0.0),
        ),
        "NaN pivot",
    );
    assert_invalid(
        rotate(&mut mesh, &selection, DVec3::Y, 1.0, DVec3::INFINITY),
        "infinite pivot",
    );
    assert_eq!(mesh, original, "failed rotations must not mutate the mesh");

    // A zero angle is a valid no-op.
    let count = rotate(
        &mut mesh,
        &selection,
        DVec3::Y,
        0.0,
        DVec3::new(4.0, 5.0, 6.0),
    );
    assert!(count.is_ok());
}

// ---------------------------------------------------------------------------
// Scaling
// ---------------------------------------------------------------------------

#[test]
fn scale_non_uniform_positions_and_inverse_transpose_normals() -> TestResult {
    let original = Mesh::from_submeshes(vec![
        test_submesh(
            vec![
                at(
                    DVec3::new(2.0, 0.0, 0.0),
                    DVec3::new(
                        std::f64::consts::FRAC_1_SQRT_2,
                        std::f64::consts::FRAC_1_SQRT_2,
                        0.0,
                    ),
                ),
                at(DVec3::new(0.0, 3.0, 0.0), DVec3::new(0.8, 0.6, 0.0)),
                at(DVec3::new(0.0, 0.0, 4.0), DVec3::ZERO),
            ],
            vec![Face::triangle([0, 1, 2])],
        ),
        test_submesh(
            vec![
                at(DVec3::new(9.0, 9.0, 9.0), DVec3::new(0.0, 0.0, 1.0)),
                at(DVec3::new(9.0, 8.0, 9.0), DVec3::new(0.0, 0.0, 1.0)),
                at(DVec3::new(8.0, 9.0, 9.0), DVec3::new(0.0, 0.0, 1.0)),
            ],
            vec![Face::triangle([0, 1, 2])],
        ),
    ]);
    let mut mesh = original.clone();
    let factors = DVec3::new(2.0, 1.0, 0.5);
    let pivot = DVec3::new(1.0, 1.0, 1.0);

    let count = scale(&mut mesh, &select_submesh_only(0), factors, pivot)?;
    assert_eq!(count, 3);

    // p' = pivot + factors * (p - pivot).
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.position,
        DVec3::new(3.0, 0.0, 0.5),
        "vertex 0 position",
    );
    approx_vec3(
        mesh_vertex(&mesh, 0, 1)?.position,
        DVec3::new(-1.0, 3.0, 0.5),
        "vertex 1 position",
    );
    approx_vec3(
        mesh_vertex(&mesh, 0, 2)?.position,
        DVec3::new(-1.0, 0.0, 2.5),
        "vertex 2 position",
    );

    // Normals use normalize(n / factors), not normalize(n * factors).
    let normal_0 = mesh_vertex(&mesh, 0, 0)?.normal;
    approx_vec3(
        normal_0,
        DVec3::new(
            std::f64::consts::FRAC_1_SQRT_2 / 2.0,
            std::f64::consts::FRAC_1_SQRT_2,
            0.0,
        )
        .normalize(),
        "inverse-transpose normal 0",
    );
    let normal_1 = mesh_vertex(&mesh, 0, 1)?.normal;
    let expected_1 = DVec3::new(0.4, 0.6, 0.0).normalize();
    approx_vec3(normal_1, expected_1, "inverse-transpose normal 1");
    // Guard against the common mistake of normalizing S * n instead of S^-T * n.
    let naive = DVec3::new(0.8 * 2.0, 0.6 * 1.0, 0.0).normalize();
    assert!(
        (normal_1 - naive).length() > 0.1,
        "normal must be inverse-transpose, not forward-scaled"
    );
    approx_scalar(normal_0.length(), 1.0, "normal 0 is unit");
    approx_scalar(normal_1.length(), 1.0, "normal 1 is unit");
    assert_eq!(
        mesh_vertex(&mesh, 0, 2)?.normal,
        DVec3::ZERO,
        "zero normal stays zero"
    );
    assert_eq!(
        mesh.submeshes.get(1),
        original.submeshes.get(1),
        "unselected submesh is untouched"
    );
    Ok(())
}

#[test]
fn scale_uniform_and_pivot_behaviour() -> TestResult {
    let original = tent_mesh();
    let mut mesh = original.clone();
    // Give every vertex a unit normal so uniform scaling can be checked.
    let normals = [
        DVec3::new(0.6, 0.8, 0.0),
        DVec3::new(0.0, 0.0, 1.0),
        DVec3::new(1.0, 0.0, 0.0),
        DVec3::new(0.0, 1.0, 0.0),
        DVec3::new(0.0, 0.0, -1.0),
    ];
    for (vertex, normal) in mesh.submeshes[0].vertices.iter_mut().zip(normals) {
        vertex.normal = normal;
    }
    let pivot = DVec3::new(1.0, 2.0, 3.0);
    let count = scale(&mut mesh, &select_submesh_only(0), DVec3::splat(2.0), pivot)?;
    assert_eq!(count, 5);

    for (vertex_index, expected_normal) in normals.iter().enumerate() {
        let before = mesh_vertex(&original, 0, vertex_index)?;
        let after = mesh_vertex(&mesh, 0, vertex_index)?;
        approx_vec3(
            after.position,
            pivot + (before.position - pivot) * 2.0,
            "uniform scale position",
        );
        approx_vec3(after.normal, *expected_normal, "uniform scale normal");
    }

    // Unit scale about any pivot is the identity on positions and normals.
    let state = mesh.clone();
    assert_eq!(
        scale(
            &mut mesh,
            &select_submesh_only(0),
            DVec3::ONE,
            DVec3::new(5.0, -2.0, 7.0)
        )?,
        5
    );
    for vertex_index in 0..5 {
        approx_vec3(
            mesh_vertex(&mesh, 0, vertex_index)?.position,
            mesh_vertex(&state, 0, vertex_index)?.position,
            "unit scale position",
        );
        approx_vec3(
            mesh_vertex(&mesh, 0, vertex_index)?.normal,
            mesh_vertex(&state, 0, vertex_index)?.normal,
            "unit scale normal",
        );
    }

    // Empty selection is a no-op.
    assert_eq!(
        scale(&mut mesh, &Selection::new(), DVec3::splat(3.0), pivot)?,
        0
    );
    Ok(())
}

#[test]
fn scale_matches_inverse_transpose_of_geometric_face_normal() -> TestResult {
    // Triangle normal is proportional to (-1, 0, 1).
    let mut mesh = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::ZERO, DVec3::ZERO),
            at(DVec3::new(1.0, 0.0, 1.0), DVec3::ZERO),
            at(DVec3::new(0.0, 1.0, 0.0), DVec3::ZERO),
        ],
        vec![Face::triangle([0, 1, 2])],
    )]);
    let original_normal = face_normal(&mesh, FaceId::new(0, 0))?;
    approx_vec3(
        original_normal,
        DVec3::new(-1.0, 0.0, 1.0).normalize(),
        "original face normal",
    );

    let factors = DVec3::new(2.0, 1.0, 3.0);
    scale(&mut mesh, &select_submesh_only(0), factors, DVec3::ZERO)?;
    let expected = DVec3::new(
        original_normal.x / factors.x,
        original_normal.y / factors.y,
        original_normal.z / factors.z,
    )
    .normalize();
    approx_vec3(
        face_normal(&mesh, FaceId::new(0, 0))?,
        expected,
        "scaled face normal equals inverse-transpose direction",
    );
    approx_vec3(
        expected,
        DVec3::new(-3.0, 0.0, 2.0).normalize(),
        "expected inverse-transpose value",
    );
    Ok(())
}

#[test]
fn scale_negative_determinant_reverses_winding_of_covered_faces() -> TestResult {
    let original = Mesh::from_submeshes(vec![
        create_plane(2.0, 2.0, false, Material::default())?,
        create_plane(1.0, 1.0, false, Material::default())?,
    ]);
    let mut mesh = original.clone();
    assert_eq!(
        mesh_face(&mesh, 0, 0)?.indices,
        vec![0, 1, 2, 3],
        "plane winding starts bottom-left, bottom-right, top-right, top-left"
    );

    // One negative axis: determinant < 0, so winding is reversed.
    let count = scale(
        &mut mesh,
        &select_submesh_only(0),
        DVec3::new(-1.0, 1.0, 1.0),
        DVec3::ZERO,
    )?;
    assert_eq!(count, 4);
    assert_eq!(
        mesh_face(&mesh, 0, 0)?.indices,
        vec![3, 2, 1, 0],
        "reflection must reverse the winding"
    );
    approx_vec3(
        face_normal(&mesh, FaceId::new(0, 0))?,
        DVec3::Z,
        "reversed winding keeps the algebraic normal consistent",
    );
    for vertex_index in 0..4 {
        let vertex = mesh_vertex(&mesh, 0, vertex_index)?;
        approx_vec3(vertex.normal, DVec3::Z, "reflected z-normal");
        approx_scalar(vertex.normal.length(), 1.0, "reflected normal is unit");
    }
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.position,
        DVec3::new(1.0, -1.0, 0.0),
        "x mirrored",
    );
    assert_eq!(
        mesh.submeshes.get(1),
        original.submeshes.get(1),
        "unselected plane is untouched"
    );

    // Reflecting a second time restores winding, positions, and normals.
    scale(
        &mut mesh,
        &select_submesh_only(0),
        DVec3::new(-1.0, 1.0, 1.0),
        DVec3::ZERO,
    )?;
    assert_eq!(mesh_face(&mesh, 0, 0)?.indices, vec![0, 1, 2, 3]);
    for vertex_index in 0..4 {
        approx_vec3(
            mesh_vertex(&mesh, 0, vertex_index)?.position,
            mesh_vertex(&original, 0, vertex_index)?.position,
            "double reflection restores positions",
        );
        approx_vec3(
            mesh_vertex(&mesh, 0, vertex_index)?.normal,
            DVec3::Z,
            "double reflection restores normals",
        );
    }
    Ok(())
}

#[test]
fn scale_reflection_only_flips_faces_with_all_vertices_selected() -> TestResult {
    // Two disjoint triangles; only triangle A's vertices are selected.
    let original = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::Z),
            at(DVec3::new(1.0, 0.0, 0.0), DVec3::Z),
            at(DVec3::new(0.0, 1.0, 0.0), DVec3::Z),
            at(DVec3::new(2.0, 0.0, 0.0), DVec3::Z),
            at(DVec3::new(3.0, 0.0, 0.0), DVec3::Z),
            at(DVec3::new(2.0, 1.0, 0.0), DVec3::Z),
        ],
        vec![Face::triangle([0, 1, 2]), Face::triangle([3, 4, 5])],
    )]);
    let mut mesh = original.clone();
    let mut selection = Selection::new();
    selection
        .select_vertex(0, 0)
        .select_vertex(0, 1)
        .select_vertex(0, 2);

    let count = scale(
        &mut mesh,
        &selection,
        DVec3::new(-1.0, 1.0, 1.0),
        DVec3::ZERO,
    )?;
    assert_eq!(count, 3);
    assert_eq!(mesh_face(&mesh, 0, 0)?.indices, vec![2, 1, 0]);
    assert_eq!(
        mesh_face(&mesh, 0, 1)?.indices,
        vec![3, 4, 5],
        "triangle B has unselected vertices, so it must not be flipped"
    );
    approx_vec3(
        mesh_vertex(&mesh, 0, 1)?.position,
        DVec3::new(-1.0, 0.0, 0.0),
        "selected vertex mirrored",
    );
    assert_eq!(
        mesh_vertex(&mesh, 0, 3)?,
        mesh_vertex(&original, 0, 3)?,
        "unselected vertex untouched"
    );
    approx_vec3(
        face_normal(&mesh, FaceId::new(0, 1))?,
        DVec3::Z,
        "unselected face normal unchanged",
    );

    // Selecting an explicit face flips it; a face with only some selected
    // vertices keeps its winding even though selected positions moved.
    let partial = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::Z),
            at(DVec3::new(1.0, 0.0, 0.0), DVec3::Z),
            at(DVec3::new(0.0, 1.0, 0.0), DVec3::Z),
        ],
        vec![Face::triangle([0, 1, 2])],
    )]);
    let mut mesh = partial.clone();
    let mut selection = Selection::new();
    selection.select_vertex(0, 0).select_vertex(0, 1);
    let count = scale(
        &mut mesh,
        &selection,
        DVec3::new(-1.0, 1.0, 1.0),
        DVec3::ZERO,
    )?;
    assert_eq!(count, 2);
    assert_eq!(
        mesh_face(&mesh, 0, 0)?.indices,
        vec![0, 1, 2],
        "partially selected face keeps its winding"
    );
    assert_eq!(
        mesh_vertex(&mesh, 0, 2)?,
        mesh_vertex(&partial, 0, 2)?,
        "unselected vertex untouched"
    );

    // Explicit selection of a whole face (its vertices are implied) flips it.
    let mut mesh = original.clone();
    let count = scale(
        &mut mesh,
        &select_face_only(0, 0),
        DVec3::new(-1.0, 1.0, 1.0),
        DVec3::ZERO,
    )?;
    assert_eq!(count, 3);
    assert_eq!(mesh_face(&mesh, 0, 0)?.indices, vec![2, 1, 0]);
    assert_eq!(mesh_face(&mesh, 0, 1)?.indices, vec![3, 4, 5]);
    Ok(())
}

#[test]
fn scale_reflection_covers_faces_across_submeshes() -> TestResult {
    let original = Mesh::from_submeshes(vec![
        test_submesh(
            vec![
                at(DVec3::new(0.0, 0.0, 0.0), DVec3::Z),
                at(DVec3::new(1.0, 0.0, 0.0), DVec3::Z),
                at(DVec3::new(0.0, 1.0, 0.0), DVec3::Z),
            ],
            vec![Face::triangle([0, 1, 2])],
        ),
        test_submesh(
            vec![
                at(DVec3::new(4.0, 0.0, 0.0), DVec3::Z),
                at(DVec3::new(5.0, 0.0, 0.0), DVec3::Z),
                at(DVec3::new(4.0, 1.0, 0.0), DVec3::Z),
            ],
            vec![Face::triangle([0, 1, 2])],
        ),
    ]);

    // Selecting only submesh 0's vertices does not flip submesh 1's face.
    let mut mesh = original.clone();
    let mut selection = Selection::new();
    for vertex_index in 0..3 {
        selection.select_vertex(0, vertex_index);
    }
    assert_eq!(
        scale(
            &mut mesh,
            &selection,
            DVec3::new(-1.0, 1.0, 1.0),
            DVec3::ZERO
        )?,
        3
    );
    assert_eq!(mesh_face(&mesh, 0, 0)?.indices, vec![2, 1, 0]);
    assert_eq!(mesh_face(&mesh, 1, 0)?.indices, vec![0, 1, 2]);

    // Selecting every vertex of both submeshes individually flips both covered
    // faces, even though no face or submesh was explicitly selected.
    let mut mesh = original.clone();
    let mut all_vertices = Selection::new();
    for submesh_index in 0..2 {
        for vertex_index in 0..3 {
            all_vertices.select_vertex(submesh_index, vertex_index);
        }
    }
    assert_eq!(
        scale(
            &mut mesh,
            &all_vertices,
            DVec3::new(-1.0, 1.0, 1.0),
            DVec3::ZERO
        )?,
        6
    );
    assert_eq!(mesh_face(&mesh, 0, 0)?.indices, vec![2, 1, 0]);
    assert_eq!(mesh_face(&mesh, 1, 0)?.indices, vec![2, 1, 0]);
    for submesh_index in 0..2 {
        approx_vec3(
            face_normal(&mesh, FaceId::new(submesh_index, 0))?,
            DVec3::Z,
            "covered face keeps its outward normal after reflection",
        );
    }
    Ok(())
}

#[test]
fn scale_reflection_keeps_box_outward_winding() -> TestResult {
    let original = cube_mesh()?;
    let mut mesh = original.clone();
    scale(
        &mut mesh,
        &select_submesh_only(0),
        DVec3::new(-1.0, 1.0, 1.0),
        DVec3::ZERO,
    )?;
    for face_index in 0..6 {
        let normal = face_normal(&mesh, FaceId::new(0, face_index))?;
        let face = mesh_face(&mesh, 0, face_index)?;
        let mut center = DVec3::ZERO;
        for &index in &face.indices {
            let vertex = mesh_vertex(&mesh, 0, usize::try_from(index)?)?;
            approx_vec3(
                vertex.normal,
                normal,
                "vertex normal agrees with face normal",
            );
            center += vertex.position;
        }
        center /= 4.0;
        assert!(
            normal.dot(center) > 0.0,
            "face {face_index} must still point outward after reflection"
        );
    }
    // The reflected box still occupies the same bounds.
    let before = original.bounds().ok_or("original bounds missing")?;
    let after = mesh.bounds().ok_or("reflected bounds missing")?;
    approx_vec3(after.min, before.min, "reflected box min");
    approx_vec3(after.max, before.max, "reflected box max");
    Ok(())
}

#[test]
fn scale_two_negative_axes_does_not_reverse_winding() -> TestResult {
    // Mirroring x and y has positive determinant: no winding change. The +Z
    // normal's inverse-transpose stays +Z.
    let original = mesh_from_plane(2.0, 2.0);
    let mut mesh = original.clone();
    scale(
        &mut mesh,
        &select_submesh_only(0),
        DVec3::new(-1.0, -1.0, 1.0),
        DVec3::ZERO,
    )?;
    assert_eq!(
        mesh_face(&mesh, 0, 0)?.indices,
        vec![0, 1, 2, 3],
        "positive determinant must not reverse winding"
    );
    approx_vec3(
        face_normal(&mesh, FaceId::new(0, 0))?,
        DVec3::Z,
        "positive determinant face normal",
    );

    // Mirroring y and z also has positive determinant; the inverse-transpose
    // normal becomes -Z, matching the unchanged algebraic winding.
    let mut mesh = original.clone();
    scale(
        &mut mesh,
        &select_submesh_only(0),
        DVec3::new(1.0, -2.0, -3.0),
        DVec3::ZERO,
    )?;
    assert_eq!(mesh_face(&mesh, 0, 0)?.indices, vec![0, 1, 2, 3]);
    approx_vec3(
        face_normal(&mesh, FaceId::new(0, 0))?,
        DVec3::NEG_Z,
        "inverse-transpose yields -Z",
    );
    for vertex_index in 0..4 {
        approx_vec3(
            mesh_vertex(&mesh, 0, vertex_index)?.normal,
            DVec3::NEG_Z,
            "vertex normal matches geometric normal",
        );
    }
    Ok(())
}

#[test]
fn scale_validates_factors_and_pivot() {
    let original = rotation_mesh();
    let mut mesh = original.clone();
    let selection = select_submesh_only(0);

    for factors in [
        DVec3::new(0.0, 1.0, 1.0),
        DVec3::new(1.0, 0.0, 1.0),
        DVec3::new(1.0, 1.0, 0.0),
        DVec3::new(-1.0, 0.0, 1.0),
        DVec3::new(f64::NAN, 1.0, 1.0),
        DVec3::new(1.0, f64::INFINITY, 1.0),
    ] {
        assert_invalid(
            scale(&mut mesh, &selection, factors, DVec3::ZERO),
            "invalid scale factors",
        );
    }
    assert_invalid(
        scale(
            &mut mesh,
            &selection,
            DVec3::splat(2.0),
            DVec3::new(0.0, f64::NAN, 0.0),
        ),
        "NaN pivot",
    );
    assert_invalid(
        scale(&mut mesh, &selection, DVec3::splat(2.0), DVec3::INFINITY),
        "infinite pivot",
    );
    assert_eq!(mesh, original, "failed scales must not mutate the mesh");
}

#[test]
fn transforms_report_resolved_vertex_counts() -> TestResult {
    let mut mesh = two_submesh_mesh();
    let mut selection = Selection::new();
    selection.select_submesh(0).select_face(1, 0);
    let resolved = selection.resolve_vertices(&mesh)?.len();
    assert_eq!(resolved, 7);

    assert_eq!(translate(&mut mesh, &selection, DVec3::X)?, 7);
    assert_eq!(
        rotate(&mut mesh, &selection, DVec3::Y, 0.25, DVec3::ZERO)?,
        7
    );
    assert_eq!(
        scale(&mut mesh, &selection, DVec3::splat(1.5), DVec3::ZERO)?,
        7
    );

    let state = mesh.clone();
    assert_eq!(
        rotate(&mut mesh, &Selection::new(), DVec3::Y, 1.0, DVec3::ZERO)?,
        0
    );
    assert_eq!(
        scale(&mut mesh, &Selection::new(), DVec3::splat(2.0), DVec3::ZERO)?,
        0
    );
    assert_eq!(mesh, state, "empty selections must report no changes");
    Ok(())
}

#[test]
fn empty_selection_is_a_noop_for_every_operation() -> TestResult {
    let original = two_submesh_mesh();
    let empty = Selection::new();
    let mut mesh = original.clone();

    assert_eq!(translate(&mut mesh, &empty, DVec3::new(1.0, 2.0, 3.0))?, 0);
    assert_eq!(rotate(&mut mesh, &empty, DVec3::Y, 1.0, DVec3::ZERO)?, 0);
    assert_eq!(
        scale(&mut mesh, &empty, DVec3::new(2.0, 3.0, 4.0), DVec3::ZERO)?,
        0
    );
    assert_eq!(recompute_normals(&mut mesh, &empty)?, 0);
    assert_eq!(flip_faces(&mut mesh, &empty)?, 0);
    assert_eq!(set_double_sided(&mut mesh, &empty, true)?, 0);
    assert_eq!(toggle_double_sided(&mut mesh, &empty)?, 0);
    assert_eq!(
        project_planar_uv(
            &mut mesh,
            &empty,
            ProjectionAxis::X,
            DVec2::ONE,
            DVec2::ZERO
        )?,
        0
    );
    assert_eq!(
        project_box_uv(&mut mesh, &empty, DVec2::ONE, DVec2::ZERO)?,
        0
    );
    assert_eq!(offset_uv(&mut mesh, &empty, DVec2::X)?, 0);
    assert_eq!(
        scale_uv(&mut mesh, &empty, DVec2::splat(2.0), DVec2::ZERO)?,
        0
    );
    assert_eq!(set_uv(&mut mesh, &empty, DVec2::ONE)?, 0);

    assert_eq!(
        mesh, original,
        "empty selections must leave the mesh untouched"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Face normals
// ---------------------------------------------------------------------------

#[test]
fn face_normal_matches_algebraic_newell_winding() -> TestResult {
    // XY triangle with +Z normal.
    let triangle = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::ZERO),
            at(DVec3::new(1.0, 0.0, 0.0), DVec3::ZERO),
            at(DVec3::new(0.0, 1.0, 0.0), DVec3::ZERO),
        ],
        vec![Face::triangle([0, 1, 2])],
    )]);
    approx_vec3(
        face_normal(&triangle, FaceId::new(0, 0))?,
        DVec3::Z,
        "XY triangle",
    );
    approx_vec3(
        triangle.submeshes[0]
            .face_normal(0)
            .ok_or("library normal missing")?,
        DVec3::Z,
        "agrees with Mesh::face_normal",
    );

    // Reversing the winding negates the normal.
    let reversed = Mesh::from_submeshes(vec![test_submesh(
        triangle.submeshes[0].vertices.clone(),
        vec![Face::triangle([0, 2, 1])],
    )]);
    approx_vec3(
        face_normal(&reversed, FaceId::new(0, 0))?,
        DVec3::NEG_Z,
        "reversed winding",
    );

    // XZ triangle with +Y normal.
    let xz = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::ZERO),
            at(DVec3::new(0.0, 0.0, 1.0), DVec3::ZERO),
            at(DVec3::new(1.0, 0.0, 0.0), DVec3::ZERO),
        ],
        vec![Face::triangle([0, 1, 2])],
    )]);
    approx_vec3(
        face_normal(&xz, FaceId::new(0, 0))?,
        DVec3::Y,
        "XZ triangle",
    );

    // Quad in the XZ plane with +Y normal.
    let quad = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::ZERO),
            at(DVec3::new(0.0, 0.0, 1.0), DVec3::ZERO),
            at(DVec3::new(1.0, 0.0, 1.0), DVec3::ZERO),
            at(DVec3::new(1.0, 0.0, 0.0), DVec3::ZERO),
        ],
        vec![Face::quad([0, 1, 2, 3])],
    )]);
    approx_vec3(face_normal(&quad, FaceId::new(0, 0))?, DVec3::Y, "XZ quad");
    approx_vec3(
        quad.submeshes[0]
            .face_normal(0)
            .ok_or("library quad normal missing")?,
        DVec3::Y,
        "quad agrees with Mesh::face_normal",
    );

    // Slanted parallelogram whose Newell vector is proportional to (1, 1, 1).
    let slanted = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::ZERO),
            at(DVec3::new(1.0, -1.0, 0.0), DVec3::ZERO),
            at(DVec3::new(2.0, -1.0, -1.0), DVec3::ZERO),
            at(DVec3::new(1.0, 0.0, -1.0), DVec3::ZERO),
        ],
        vec![Face::quad([0, 1, 2, 3])],
    )]);
    let expected = DVec3::splat(1.0).normalize();
    approx_vec3(
        face_normal(&slanted, FaceId::new(0, 0))?,
        expected,
        "slanted quad",
    );
    approx_vec3(
        slanted.submeshes[0]
            .face_normal(0)
            .ok_or("slanted normal missing")?,
        expected,
        "slanted quad agrees with library",
    );

    approx_scalar(
        face_normal(&slanted, FaceId::new(0, 0))?.length(),
        1.0,
        "unit face normal",
    );
    Ok(())
}

#[test]
fn face_normal_reports_degenerate_faces_as_zero() -> TestResult {
    // Collinear triangle.
    let collinear = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::ZERO),
            at(DVec3::new(1.0, 0.0, 0.0), DVec3::ZERO),
            at(DVec3::new(2.0, 0.0, 0.0), DVec3::ZERO),
        ],
        vec![Face::triangle([0, 1, 2])],
    )]);
    assert_eq!(
        face_normal(&collinear, FaceId::new(0, 0))?,
        DVec3::ZERO,
        "collinear triangle has a zero normal"
    );

    // Repeated vertices.
    let repeated = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(1.0, 2.0, 3.0), DVec3::ZERO),
            at(DVec3::new(4.0, 5.0, 6.0), DVec3::ZERO),
        ],
        vec![Face::triangle([0, 0, 1])],
    )]);
    assert_eq!(
        face_normal(&repeated, FaceId::new(0, 0))?,
        DVec3::ZERO,
        "repeated vertices have a zero normal"
    );

    // A tiny but non-degenerate triangle still has a unit normal.
    let tiny = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::ZERO),
            at(DVec3::new(1e-6, 0.0, 0.0), DVec3::ZERO),
            at(DVec3::new(0.0, 1e-6, 0.0), DVec3::ZERO),
        ],
        vec![Face::triangle([0, 1, 2])],
    )]);
    approx_vec3(
        face_normal(&tiny, FaceId::new(0, 0))?,
        DVec3::Z,
        "tiny triangle keeps its normal",
    );
    Ok(())
}

#[test]
fn face_normal_rejects_invalid_faces() -> TestResult {
    let mesh = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::ZERO, DVec3::ZERO),
            at(DVec3::X, DVec3::ZERO),
            at(DVec3::Y, DVec3::ZERO),
        ],
        vec![Face::triangle([0, 1, 2])],
    )]);
    assert_invalid(face_normal(&mesh, FaceId::new(1, 0)), "unknown submesh");
    assert_invalid(face_normal(&mesh, FaceId::new(0, 1)), "unknown face");
    assert_invalid(
        face_normal(&mesh, FaceId::new(usize::MAX, usize::MAX)),
        "huge ids",
    );

    let too_few = Mesh::from_submeshes(vec![test_submesh(
        mesh.submeshes[0].vertices.clone(),
        vec![Face::new(vec![0, 1])],
    )]);
    assert_invalid(face_normal(&too_few, FaceId::new(0, 0)), "two vertices");

    let missing_vertex = Mesh::from_submeshes(vec![test_submesh(
        mesh.submeshes[0].vertices.clone(),
        vec![Face::triangle([0, 1, 9])],
    )]);
    assert_invalid(
        face_normal(&missing_vertex, FaceId::new(0, 0)),
        "missing vertex",
    );

    let mut vertices = mesh.submeshes[0].vertices.clone();
    if let Some(vertex) = vertices.get_mut(0) {
        vertex.position = DVec3::new(f64::NAN, 0.0, 0.0);
    }
    let non_finite = Mesh::from_submeshes(vec![test_submesh(
        vertices,
        vec![Face::triangle([0, 1, 2])],
    )]);
    assert_invalid(
        face_normal(&non_finite, FaceId::new(0, 0)),
        "non-finite position",
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// Recomputing normals
// ---------------------------------------------------------------------------

#[test]
fn recompute_normals_selected_submesh_updates_all_vertices() -> TestResult {
    let mut mesh = tent_mesh();
    let count = recompute_normals(&mut mesh, &select_submesh_only(0))?;
    assert_eq!(count, 5);
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.normal,
        tent_shared_normal(),
        "area-weighted average at the shared vertex",
    );
    approx_vec3(
        mesh_vertex(&mesh, 0, 1)?.normal,
        DVec3::Z,
        "face A vertex 1",
    );
    approx_vec3(
        mesh_vertex(&mesh, 0, 2)?.normal,
        DVec3::Z,
        "face A vertex 2",
    );
    approx_vec3(
        mesh_vertex(&mesh, 0, 3)?.normal,
        DVec3::Y,
        "face B vertex 3",
    );
    approx_vec3(
        mesh_vertex(&mesh, 0, 4)?.normal,
        DVec3::Y,
        "face B vertex 4",
    );
    for vertex_index in 0..5 {
        approx_scalar(
            mesh_vertex(&mesh, 0, vertex_index)?.normal.length(),
            1.0,
            "recomputed normals are unit",
        );
    }

    // `Selection::all` gives the same result.
    let mut all_mesh = tent_mesh();
    let all_selection = Selection::all(&all_mesh);
    assert_eq!(recompute_normals(&mut all_mesh, &all_selection)?, 5);
    for vertex_index in 0..5 {
        approx_vec3(
            mesh_vertex(&all_mesh, 0, vertex_index)?.normal,
            mesh_vertex(&mesh, 0, vertex_index)?.normal,
            "all selection matches submesh selection",
        );
    }
    Ok(())
}

#[test]
fn recompute_normals_selected_vertex_uses_adjacent_faces() -> TestResult {
    // Selecting only vertex 0 pulls in both adjacent faces.
    let original = tent_mesh();
    let mut mesh = original.clone();
    let count = recompute_normals(&mut mesh, &select_vertex_only(0, 0))?;
    assert_eq!(count, 1);
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.normal,
        tent_shared_normal(),
        "selected vertex accumulates both adjacent faces",
    );
    for vertex_index in 1..5 {
        assert_eq!(
            mesh_vertex(&mesh, 0, vertex_index)?,
            mesh_vertex(&original, 0, vertex_index)?,
            "unselected vertex {vertex_index} must be untouched"
        );
    }

    // Selecting only vertex 1 pulls in face A alone.
    let mut mesh = original.clone();
    let count = recompute_normals(&mut mesh, &select_vertex_only(0, 1))?;
    assert_eq!(count, 1);
    approx_vec3(mesh_vertex(&mesh, 0, 1)?.normal, DVec3::Z, "vertex 1");
    assert_eq!(mesh_vertex(&mesh, 0, 0)?, mesh_vertex(&original, 0, 0)?);

    // Empty selection changes nothing.
    let mut mesh = original.clone();
    assert_eq!(recompute_normals(&mut mesh, &Selection::new())?, 0);
    assert_eq!(mesh, original);
    Ok(())
}

#[test]
fn recompute_normals_selected_face_uses_only_that_face() -> TestResult {
    let original = tent_mesh();

    // Face A alone: every vertex of face A gets +Z, even the shared vertex 0.
    let mut mesh = original.clone();
    let count = recompute_normals(&mut mesh, &select_face_only(0, 0))?;
    assert_eq!(count, 3);
    for vertex_index in 0..3 {
        approx_vec3(
            mesh_vertex(&mesh, 0, vertex_index)?.normal,
            DVec3::Z,
            "face A contributes only its own normal",
        );
    }
    for vertex_index in 3..5 {
        assert_eq!(
            mesh_vertex(&mesh, 0, vertex_index)?,
            mesh_vertex(&original, 0, vertex_index)?,
            "unrelated face B vertices stay untouched"
        );
    }

    // Face B alone: vertices 0, 3, 4 get +Y.
    let mut mesh = original.clone();
    let count = recompute_normals(&mut mesh, &select_face_only(0, 1))?;
    assert_eq!(count, 3);
    for vertex_index in [0, 3, 4] {
        approx_vec3(
            mesh_vertex(&mesh, 0, vertex_index)?.normal,
            DVec3::Y,
            "face B contributes only its own normal",
        );
    }
    for vertex_index in [1, 2] {
        assert_eq!(
            mesh_vertex(&mesh, 0, vertex_index)?,
            mesh_vertex(&original, 0, vertex_index)?,
            "face A-only vertices stay untouched"
        );
    }
    Ok(())
}

#[test]
fn recompute_normals_union_does_not_double_count_contributing_faces() -> TestResult {
    // Face A plus explicitly selected vertex 0: face A is both a selected face
    // and adjacent to vertex 0, but it must contribute exactly once.
    let mut mesh = tent_mesh();
    let mut selection = select_face_only(0, 0);
    selection.select_vertex(0, 0);
    let count = recompute_normals(&mut mesh, &selection)?;
    assert_eq!(count, 3);
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.normal,
        tent_shared_normal(),
        "face A must not be counted twice",
    );
    // If face A were double weighted the result would be (0, 4, 2) normalized.
    let double_weighted = DVec3::new(0.0, 4.0, 2.0).normalize();
    assert!(
        (mesh_vertex(&mesh, 0, 0)?.normal - double_weighted).length() > 0.1,
        "double counting detected"
    );
    approx_vec3(mesh_vertex(&mesh, 0, 1)?.normal, DVec3::Z, "vertex 1");
    approx_vec3(mesh_vertex(&mesh, 0, 2)?.normal, DVec3::Z, "vertex 2");

    // Submesh plus explicitly selected vertex 0: the result is unchanged.
    let mut mesh = tent_mesh();
    let mut selection = select_submesh_only(0);
    selection.select_vertex(0, 0);
    let count = recompute_normals(&mut mesh, &selection)?;
    assert_eq!(count, 5);
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.normal,
        tent_shared_normal(),
        "submesh plus explicit vertex must not double count",
    );

    // Two explicitly selected vertices: the contributing face set is the
    // union of both adjacency sets, so vertex 1 still sees only face A.
    let mut mesh = tent_mesh();
    let mut selection = Selection::new();
    selection.select_vertex(0, 0).select_vertex(0, 1);
    let count = recompute_normals(&mut mesh, &selection)?;
    assert_eq!(count, 2);
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.normal,
        tent_shared_normal(),
        "vertex 0 sees both faces",
    );
    approx_vec3(
        mesh_vertex(&mesh, 0, 1)?.normal,
        DVec3::Z,
        "vertex 1 sees only face A",
    );
    Ok(())
}

#[test]
fn recompute_normals_skips_vertices_without_faces_and_cancelling_faces() -> TestResult {
    // Isolated vertex 3 is not referenced by any face.
    let isolated = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::new(9.0, 9.0, 9.0)),
            at(DVec3::new(1.0, 0.0, 0.0), DVec3::new(8.0, 8.0, 8.0)),
            at(DVec3::new(0.0, 1.0, 0.0), DVec3::new(7.0, 7.0, 7.0)),
            at(DVec3::new(5.0, 5.0, 5.0), DVec3::new(0.3, 0.4, 0.5)),
        ],
        vec![Face::triangle([0, 1, 2])],
    )]);
    let mut mesh = isolated.clone();
    assert_eq!(
        recompute_normals(&mut mesh, &select_vertex_only(0, 3))?,
        0,
        "an isolated selected vertex has no adjacent face"
    );
    assert_eq!(mesh, isolated, "isolated vertex normal stays untouched");

    // Submesh selection includes the isolated vertex in the affected set, but
    // it still has no contributing face and is not counted.
    let mut mesh = isolated.clone();
    let count = recompute_normals(&mut mesh, &select_submesh_only(0))?;
    assert_eq!(count, 3);
    assert_eq!(
        mesh_vertex(&mesh, 0, 3)?,
        mesh_vertex(&isolated, 0, 3)?,
        "isolated vertex normal stays untouched"
    );
    approx_vec3(
        mesh_vertex(&mesh, 0, 0)?.normal,
        DVec3::Z,
        "triangle normal",
    );

    // Opposite coincident faces cancel exactly: nothing is updated.
    let cancelling = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::new(1.0, 2.0, 3.0)),
            at(DVec3::new(1.0, 0.0, 0.0), DVec3::new(4.0, 5.0, 6.0)),
            at(DVec3::new(0.0, 1.0, 0.0), DVec3::new(7.0, 8.0, 9.0)),
        ],
        vec![Face::triangle([0, 1, 2]), Face::triangle([0, 2, 1])],
    )]);
    let mut mesh = cancelling.clone();
    assert_eq!(
        recompute_normals(&mut mesh, &select_submesh_only(0))?,
        0,
        "cancelling faces leave the normals untouched"
    );
    assert_eq!(mesh, cancelling);

    // A single degenerate (collinear) face has a zero Newell vector.
    let degenerate = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::new(1.0, 2.0, 3.0)),
            at(DVec3::new(1.0, 0.0, 0.0), DVec3::new(4.0, 5.0, 6.0)),
            at(DVec3::new(2.0, 0.0, 0.0), DVec3::new(7.0, 8.0, 9.0)),
        ],
        vec![Face::triangle([0, 1, 2])],
    )]);
    let mut mesh = degenerate.clone();
    assert_eq!(recompute_normals(&mut mesh, &select_submesh_only(0))?, 0);
    assert_eq!(mesh, degenerate);
    Ok(())
}

// ---------------------------------------------------------------------------
// Flipping faces
// ---------------------------------------------------------------------------

#[test]
fn flip_faces_reverses_winding_and_negates_referenced_normals() -> TestResult {
    let original = cube_mesh()?;
    let mut mesh = original.clone();
    let selection = select_face_only(0, 0);
    let count = flip_faces(&mut mesh, &selection)?;
    assert_eq!(count, 1);

    // Face 0 is the -Z quad with vertex indices [0, 1, 2, 3].
    assert_eq!(mesh_face(&mesh, 0, 0)?.indices, vec![3, 2, 1, 0]);
    approx_vec3(
        face_normal(&mesh, FaceId::new(0, 0))?,
        DVec3::Z,
        "flipped -Z face now has an algebraic +Z normal",
    );
    for vertex_index in 0..4 {
        approx_vec3(
            mesh_vertex(&mesh, 0, vertex_index)?.normal,
            DVec3::Z,
            "referenced vertex normal negated",
        );
    }
    for vertex_index in 4..24 {
        assert_eq!(
            mesh_vertex(&mesh, 0, vertex_index)?.normal,
            mesh_vertex(&original, 0, vertex_index)?.normal,
            "unreferenced vertex {vertex_index} normal unchanged"
        );
    }
    for face_index in 1..6 {
        assert_eq!(
            mesh_face(&mesh, 0, face_index)?.indices,
            mesh_face(&original, 0, face_index)?.indices,
            "other faces keep their winding"
        );
    }

    // Flipping again is an involution.
    assert_eq!(flip_faces(&mut mesh, &selection)?, 1);
    assert_eq!(mesh, original, "double flip restores the original mesh");

    // Whole-submesh selection flips all six cube faces.
    let mut mesh = original.clone();
    assert_eq!(flip_faces(&mut mesh, &select_submesh_only(0))?, 6);
    for face_index in 0..6 {
        let normal = face_normal(&mesh, FaceId::new(0, face_index))?;
        let original_normal = face_normal(&original, FaceId::new(0, face_index))?;
        approx_vec3(normal, -original_normal, "flipped face normal");
        assert_eq!(
            mesh_face(&mesh, 0, face_index)?.indices,
            mesh_face(&original, 0, face_index)?
                .indices
                .iter()
                .rev()
                .copied()
                .collect::<Vec<_>>(),
            "winding reversed"
        );
    }
    for vertex_index in 0..24 {
        approx_vec3(
            mesh_vertex(&mesh, 0, vertex_index)?.normal,
            -mesh_vertex(&original, 0, vertex_index)?.normal,
            "all referenced normals negated",
        );
    }

    // Explicit face plus its submesh is deduplicated.
    let mut mesh = original.clone();
    let mut selection = select_submesh_only(0);
    selection.select_face(0, 0);
    assert_eq!(
        flip_faces(&mut mesh, &selection)?,
        6,
        "deduplicated face count"
    );

    // Selected vertices alone flip no faces and touch no normals.
    let mut mesh = original.clone();
    assert_eq!(flip_faces(&mut mesh, &select_vertex_only(0, 0))?, 0);
    assert_eq!(mesh, original);
    Ok(())
}

#[test]
fn flip_faces_ignores_faces_covered_only_by_selected_vertices() -> TestResult {
    // Selecting all four vertices of face 0 does not flip the face: flipping
    // operates on explicit faces and selected submeshes only.
    let original = cube_mesh()?;
    let mut mesh = original.clone();
    let mut selection = Selection::new();
    for &vertex_index in mesh_face(&original, 0, 0)?.indices.iter() {
        selection.select_vertex(0, usize::try_from(vertex_index)?);
    }
    assert_eq!(flip_faces(&mut mesh, &selection)?, 0);
    assert_eq!(mesh, original);

    // A vertex shared by two faces is negated only once when the face is
    // flipped.
    let mut mesh = tent_mesh();
    for vertex in &mut mesh.submeshes[0].vertices {
        vertex.normal = DVec3::new(3.0, 4.0, 0.0);
    }
    let count = flip_faces(&mut mesh, &select_face_only(0, 0))?;
    assert_eq!(count, 1);
    for vertex_index in 0..3 {
        approx_vec3(
            mesh_vertex(&mesh, 0, vertex_index)?.normal,
            DVec3::new(-3.0, -4.0, 0.0),
            "shared vertex negated exactly once",
        );
    }
    for vertex_index in [3, 4] {
        approx_vec3(
            mesh_vertex(&mesh, 0, vertex_index)?.normal,
            DVec3::new(3.0, 4.0, 0.0),
            "unreferenced face B vertices unchanged",
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Double-sided toggling
// ---------------------------------------------------------------------------

#[test]
fn double_sided_set_and_toggle_semantics() -> TestResult {
    let original = cube_mesh()?;
    let mut mesh = original.clone();

    // Setting one face counts only when the flag actually changes.
    assert_eq!(
        set_double_sided(&mut mesh, &select_face_only(0, 2), true)?,
        1
    );
    assert!(mesh_face(&mesh, 0, 2)?.double_sided);
    for face_index in [0, 1, 3, 4, 5] {
        assert!(!mesh_face(&mesh, 0, face_index)?.double_sided);
    }
    assert_eq!(
        set_double_sided(&mut mesh, &select_face_only(0, 2), true)?,
        0,
        "already double-sided faces are not counted"
    );
    assert_eq!(
        set_double_sided(&mut mesh, &select_face_only(0, 2), false)?,
        1
    );
    assert!(!mesh_face(&mesh, 0, 2)?.double_sided);
    assert_eq!(
        set_double_sided(&mut mesh, &select_face_only(0, 2), false)?,
        0
    );

    // Selected vertices alone do not affect faces.
    assert_eq!(
        toggle_double_sided(&mut mesh, &select_vertex_only(0, 0))?,
        0
    );
    assert_eq!(mesh, original);

    // Toggle one face on and off.
    assert_eq!(toggle_double_sided(&mut mesh, &select_face_only(0, 1))?, 1);
    assert!(mesh_face(&mesh, 0, 1)?.double_sided);
    assert_eq!(toggle_double_sided(&mut mesh, &select_face_only(0, 1))?, 1);
    assert!(!mesh_face(&mesh, 0, 1)?.double_sided);

    // Toggle all faces through the submesh.
    assert_eq!(toggle_double_sided(&mut mesh, &select_submesh_only(0))?, 6);
    for face_index in 0..6 {
        assert!(mesh_face(&mesh, 0, face_index)?.double_sided);
    }
    assert_eq!(
        set_double_sided(&mut mesh, &select_submesh_only(0), true)?,
        0,
        "all faces already double-sided"
    );
    assert_eq!(toggle_double_sided(&mut mesh, &select_submesh_only(0))?, 6);
    for face_index in 0..6 {
        assert!(!mesh_face(&mesh, 0, face_index)?.double_sided);
    }

    // Submesh and explicit face selections are deduplicated.
    let mut selection = select_submesh_only(0);
    selection.select_face(0, 0);
    assert_eq!(toggle_double_sided(&mut mesh, &selection)?, 6);
    assert_eq!(set_double_sided(&mut mesh, &selection, false)?, 6);
    assert_eq!(set_double_sided(&mut mesh, &selection, false)?, 0);
    assert_eq!(mesh, original);

    // `Selection::all` behaves the same way.
    let all_selection = Selection::all(&mesh);
    assert_eq!(toggle_double_sided(&mut mesh, &all_selection)?, 6);
    for face_index in 0..6 {
        assert!(mesh_face(&mesh, 0, face_index)?.double_sided);
    }
    Ok(())
}

#[test]
fn double_sided_scopes_to_the_selected_submeshes() -> TestResult {
    let original = Mesh::from_submeshes(vec![
        create_plane(1.0, 1.0, false, Material::default())?,
        create_plane(2.0, 2.0, false, Material::default())?,
    ]);
    let mut mesh = original.clone();

    assert_eq!(toggle_double_sided(&mut mesh, &select_submesh_only(0))?, 1);
    assert!(mesh_face(&mesh, 0, 0)?.double_sided);
    assert!(
        !mesh_face(&mesh, 1, 0)?.double_sided,
        "unselected submesh keeps its single-sided face"
    );

    assert_eq!(
        set_double_sided(&mut mesh, &select_face_only(1, 0), true)?,
        1
    );
    assert!(mesh_face(&mesh, 1, 0)?.double_sided);
    assert!(mesh_face(&mesh, 0, 0)?.double_sided);

    // Selecting all four vertices of submesh 1's face does not target the face.
    let mut vertex_only = Selection::new();
    for vertex_index in 0..4 {
        vertex_only.select_vertex(1, vertex_index);
    }
    assert_eq!(set_double_sided(&mut mesh, &vertex_only, false)?, 0);
    assert!(mesh_face(&mesh, 1, 0)?.double_sided);

    // Switching submesh 0 off leaves the other submesh alone.
    assert_eq!(
        set_double_sided(&mut mesh, &select_submesh_only(0), false)?,
        1
    );
    assert!(!mesh_face(&mesh, 0, 0)?.double_sided);
    assert!(mesh_face(&mesh, 1, 0)?.double_sided);
    Ok(())
}

// ---------------------------------------------------------------------------
// UV projection
// ---------------------------------------------------------------------------

#[test]
fn planar_projection_all_axes_have_exact_raw_mappings() -> TestResult {
    // (axis, expected raw UV for vertices 0..4 of projection_mesh submesh 0)
    let cases = [
        (
            ProjectionAxis::X,
            [
                DVec2::new(3.0, -2.0),
                DVec2::new(-5.0, -4.0),
                DVec2::new(0.0, 0.0),
                DVec2::new(2.25, 1.5),
            ],
        ),
        (
            ProjectionAxis::Y,
            [
                DVec2::new(1.0, 3.0),
                DVec2::new(-2.0, -5.0),
                DVec2::new(0.0, 0.0),
                DVec2::new(0.5, 2.25),
            ],
        ),
        (
            ProjectionAxis::Z,
            [
                DVec2::new(1.0, -2.0),
                DVec2::new(-2.0, -4.0),
                DVec2::new(0.0, 0.0),
                DVec2::new(0.5, 1.5),
            ],
        ),
    ];
    let offset = DVec2::new(10.0, 20.0);
    let scale = DVec2::new(2.0, 3.0);

    for (axis, expected) in cases {
        let mut mesh = projection_mesh();
        let count = project_planar_uv(
            &mut mesh,
            &select_submesh_only(0),
            axis,
            DVec2::ONE,
            DVec2::ZERO,
        )?;
        assert_eq!(count, 4, "raw projection count");
        for (vertex_index, expected_uv) in expected.iter().enumerate() {
            approx_vec2(
                mesh_vertex(&mesh, 0, vertex_index)?.uv,
                *expected_uv,
                "raw planar mapping",
            );
        }

        let mut mesh = projection_mesh();
        let count = project_planar_uv(&mut mesh, &select_submesh_only(0), axis, scale, offset)?;
        assert_eq!(count, 4);
        for (vertex_index, raw) in expected.iter().enumerate() {
            approx_vec2(
                mesh_vertex(&mesh, 0, vertex_index)?.uv,
                *raw * scale + offset,
                "scaled and offset planar mapping",
            );
        }
        // Submesh 1 is outside the selection.
        assert_eq!(
            mesh.submeshes.get(1),
            projection_mesh().submeshes.get(1),
            "unselected submesh UVs untouched"
        );
    }
    Ok(())
}

#[test]
fn planar_projection_selection_scope_and_validation() -> TestResult {
    // Select a face: all four vertices are written.
    let mut mesh = projection_mesh();
    let count = project_planar_uv(
        &mut mesh,
        &select_face_only(0, 0),
        ProjectionAxis::Y,
        DVec2::new(2.0, 3.0),
        DVec2::new(10.0, 20.0),
    )?;
    assert_eq!(count, 4);
    approx_vec2(
        mesh_vertex(&mesh, 0, 0)?.uv,
        DVec2::new(12.0, 29.0),
        "face-selected vertex 0",
    );

    // Select one vertex: only that vertex changes.
    let original = projection_mesh();
    let mut mesh = original.clone();
    let count = project_planar_uv(
        &mut mesh,
        &select_vertex_only(0, 2),
        ProjectionAxis::X,
        DVec2::new(2.0, 3.0),
        DVec2::new(10.0, 20.0),
    )?;
    assert_eq!(count, 1);
    approx_vec2(
        mesh_vertex(&mesh, 0, 2)?.uv,
        DVec2::new(10.0, 20.0),
        "vertex-selected vertex 2",
    );
    for vertex_index in [0, 1, 3] {
        assert_eq!(
            mesh_vertex(&mesh, 0, vertex_index)?,
            mesh_vertex(&original, 0, vertex_index)?
        );
    }
    assert_eq!(mesh.submeshes.get(1), original.submeshes.get(1));

    // Empty selection.
    let state = mesh.clone();
    assert_eq!(
        project_planar_uv(
            &mut mesh,
            &Selection::new(),
            ProjectionAxis::Z,
            DVec2::ONE,
            DVec2::ZERO,
        )?,
        0
    );
    assert_eq!(mesh, state);

    // Validation.
    let mut mesh = original.clone();
    assert_invalid(
        project_planar_uv(
            &mut mesh,
            &select_submesh_only(0),
            ProjectionAxis::Z,
            DVec2::new(f64::NAN, 1.0),
            DVec2::ZERO,
        ),
        "NaN scale",
    );
    assert_invalid(
        project_planar_uv(
            &mut mesh,
            &select_submesh_only(0),
            ProjectionAxis::Z,
            DVec2::new(f64::INFINITY, 1.0),
            DVec2::ZERO,
        ),
        "infinite scale",
    );
    assert_invalid(
        project_planar_uv(
            &mut mesh,
            &select_submesh_only(0),
            ProjectionAxis::Z,
            DVec2::ONE,
            DVec2::new(0.0, f64::NAN),
        ),
        "NaN offset",
    );
    assert_eq!(
        mesh, original,
        "failed projections must not mutate the mesh"
    );
    Ok(())
}

/// Test-side oracle for the documented box projection mapping.
fn expected_box_uv(normal: DVec3, position: DVec3) -> DVec2 {
    let ax = normal.x.abs();
    let ay = normal.y.abs();
    let az = normal.z.abs();
    if ax >= ay && ax >= az {
        if normal.x >= 0.0 {
            DVec2::new(position.z, -position.y)
        } else {
            DVec2::new(-position.z, -position.y)
        }
    } else if ay >= az {
        if normal.y >= 0.0 {
            DVec2::new(position.x, position.z)
        } else {
            DVec2::new(position.x, -position.z)
        }
    } else if normal.z >= 0.0 {
        DVec2::new(position.x, -position.y)
    } else {
        DVec2::new(-position.x, -position.y)
    }
}

#[test]
fn box_projection_uses_dominant_axis_mapping_on_every_face() -> TestResult {
    for size in [DVec3::new(2.0, 4.0, 6.0), DVec3::new(3.0, 1.0, 2.0)] {
        let mut mesh = Mesh::from_submeshes(vec![create_box(size, Material::default())?]);
        let original = mesh.clone();
        let count = project_box_uv(
            &mut mesh,
            &select_submesh_only(0),
            DVec2::new(1.0, 1.0),
            DVec2::ZERO,
        )?;
        assert_eq!(count, 24);

        let mut all_written = HashSet::new();
        for face_index in 0..6 {
            let face = mesh_face(&mesh, 0, face_index)?;
            let normal = face_normal(&mesh, FaceId::new(0, face_index))?;
            for &index in &face.indices {
                let vertex_index = usize::try_from(index)?;
                all_written.insert(vertex_index);
                let vertex = mesh_vertex(&mesh, 0, vertex_index)?;
                approx_vec2(
                    vertex.uv,
                    expected_box_uv(normal, vertex.position),
                    "box projection mapping",
                );
                // The mapping depends only on the face normal, so every corner
                // of a face is consistent with that face's mapping.
                assert!(
                    (vertex.uv
                        - expected_box_uv(
                            normal,
                            original.submeshes[0].vertices[vertex_index].position
                        ))
                    .length()
                        <= EPS
                );
            }
        }
        assert_eq!(
            all_written.len(),
            24,
            "every dedicated box vertex is written"
        );
    }
    Ok(())
}

#[test]
fn box_projection_applies_scale_offset_and_selection_scope() -> TestResult {
    let original = Mesh::from_submeshes(vec![create_box(
        DVec3::new(2.0, 4.0, 6.0),
        Material::default(),
    )?]);
    let scale = DVec2::new(2.0, 0.5);
    let offset = DVec2::new(-1.0, 3.0);

    // Full submesh.
    let mut mesh = original.clone();
    assert_eq!(
        project_box_uv(&mut mesh, &select_submesh_only(0), scale, offset)?,
        24
    );
    for face_index in 0..6 {
        let face = mesh_face(&mesh, 0, face_index)?;
        let normal = face_normal(&mesh, FaceId::new(0, face_index))?;
        for &index in &face.indices {
            let vertex_index = usize::try_from(index)?;
            let vertex = mesh_vertex(&mesh, 0, vertex_index)?;
            approx_vec2(
                vertex.uv,
                expected_box_uv(normal, vertex.position) * scale + offset,
                "scaled and offset box mapping",
            );
        }
    }

    // Single face: only its four dedicated vertices are touched.
    let mut mesh = original.clone();
    assert_eq!(
        project_box_uv(&mut mesh, &select_face_only(0, 2), scale, offset)?,
        4
    );
    let normal = face_normal(&mesh, FaceId::new(0, 2))?;
    for &index in &mesh_face(&mesh, 0, 2)?.indices {
        let vertex_index = usize::try_from(index)?;
        let vertex = mesh_vertex(&mesh, 0, vertex_index)?;
        approx_vec2(
            vertex.uv,
            expected_box_uv(normal, vertex.position) * scale + offset,
            "selected-face mapping",
        );
    }
    for face_index in [0, 1, 3, 4, 5] {
        for &index in &mesh_face(&mesh, 0, face_index)?.indices {
            let vertex_index = usize::try_from(index)?;
            assert_eq!(
                mesh_vertex(&mesh, 0, vertex_index)?,
                mesh_vertex(&original, 0, vertex_index)?,
                "unselected face vertex untouched"
            );
        }
    }

    // Empty selection and a lone vertex do nothing.
    let mut mesh = original.clone();
    assert_eq!(
        project_box_uv(&mut mesh, &Selection::new(), scale, offset)?,
        0
    );
    assert_eq!(mesh, original);

    let mut mesh = original.clone();
    assert_eq!(
        project_box_uv(&mut mesh, &select_vertex_only(0, 0), scale, offset)?,
        0,
        "a lone selected vertex has no fully selected face"
    );
    assert_eq!(mesh, original);

    // Two submeshes: only the selected one is projected.
    let two_boxes = Mesh::from_submeshes(vec![
        create_box(DVec3::splat(2.0), Material::default())?,
        create_box(DVec3::splat(4.0), Material::default())?,
    ]);
    let mut mesh = two_boxes.clone();
    assert_eq!(
        project_box_uv(&mut mesh, &select_submesh_only(1), DVec2::ONE, DVec2::ZERO)?,
        24
    );
    assert_eq!(mesh.submeshes.first(), two_boxes.submeshes.first());
    assert_ne!(mesh.submeshes.get(1), two_boxes.submeshes.get(1));
    Ok(())
}

#[test]
fn box_projection_processes_faces_covered_by_selected_vertices() -> TestResult {
    // Single +Z triangle; selecting all three vertices makes it an affected
    // face even though no face or submesh was explicitly selected.
    let original = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(1.0, 2.0, 3.0), DVec3::Z),
            at(DVec3::new(2.0, 2.0, 3.0), DVec3::Z),
            at(DVec3::new(1.0, 3.0, 3.0), DVec3::Z),
        ],
        vec![Face::triangle([0, 1, 2])],
    )]);
    let mut selection = Selection::new();
    for vertex_index in 0..3 {
        selection.select_vertex(0, vertex_index);
    }
    let mut mesh = original.clone();
    let count = project_box_uv(&mut mesh, &selection, DVec2::ONE, DVec2::ZERO)?;
    assert_eq!(count, 3);
    let expected = [
        DVec2::new(1.0, -2.0),
        DVec2::new(2.0, -2.0),
        DVec2::new(1.0, -3.0),
    ];
    for (vertex_index, expected_uv) in expected.iter().enumerate() {
        approx_vec2(
            mesh_vertex(&mesh, 0, vertex_index)?.uv,
            *expected_uv,
            "+Z mapping",
        );
    }

    // With only two of the three vertices selected, the face is not fully
    // selected and nothing is written.
    let mut partial = Selection::new();
    partial.select_vertex(0, 0).select_vertex(0, 1);
    let mut mesh = original.clone();
    assert_eq!(
        project_box_uv(&mut mesh, &partial, DVec2::ONE, DVec2::ZERO)?,
        0
    );
    assert_eq!(mesh, original);
    Ok(())
}

#[test]
fn box_projection_tie_breaks_towards_x_and_skips_degenerate_faces() -> TestResult {
    // Face with normal (1, 1, 1) / sqrt(3): all components tie, so +X wins.
    let tie = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::ZERO),
            at(DVec3::new(1.0, -1.0, 0.0), DVec3::ZERO),
            at(DVec3::new(1.0, 0.0, -1.0), DVec3::ZERO),
        ],
        vec![Face::triangle([0, 1, 2])],
    )]);
    approx_vec3(
        face_normal(&tie, FaceId::new(0, 0))?,
        DVec3::splat(1.0).normalize(),
        "tie face normal",
    );
    let mut mesh = tie.clone();
    assert_eq!(
        project_box_uv(&mut mesh, &select_submesh_only(0), DVec2::ONE, DVec2::ZERO)?,
        3
    );
    approx_vec2(mesh_vertex(&mesh, 0, 0)?.uv, DVec2::new(0.0, 0.0), "tie v0");
    approx_vec2(mesh_vertex(&mesh, 0, 1)?.uv, DVec2::new(0.0, 1.0), "tie v1");
    approx_vec2(
        mesh_vertex(&mesh, 0, 2)?.uv,
        DVec2::new(-1.0, 0.0),
        "tie v2",
    );

    // Tilted normal (-1, 0, -0.5): dominant -X.
    let tilted = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::ZERO, DVec3::ZERO),
            at(DVec3::new(0.0, 1.0, 0.0), DVec3::ZERO),
            at(DVec3::new(0.5, 0.0, -1.0), DVec3::ZERO),
        ],
        vec![Face::triangle([0, 1, 2])],
    )]);
    let tilted_normal = face_normal(&tilted, FaceId::new(0, 0))?;
    assert!(tilted_normal.x < 0.0 && tilted_normal.x < tilted_normal.z);
    let mut mesh = tilted.clone();
    assert_eq!(
        project_box_uv(&mut mesh, &select_submesh_only(0), DVec2::ONE, DVec2::ZERO)?,
        3
    );
    approx_vec2(
        mesh_vertex(&mesh, 0, 0)?.uv,
        DVec2::new(0.0, 0.0),
        "tilted v0",
    );
    approx_vec2(
        mesh_vertex(&mesh, 0, 1)?.uv,
        DVec2::new(0.0, -1.0),
        "tilted v1",
    );
    approx_vec2(
        mesh_vertex(&mesh, 0, 2)?.uv,
        DVec2::new(1.0, 0.0),
        "tilted v2",
    );

    // A degenerate collinear face is skipped; the other face is projected.
    let mixed = Mesh::from_submeshes(vec![test_submesh(
        vec![
            at(DVec3::new(0.0, 0.0, 0.0), DVec3::ZERO),
            at(DVec3::new(1.0, 0.0, 0.0), DVec3::ZERO),
            at(DVec3::new(2.0, 0.0, 0.0), DVec3::ZERO),
            at(DVec3::new(0.0, 5.0, 0.0), DVec3::ZERO),
            at(DVec3::new(1.0, 5.0, 0.0), DVec3::ZERO),
            at(DVec3::new(0.0, 6.0, 0.0), DVec3::ZERO),
        ],
        vec![Face::triangle([0, 1, 2]), Face::triangle([3, 4, 5])],
    )]);
    let mut mesh = mixed.clone();
    for vertex in &mut mesh.submeshes[0].vertices {
        vertex.uv = DVec2::new(0.4, 0.6);
    }
    let before = mesh.clone();
    let count = project_box_uv(&mut mesh, &select_submesh_only(0), DVec2::ONE, DVec2::ZERO)?;
    assert_eq!(count, 3, "only the non-degenerate face is written");
    for vertex_index in 0..3 {
        assert_eq!(
            mesh_vertex(&mesh, 0, vertex_index)?.uv,
            DVec2::new(0.4, 0.6),
            "degenerate face vertices keep their UVs"
        );
    }
    approx_vec2(
        mesh_vertex(&mesh, 0, 3)?.uv,
        DVec2::new(0.0, -5.0),
        "mixed v3",
    );
    approx_vec2(
        mesh_vertex(&mesh, 0, 4)?.uv,
        DVec2::new(1.0, -5.0),
        "mixed v4",
    );
    approx_vec2(
        mesh_vertex(&mesh, 0, 5)?.uv,
        DVec2::new(0.0, -6.0),
        "mixed v5",
    );
    assert_ne!(mesh, before);
    Ok(())
}

#[test]
fn box_projection_shared_vertices_are_last_writer_wins() -> TestResult {
    // Two faces sharing vertices 0 and 1. Face A lies in the XY plane at
    // z = 0 (normal +Z); face B lies in the XZ plane at y = 2 (normal +Y).
    let vertices = vec![
        at(DVec3::new(0.0, 2.0, 0.0), DVec3::ZERO),
        at(DVec3::new(1.0, 2.0, 0.0), DVec3::ZERO),
        at(DVec3::new(0.0, 3.0, 0.0), DVec3::ZERO),
        at(DVec3::new(0.0, 2.0, -1.0), DVec3::ZERO),
    ];
    let face_a = Face::triangle([0, 1, 2]);
    let face_b = Face::triangle([0, 1, 3]);

    // Face A first, then face B: the +Y mapping overwrites the shared vertices.
    let mut mesh = Mesh::from_submeshes(vec![test_submesh(
        vertices.clone(),
        vec![face_a.clone(), face_b.clone()],
    )]);
    approx_vec3(
        face_normal(&mesh, FaceId::new(0, 0))?,
        DVec3::Z,
        "face A normal",
    );
    approx_vec3(
        face_normal(&mesh, FaceId::new(0, 1))?,
        DVec3::Y,
        "face B normal",
    );
    let count = project_box_uv(&mut mesh, &select_submesh_only(0), DVec2::ONE, DVec2::ZERO)?;
    assert_eq!(count, 4);
    // Shared vertex 0: face A wrote (0, -2); face B then wrote (0, 0).
    approx_vec2(
        mesh_vertex(&mesh, 0, 0)?.uv,
        DVec2::new(0.0, 0.0),
        "shared v0",
    );
    // Shared vertex 1: face A wrote (1, -2); face B then wrote (1, 0).
    approx_vec2(
        mesh_vertex(&mesh, 0, 1)?.uv,
        DVec2::new(1.0, 0.0),
        "shared v1",
    );
    approx_vec2(
        mesh_vertex(&mesh, 0, 2)?.uv,
        DVec2::new(0.0, -3.0),
        "face A-only v2",
    );
    approx_vec2(
        mesh_vertex(&mesh, 0, 3)?.uv,
        DVec2::new(0.0, -1.0),
        "face B-only v3",
    );

    // Reversing the face order reverses which mapping is applied last.
    let mut mesh = Mesh::from_submeshes(vec![test_submesh(vertices, vec![face_b, face_a])]);
    approx_vec3(
        face_normal(&mesh, FaceId::new(0, 0))?,
        DVec3::Y,
        "reordered A",
    );
    approx_vec3(
        face_normal(&mesh, FaceId::new(0, 1))?,
        DVec3::Z,
        "reordered B",
    );
    let count = project_box_uv(&mut mesh, &select_submesh_only(0), DVec2::ONE, DVec2::ZERO)?;
    assert_eq!(count, 4);
    // Now face A (+Z) is processed last and wins the shared vertices.
    approx_vec2(
        mesh_vertex(&mesh, 0, 0)?.uv,
        DVec2::new(0.0, -2.0),
        "reordered shared v0",
    );
    approx_vec2(
        mesh_vertex(&mesh, 0, 1)?.uv,
        DVec2::new(1.0, -2.0),
        "reordered shared v1",
    );
    Ok(())
}

#[test]
fn box_projection_validates_parameters() -> TestResult {
    let original = cube_mesh()?;
    let mut mesh = original.clone();
    let selection = select_submesh_only(0);
    assert_invalid(
        project_box_uv(
            &mut mesh,
            &selection,
            DVec2::new(f64::NAN, 1.0),
            DVec2::ZERO,
        ),
        "NaN scale",
    );
    assert_invalid(
        project_box_uv(
            &mut mesh,
            &selection,
            DVec2::new(1.0, f64::INFINITY),
            DVec2::ZERO,
        ),
        "infinite scale",
    );
    assert_invalid(
        project_box_uv(&mut mesh, &selection, DVec2::ONE, DVec2::new(f64::NAN, 0.0)),
        "NaN offset",
    );
    assert_invalid(
        project_box_uv(&mut mesh, &selection, DVec2::ONE, DVec2::INFINITY),
        "infinite offset",
    );
    assert_eq!(mesh, original);
    Ok(())
}

// ---------------------------------------------------------------------------
// UV offset / scale / set
// ---------------------------------------------------------------------------

/// A mesh for UV offset/scale/set tests: submesh 0 is a unit square with the
/// four corner UVs; submesh 1 is a triangle with uniform UVs.
fn uv_edit_mesh() -> Mesh {
    let first = test_submesh(
        vec![
            Vertex::with_attributes(DVec3::new(0.0, 0.0, 0.0), DVec3::Z, DVec2::new(0.0, 0.0)),
            Vertex::with_attributes(DVec3::new(1.0, 0.0, 0.0), DVec3::Z, DVec2::new(1.0, 0.0)),
            Vertex::with_attributes(DVec3::new(1.0, 1.0, 0.0), DVec3::Z, DVec2::new(1.0, 1.0)),
            Vertex::with_attributes(DVec3::new(0.0, 1.0, 0.0), DVec3::Z, DVec2::new(0.0, 1.0)),
        ],
        vec![Face::quad([0, 1, 2, 3])],
    );
    let second = test_submesh(
        vec![
            Vertex::with_attributes(DVec3::new(5.0, 0.0, 0.0), DVec3::Z, DVec2::new(0.25, 0.75)),
            Vertex::with_attributes(DVec3::new(6.0, 0.0, 0.0), DVec3::Z, DVec2::new(0.3, 0.7)),
            Vertex::with_attributes(DVec3::new(5.0, 1.0, 0.0), DVec3::Z, DVec2::new(0.35, 0.65)),
        ],
        vec![Face::triangle([0, 1, 2])],
    );
    Mesh::from_submeshes(vec![first, second])
}

#[test]
fn offset_uv_adds_delta_to_selected_vertices_only() -> TestResult {
    let original = uv_edit_mesh();
    let mut mesh = original.clone();
    let delta = DVec2::new(0.5, -0.25);
    let count = offset_uv(&mut mesh, &select_face_only(0, 0), delta)?;
    assert_eq!(count, 4);
    for vertex_index in 0..4 {
        let before = mesh_vertex(&original, 0, vertex_index)?.uv;
        approx_vec2(
            mesh_vertex(&mesh, 0, vertex_index)?.uv,
            before + delta,
            "offset UV",
        );
    }
    assert_eq!(mesh.submeshes.get(1), original.submeshes.get(1));

    // Single vertex.
    let mut mesh = original.clone();
    assert_eq!(offset_uv(&mut mesh, &select_vertex_only(0, 2), delta)?, 1);
    approx_vec2(
        mesh_vertex(&mesh, 0, 2)?.uv,
        DVec2::new(1.5, 0.75),
        "single offset UV",
    );
    for vertex_index in [0, 1, 3] {
        assert_eq!(
            mesh_vertex(&mesh, 0, vertex_index)?,
            mesh_vertex(&original, 0, vertex_index)?
        );
    }

    // Deduplicated count across submesh + face + vertex selections.
    let mut selection = select_submesh_only(0);
    selection.select_face(0, 0).select_vertex(0, 0);
    let mut mesh = original.clone();
    assert_eq!(offset_uv(&mut mesh, &selection, delta)?, 4);

    // Empty selection.
    let state = mesh.clone();
    assert_eq!(offset_uv(&mut mesh, &Selection::new(), delta)?, 0);
    assert_eq!(mesh, state);
    Ok(())
}

#[test]
fn scale_uv_scales_around_pivot() -> TestResult {
    let original = uv_edit_mesh();
    let mut mesh = original.clone();
    let scale = DVec2::new(2.0, 0.5);
    let pivot = DVec2::new(0.5, 0.5);
    let count = scale_uv(&mut mesh, &select_submesh_only(0), scale, pivot)?;
    assert_eq!(count, 4);
    let expected = [
        DVec2::new(-0.5, 0.25),
        DVec2::new(1.5, 0.25),
        DVec2::new(1.5, 0.75),
        DVec2::new(-0.5, 0.75),
    ];
    for (vertex_index, expected_uv) in expected.iter().enumerate() {
        approx_vec2(
            mesh_vertex(&mesh, 0, vertex_index)?.uv,
            *expected_uv,
            "scaled UV",
        );
    }
    assert_eq!(mesh.submeshes.get(1), original.submeshes.get(1));

    // Zero scale is allowed: it collapses every selected UV onto the pivot.
    let mut mesh = original.clone();
    assert_eq!(
        scale_uv(
            &mut mesh,
            &select_vertex_only(1, 1),
            DVec2::ZERO,
            DVec2::new(2.0, 3.0)
        )?,
        1
    );
    approx_vec2(
        mesh_vertex(&mesh, 1, 1)?.uv,
        DVec2::new(2.0, 3.0),
        "zero scale collapses onto the pivot",
    );
    for vertex_index in [0, 2] {
        assert_eq!(
            mesh_vertex(&mesh, 1, vertex_index)?,
            mesh_vertex(&original, 1, vertex_index)?
        );
    }

    // Empty selection.
    let state = original.clone();
    let mut mesh = original.clone();
    assert_eq!(scale_uv(&mut mesh, &Selection::new(), scale, pivot)?, 0);
    assert_eq!(mesh, state);
    Ok(())
}

#[test]
fn set_uv_overwrites_only_selected_vertices() -> TestResult {
    let original = uv_edit_mesh();
    let value = DVec2::new(0.123, 0.456);

    // Two vertices from different submeshes.
    let mut mesh = original.clone();
    let mut selection = Selection::new();
    selection.select_vertex(0, 0).select_vertex(1, 2);
    assert_eq!(set_uv(&mut mesh, &selection, value)?, 2);
    approx_vec2(mesh_vertex(&mesh, 0, 0)?.uv, value, "submesh 0 vertex 0");
    approx_vec2(mesh_vertex(&mesh, 1, 2)?.uv, value, "submesh 1 vertex 2");
    for vertex_index in [1, 2, 3] {
        assert_eq!(
            mesh_vertex(&mesh, 0, vertex_index)?,
            mesh_vertex(&original, 0, vertex_index)?
        );
    }
    for vertex_index in [0, 1] {
        assert_eq!(
            mesh_vertex(&mesh, 1, vertex_index)?,
            mesh_vertex(&original, 1, vertex_index)?
        );
    }

    // Submesh + face + vertex: deduplicated count and full coverage.
    let mut mesh = original.clone();
    let mut selection = select_submesh_only(0);
    selection.select_face(0, 0).select_vertex(0, 0);
    assert_eq!(set_uv(&mut mesh, &selection, value)?, 4);
    for vertex_index in 0..4 {
        approx_vec2(mesh_vertex(&mesh, 0, vertex_index)?.uv, value, "set UV");
    }
    assert_eq!(mesh.submeshes.get(1), original.submeshes.get(1));

    // Empty selection is a no-op.
    let state = mesh.clone();
    assert_eq!(set_uv(&mut mesh, &Selection::new(), value)?, 0);
    assert_eq!(mesh, state);
    Ok(())
}

#[test]
fn uv_edit_operations_validate_parameters() {
    let original = uv_edit_mesh();
    let mut mesh = original.clone();
    let selection = select_submesh_only(0);

    assert_invalid(
        offset_uv(&mut mesh, &selection, DVec2::new(f64::NAN, 0.0)),
        "NaN offset",
    );
    assert_invalid(
        offset_uv(&mut mesh, &selection, DVec2::INFINITY),
        "infinite offset",
    );
    assert_invalid(
        scale_uv(
            &mut mesh,
            &selection,
            DVec2::new(f64::INFINITY, 1.0),
            DVec2::ZERO,
        ),
        "infinite scale",
    );
    assert_invalid(
        scale_uv(&mut mesh, &selection, DVec2::ONE, DVec2::new(0.0, f64::NAN)),
        "NaN pivot",
    );
    assert_invalid(
        set_uv(&mut mesh, &selection, DVec2::new(0.0, f64::NAN)),
        "NaN UV value",
    );
    assert_invalid(
        set_uv(&mut mesh, &selection, DVec2::INFINITY),
        "infinite UV value",
    );
    assert_eq!(mesh, original, "failed UV edits must not mutate the mesh");
}

// ---------------------------------------------------------------------------
// Procedural primitives
// ---------------------------------------------------------------------------

#[test]
fn create_box_has_24_vertices_six_quads_outward_normals_and_full_uvs() -> TestResult {
    let material = custom_material();
    let size = DVec3::new(2.0, 4.0, 6.0);
    let submesh = create_box(size, material.clone())?;

    assert!(submesh.name.is_none());
    assert_eq!(submesh.material, material);
    assert_eq!(
        submesh.provenance.source_format,
        MeshSourceFormat::Generated
    );
    assert_eq!(submesh.provenance.builder_index, 0);
    assert_eq!(submesh.provenance.material_index, 0);
    assert_eq!(submesh.provenance.source_path, None);
    assert_eq!(submesh.provenance.first_line, 0);
    assert_eq!(submesh.provenance.last_line, 0);

    assert_eq!(submesh.vertices.len(), 24);
    assert_eq!(submesh.faces.len(), 6);
    assert_eq!(submesh.triangle_count(), 12);

    let mesh = Mesh::from_submeshes(vec![submesh.clone()]);
    assert_eq!(mesh.vertex_count(), 24);
    assert_eq!(mesh.face_count(), 6);
    mesh.validate()?;

    let bounds = mesh.bounds().ok_or("box bounds missing")?;
    approx_vec3(bounds.min, DVec3::new(-1.0, -2.0, -3.0), "box min");
    approx_vec3(bounds.max, DVec3::new(1.0, 2.0, 3.0), "box max");
    approx_vec3(bounds.center(), DVec3::ZERO, "box center");

    // Face order: -Z, +Z, +X, -X, +Y, -Y.
    let expected_normals = [
        DVec3::NEG_Z,
        DVec3::Z,
        DVec3::X,
        DVec3::NEG_X,
        DVec3::Y,
        DVec3::NEG_Y,
    ];
    let expected_uvs = [
        DVec2::new(0.0, 0.0),
        DVec2::new(1.0, 0.0),
        DVec2::new(1.0, 1.0),
        DVec2::new(0.0, 1.0),
    ];
    let mut referenced = HashSet::new();

    for (face_index, expected_normal) in expected_normals.iter().enumerate() {
        let face = mesh_face(&mesh, 0, face_index)?;
        assert_eq!(face.indices.len(), 4, "box faces are quads");
        assert!(!face.double_sided);

        let normal = face_normal(&mesh, FaceId::new(0, face_index))?;
        approx_vec3(normal, *expected_normal, "box face normal");
        approx_vec3(
            mesh.submeshes[0]
                .face_normal(face_index)
                .ok_or("Mesh::face_normal returned None")?,
            *expected_normal,
            "box normal agrees with Mesh::face_normal",
        );

        let mut center = DVec3::ZERO;
        for (corner, &index) in face.indices.iter().enumerate() {
            let vertex_index = usize::try_from(index)?;
            assert!(
                referenced.insert(vertex_index),
                "each box vertex belongs to exactly one face"
            );
            let vertex = mesh_vertex(&mesh, 0, vertex_index)?;
            approx_vec3(vertex.normal, *expected_normal, "box vertex normal");
            approx_scalar(vertex.normal.length(), 1.0, "box vertex normal unit");
            center += vertex.position;
            approx_vec2(
                vertex.uv,
                expected_uvs[corner],
                "box face UV corner (top-left, top-right, bottom-right, bottom-left)",
            );
            assert!(
                vertex.uv.x >= 0.0
                    && vertex.uv.x <= 1.0
                    && vertex.uv.y >= 0.0
                    && vertex.uv.y <= 1.0,
                "box UVs stay within 0..=1"
            );
        }
        center /= 4.0;
        assert!(
            normal.dot(center) > 0.0,
            "face {face_index} normal must point away from the centre"
        );
    }
    assert_eq!(referenced.len(), 24, "all 24 box vertices are referenced");
    Ok(())
}

#[test]
fn create_box_rejects_non_positive_or_non_finite_sizes() {
    let invalid = [
        DVec3::ZERO,
        DVec3::new(0.0, 1.0, 1.0),
        DVec3::new(1.0, 0.0, 1.0),
        DVec3::new(1.0, 1.0, 0.0),
        DVec3::new(-1.0, 1.0, 1.0),
        DVec3::new(1.0, -2.0, 1.0),
        DVec3::new(1.0, 1.0, -2.0),
        DVec3::new(f64::NAN, 1.0, 1.0),
        DVec3::new(1.0, f64::INFINITY, 1.0),
    ];
    for size in invalid {
        assert_invalid(create_box(size, Material::default()), "invalid box size");
    }
    // Small positive sizes are accepted.
    let tiny = create_box(DVec3::splat(1e-3), Material::default());
    assert!(tiny.is_ok());
}

#[test]
fn create_plane_layout_bounds_uvs_and_normal() -> TestResult {
    let material = custom_material();
    let submesh = create_plane(4.0, 2.0, false, material.clone())?;

    assert!(submesh.name.is_none());
    assert_eq!(submesh.material, material);
    assert_eq!(
        submesh.provenance.source_format,
        MeshSourceFormat::Generated
    );
    assert_eq!(submesh.vertices.len(), 4);
    assert_eq!(submesh.faces.len(), 1);
    assert_eq!(submesh.triangle_count(), 2);

    let mesh = Mesh::from_submeshes(vec![submesh.clone()]);
    let face = mesh_face(&mesh, 0, 0)?;
    assert_eq!(face.indices.len(), 4, "plane is a single quad");
    assert!(!face.double_sided);

    mesh.validate()?;
    let bounds = mesh.bounds().ok_or("plane bounds missing")?;
    approx_vec3(bounds.min, DVec3::new(-2.0, -1.0, 0.0), "plane min");
    approx_vec3(bounds.max, DVec3::new(2.0, 1.0, 0.0), "plane max");
    approx_vec3(bounds.center(), DVec3::ZERO, "plane center");

    approx_vec3(
        face_normal(&mesh, FaceId::new(0, 0))?,
        DVec3::Z,
        "plane normal",
    );
    approx_vec3(
        mesh.submeshes[0]
            .face_normal(0)
            .ok_or("plane Mesh::face_normal returned None")?,
        DVec3::Z,
        "plane agrees with library normal",
    );

    // Top-left UV (0, 0): -X is left, +Y is up, +Z is the front normal.
    let corners = [
        (DVec3::new(-2.0, 1.0, 0.0), DVec2::new(0.0, 0.0)),
        (DVec3::new(2.0, 1.0, 0.0), DVec2::new(1.0, 0.0)),
        (DVec3::new(2.0, -1.0, 0.0), DVec2::new(1.0, 1.0)),
        (DVec3::new(-2.0, -1.0, 0.0), DVec2::new(0.0, 1.0)),
    ];
    for (position, expected_uv) in corners {
        let vertex = submesh
            .vertices
            .iter()
            .find(|vertex| vertex.position.distance(position) <= EPS)
            .ok_or("plane corner missing")?;
        approx_vec2(vertex.uv, expected_uv, "plane corner UV");
        approx_vec3(vertex.normal, DVec3::Z, "plane corner normal");
        assert!(vertex.uv.x >= 0.0 && vertex.uv.x <= 1.0);
        assert!(vertex.uv.y >= 0.0 && vertex.uv.y <= 1.0);
    }

    // Winding: bottom-left -> bottom-right -> top-right -> top-left gives +Z.
    let ordered: Vec<DVec3> = face
        .indices
        .iter()
        .map(|index| -> Result<DVec3, Box<dyn std::error::Error>> {
            Ok(submesh
                .vertices
                .get(usize::try_from(*index)?)
                .ok_or("plane index missing")?
                .position)
        })
        .collect::<Result<_, _>>()?;
    let edge_x = ordered[1] - ordered[0];
    let edge_y = ordered[2] - ordered[0];
    assert!(edge_x.cross(edge_y).z > 0.0, "winding must be outward +Z");
    Ok(())
}

#[test]
fn create_plane_double_sided_and_invalid_dimensions() -> TestResult {
    let single = create_plane(1.0, 1.0, false, Material::default())?;
    assert!(!single.faces[0].double_sided);
    let double = create_plane(1.0, 1.0, true, Material::default())?;
    assert!(double.faces[0].double_sided);
    let double_mesh = Mesh::from_submeshes(vec![double]);
    double_mesh.validate()?;
    approx_vec3(
        face_normal(&double_mesh, FaceId::new(0, 0))?,
        DVec3::Z,
        "double-sided plane keeps its front normal",
    );

    for (width, height) in [
        (0.0, 1.0),
        (-1.0, 1.0),
        (1.0, 0.0),
        (1.0, -1.0),
        (f64::NAN, 1.0),
        (1.0, f64::INFINITY),
    ] {
        assert_invalid(
            create_plane(width, height, false, Material::default()),
            "invalid plane dimensions",
        );
    }
    Ok(())
}

#[test]
fn create_cylinder_with_caps_has_expected_counts_bounds_and_outward_winding() -> TestResult {
    let radius = 2.0;
    let height = 4.0;
    let segments = 8usize;
    let material = custom_material();
    let submesh = create_cylinder(radius, height, 8, true, material.clone())?;

    assert!(submesh.name.is_none());
    assert_eq!(submesh.material, material);
    assert_eq!(
        submesh.provenance.source_format,
        MeshSourceFormat::Generated
    );
    assert_eq!(submesh.vertices.len(), 4 * segments + 4);
    assert_eq!(submesh.faces.len(), 3 * segments);
    assert_eq!(submesh.triangle_count(), 4 * segments);
    let mesh = submesh_mesh(&submesh)?;
    // Layout: side quads, then top-cap triangles, then bottom-cap triangles.
    for face_index in 0..segments {
        let face = mesh_face(&mesh, 0, face_index)?;
        assert_eq!(face.indices.len(), 4, "side face {face_index} is a quad");
    }
    for face_index in segments..3 * segments {
        let face = mesh_face(&mesh, 0, face_index)?;
        assert_eq!(face.indices.len(), 3, "cap face {face_index} is a triangle");
    }

    mesh.validate()?;
    let bounds = mesh.bounds().ok_or("cylinder bounds missing")?;
    approx_vec3(
        bounds.min,
        DVec3::new(-radius, -height * 0.5, -radius),
        "cylinder min",
    );
    approx_vec3(
        bounds.max,
        DVec3::new(radius, height * 0.5, radius),
        "cylinder max",
    );

    // Side faces: radial outward normals, smooth radial vertex normals, UV seam
    // spans 1/segments per quad with no squeezed final sector.
    for face_index in 0..segments {
        let face = mesh_face(&mesh, 0, face_index)?;
        let normal = face_normal(&mesh, FaceId::new(0, face_index))?;
        let mut center = DVec3::ZERO;
        let mut u_min = f64::INFINITY;
        let mut u_max = f64::NEG_INFINITY;
        for (corner, &index) in face.indices.iter().enumerate() {
            let vertex = mesh_vertex(&mesh, 0, usize::try_from(index)?)?;
            center += vertex.position;
            u_min = u_min.min(vertex.uv.x);
            u_max = u_max.max(vertex.uv.x);
            assert!(vertex.uv.x >= 0.0 && vertex.uv.x <= 1.0, "side u in range");
            assert!(vertex.uv.y == 0.0 || vertex.uv.y == 1.0, "side v is 0 or 1");
            // top row v = 0, bottom row v = 1, in the order
            // [top_next, bottom_next, bottom_i, top_i].
            let expected_v = if corner == 0 || corner == 3 { 0.0 } else { 1.0 };
            assert_eq!(vertex.uv.y, expected_v, "side row v");
            let radial = DVec3::new(vertex.position.x, 0.0, vertex.position.z).normalize();
            approx_vec3(vertex.normal, radial, "smooth radial side normal");
            approx_scalar(vertex.normal.length(), 1.0, "side normal unit");
            approx_scalar(vertex.position.y.abs(), height * 0.5, "side row height");
            approx_scalar(
                (vertex.position.x * vertex.position.x + vertex.position.z * vertex.position.z)
                    .sqrt(),
                radius,
                "side radius",
            );
            // Smooth normals at the quad corners deviate from the quad's
            // geometric normal by at most half a segment (22.5 degrees for
            // eight segments), so cos(22.5) ~= 0.9239 is the lower bound.
            assert!(
                normal.dot(vertex.normal) > 0.9,
                "face normal agrees with vertex normal"
            );
        }
        center /= 4.0;
        let radial = DVec3::new(center.x, 0.0, center.z).normalize();
        approx_vec3(normal, radial, "side face normal is radial");
        assert!(
            normal.dot(center) > 0.0,
            "side face points away from the axis"
        );
        approx_scalar(u_max - u_min, 1.0 / segments as f64, "no squeezed UV seam");
        let expected_min = face_index as f64 / segments as f64;
        approx_scalar(u_min, expected_min, "side quad u start");
        approx_scalar(
            u_max,
            expected_min + 1.0 / segments as f64,
            "side quad u end",
        );
    }

    // Top cap: +Y normals, planar UVs, cap triangles only.
    for face_index in segments..2 * segments {
        let face = mesh_face(&mesh, 0, face_index)?;
        let normal = face_normal(&mesh, FaceId::new(0, face_index))?;
        approx_vec3(normal, DVec3::Y, "top cap normal");
        for &index in &face.indices {
            let vertex = mesh_vertex(&mesh, 0, usize::try_from(index)?)?;
            approx_vec3(vertex.normal, DVec3::Y, "top cap vertex normal");
            approx_scalar(vertex.position.y, height * 0.5, "top cap height");
            assert!(vertex.uv.x >= 0.0 && vertex.uv.x <= 1.0);
            assert!(vertex.uv.y >= 0.0 && vertex.uv.y <= 1.0);
        }
    }
    // Bottom cap: -Y normals.
    for face_index in 2 * segments..3 * segments {
        let face = mesh_face(&mesh, 0, face_index)?;
        let normal = face_normal(&mesh, FaceId::new(0, face_index))?;
        approx_vec3(normal, DVec3::NEG_Y, "bottom cap normal");
        for &index in &face.indices {
            let vertex = mesh_vertex(&mesh, 0, usize::try_from(index)?)?;
            approx_vec3(vertex.normal, DVec3::NEG_Y, "bottom cap vertex normal");
            approx_scalar(vertex.position.y, -height * 0.5, "bottom cap height");
            assert!(vertex.uv.x >= 0.0 && vertex.uv.x <= 1.0);
            assert!(vertex.uv.y >= 0.0 && vertex.uv.y <= 1.0);
        }
    }

    // Every vertex is referenced, every normal is unit, every UV is in 0..=1.
    let mut referenced = HashSet::new();
    for face in &submesh.faces {
        for &index in &face.indices {
            referenced.insert(usize::try_from(index)?);
        }
    }
    assert_eq!(referenced.len(), submesh.vertices.len());
    for vertex in &submesh.vertices {
        approx_scalar(vertex.normal.length(), 1.0, "cylinder normal unit");
        assert!(
            vertex.uv.x >= 0.0 && vertex.uv.x <= 1.0,
            "cylinder u in range"
        );
        assert!(
            vertex.uv.y >= 0.0 && vertex.uv.y <= 1.0,
            "cylinder v in range"
        );
    }

    // Seam columns are duplicated at u = 0 and u = 1.
    for row_start in [0usize, segments + 1] {
        let first = mesh_vertex(&mesh, 0, row_start)?;
        let last = mesh_vertex(&mesh, 0, row_start + segments)?;
        approx_vec3(first.position, last.position, "seam position duplicated");
        approx_vec3(first.normal, last.normal, "seam normal duplicated");
        approx_scalar(first.uv.x, 0.0, "seam start u");
        approx_scalar(last.uv.x, 1.0, "seam end u");
    }

    // Dedicated cap vertices: top centre, top ring, bottom centre, bottom ring.
    let top_center_index = 2 * (segments + 1);
    let top_ring_start = top_center_index + 1;
    let bottom_center_index = top_ring_start + segments;
    let bottom_ring_start = bottom_center_index + 1;
    assert_eq!(bottom_ring_start + segments, submesh.vertices.len());

    let top_center = mesh_vertex(&mesh, 0, top_center_index)?;
    approx_vec3(
        top_center.position,
        DVec3::new(0.0, height * 0.5, 0.0),
        "top centre",
    );
    approx_vec2(top_center.uv, DVec2::new(0.5, 0.5), "top centre UV");
    approx_vec3(top_center.normal, DVec3::Y, "top centre normal");
    let bottom_center = mesh_vertex(&mesh, 0, bottom_center_index)?;
    approx_vec3(
        bottom_center.position,
        DVec3::new(0.0, -height * 0.5, 0.0),
        "bottom centre",
    );
    approx_vec2(bottom_center.uv, DVec2::new(0.5, 0.5), "bottom centre UV");
    approx_vec3(bottom_center.normal, DVec3::NEG_Y, "bottom centre normal");

    let top_ring_first = mesh_vertex(&mesh, 0, top_ring_start)?;
    approx_vec3(
        top_ring_first.position,
        DVec3::new(radius, height * 0.5, 0.0),
        "top ring first",
    );
    approx_vec2(top_ring_first.uv, DVec2::new(0.0, 0.5), "top ring first UV");
    let bottom_ring_first = mesh_vertex(&mesh, 0, bottom_ring_start)?;
    approx_vec3(
        bottom_ring_first.position,
        DVec3::new(radius, -height * 0.5, 0.0),
        "bottom ring first",
    );
    approx_vec2(
        bottom_ring_first.uv,
        DVec2::new(0.0, 0.5),
        "bottom ring first UV",
    );

    // Cap normals point away from the origin.
    assert!(face_normal(&mesh, FaceId::new(0, segments))?.dot(top_center.position) > 0.0);
    assert!(face_normal(&mesh, FaceId::new(0, 2 * segments))?.dot(bottom_center.position) > 0.0);
    Ok(())
}

fn submesh_mesh(submesh: &SubMesh) -> Result<Mesh, Box<dyn std::error::Error>> {
    Ok(Mesh::from_submeshes(vec![submesh.clone()]))
}

#[test]
fn create_cylinder_without_caps_has_no_cap_faces_and_full_seam_uv() -> TestResult {
    let radius = 1.5;
    let height = 3.0;
    let segments = 5usize;
    let submesh = create_cylinder(radius, height, 5, false, Material::default())?;
    assert_eq!(submesh.vertices.len(), 2 * (segments + 1));
    assert_eq!(submesh.faces.len(), segments);
    let mesh = submesh_mesh(&submesh)?;
    mesh.validate()?;

    let mut u_values = Vec::new();
    for face_index in 0..segments {
        let face = mesh_face(&mesh, 0, face_index)?;
        assert_eq!(face.indices.len(), 4);
        assert!(!face.double_sided);
        let normal = face_normal(&mesh, FaceId::new(0, face_index))?;
        let mut center = DVec3::ZERO;
        let mut u_min = f64::INFINITY;
        let mut u_max = f64::NEG_INFINITY;
        for &index in &face.indices {
            let vertex = mesh_vertex(&mesh, 0, usize::try_from(index)?)?;
            center += vertex.position;
            u_min = u_min.min(vertex.uv.x);
            u_max = u_max.max(vertex.uv.x);
            approx_vec3(
                vertex.normal,
                DVec3::new(vertex.position.x, 0.0, vertex.position.z).normalize(),
                "radial normal",
            );
            assert_eq!(vertex.normal.y, 0.0, "no cap means purely radial normals");
            approx_scalar(
                (vertex.position.x * vertex.position.x + vertex.position.z * vertex.position.z)
                    .sqrt(),
                radius,
                "radius",
            );
            approx_scalar(vertex.position.y.abs(), height * 0.5, "height");
            assert!(vertex.uv.x >= 0.0 && vertex.uv.x <= 1.0);
            assert!(vertex.uv.y == 0.0 || vertex.uv.y == 1.0);
        }
        center /= 4.0;
        let radial = DVec3::new(center.x, 0.0, center.z).normalize();
        approx_vec3(normal, radial, "outward side normal");
        approx_scalar(
            u_max - u_min,
            1.0 / segments as f64,
            "seamless u width per quad",
        );
        u_values.push((u_min, u_max));
    }
    // u covers 0..=1 across the five sectors, including the seam quad
    // [0.8, 1.0], so the final sector is not squeezed.
    approx_scalar(u_values[0].0, 0.0, "first u start");
    approx_scalar(u_values[0].1, 0.2, "first u end");
    approx_scalar(u_values[segments - 1].0, 0.8, "seam u start");
    approx_scalar(u_values[segments - 1].1, 1.0, "seam u end");
    let mut all_u: Vec<f64> = submesh.vertices.iter().map(|vertex| vertex.uv.x).collect();
    all_u.sort_by(f64::total_cmp);
    approx_scalar(all_u[0], 0.0, "min u");
    approx_scalar(all_u[all_u.len() - 1], 1.0, "max u");

    // No vertex lies on the axis: there are no cap centres or cap triangles.
    assert!(submesh
        .vertices
        .iter()
        .all(|vertex| vertex.position.x != 0.0 || vertex.position.z != 0.0));

    // The minimal three-segment cylinder works both with and without caps.
    let bare = create_cylinder(1.0, 2.0, 3, false, Material::default())?;
    assert_eq!(bare.vertices.len(), 8);
    assert_eq!(bare.faces.len(), 3);
    let bare_mesh = submesh_mesh(&bare)?;
    bare_mesh.validate()?;
    for face_index in 0..3 {
        let normal = face_normal(&bare_mesh, FaceId::new(0, face_index))?;
        assert!(normal.z.is_finite() && normal.length() > 0.99);
    }
    let capped = create_cylinder(1.0, 2.0, 3, true, Material::default())?;
    assert_eq!(capped.vertices.len(), 4 * 3 + 4);
    assert_eq!(capped.faces.len(), 3 * 3);
    let capped_mesh = submesh_mesh(&capped)?;
    capped_mesh.validate()?;
    Ok(())
}

#[test]
fn create_cylinder_rejects_invalid_parameters() {
    let material = Material::default;
    for (radius, height) in [
        (0.0, 1.0),
        (-1.0, 1.0),
        (f64::NAN, 1.0),
        (f64::INFINITY, 1.0),
        (1.0, 0.0),
        (1.0, -1.0),
        (1.0, f64::NAN),
        (1.0, f64::INFINITY),
    ] {
        assert_invalid(
            create_cylinder(radius, height, 8, true, material()),
            "invalid cylinder radius/height",
        );
    }
    for segments in [0u32, 1, 2] {
        assert_invalid(
            create_cylinder(1.0, 2.0, segments, true, material()),
            "cylinder needs at least three segments",
        );
    }
    assert!(create_cylinder(1.0, 2.0, 3, false, material()).is_ok());
}

#[test]
fn recompute_normals_on_cylinder_matches_smooth_sides_and_caps() -> TestResult {
    let segments = 8usize;
    let radius = 2.0;
    let height = 4.0;
    // Deliberately wrong normals so the recomputation is observable.
    let mut mesh = submesh_mesh(&create_cylinder(
        radius,
        height,
        8,
        true,
        Material::default(),
    )?)?;
    for vertex in &mut mesh.submeshes[0].vertices {
        vertex.normal = DVec3::new(0.1, 0.2, 0.3);
    }
    let count = recompute_normals(&mut mesh, &select_submesh_only(0))?;
    assert_eq!(count, 4 * segments + 4, "every cylinder vertex is updated");

    let mut referenced = HashSet::new();
    for face_index in 0..mesh.submeshes[0].faces.len() {
        let face = mesh_face(&mesh, 0, face_index)?;
        let normal = face_normal(&mesh, FaceId::new(0, face_index))?;
        approx_scalar(normal.length(), 1.0, "recomputed face normal unit");
        for &index in &face.indices {
            let vertex_index = usize::try_from(index)?;
            referenced.insert(vertex_index);
            let vertex = mesh_vertex(&mesh, 0, vertex_index)?;
            approx_scalar(vertex.normal.length(), 1.0, "recomputed vertex normal unit");
            assert!(
                normal.dot(vertex.normal) > 0.9,
                "recomputed normals follow their adjacent face (face {face_index})"
            );
            if face_index < segments {
                assert_eq!(
                    vertex.normal.y, 0.0,
                    "side normals have no vertical component"
                );
            } else if face_index < 2 * segments {
                approx_vec3(vertex.normal, DVec3::Y, "top cap normal");
            } else {
                approx_vec3(vertex.normal, DVec3::NEG_Y, "bottom cap normal");
            }
        }
    }
    assert_eq!(referenced.len(), 4 * segments + 4);

    // Interior side vertices (two adjacent quads) recover the analytic radial
    // normal; seam columns only have one adjacent quad and take that quad's
    // face normal, which is still outward.
    for column in 1..segments {
        for row_start in [0usize, segments + 1] {
            let vertex = mesh_vertex(&mesh, 0, row_start + column)?;
            let radial = DVec3::new(vertex.position.x, 0.0, vertex.position.z).normalize();
            approx_vec3(vertex.normal, radial, "interior side normal is radial");
        }
    }
    Ok(())
}

#[test]
fn primitives_round_trip_through_editing_operations() -> TestResult {
    // Box: recomputing normals reproduces the authored flat face normals.
    let mut box_mesh = cube_mesh()?;
    let original = box_mesh.clone();
    let all = Selection::all(&box_mesh);
    assert_eq!(recompute_normals(&mut box_mesh, &all)?, 24);
    for face_index in 0..6 {
        let normal = face_normal(&box_mesh, FaceId::new(0, face_index))?;
        for &index in &mesh_face(&box_mesh, 0, face_index)?.indices {
            approx_vec3(
                mesh_vertex(&box_mesh, 0, usize::try_from(index)?)?.normal,
                normal,
                "recomputed box normals match flat face normals",
            );
        }
    }

    // Planar Z projection with the plane's own normalisation reproduces the
    // plane primitive's UV convention (top-left 0,0).
    let mut plane_mesh =
        Mesh::from_submeshes(vec![create_plane(4.0, 2.0, false, Material::default())?]);
    let plane_uvs: Vec<DVec2> = plane_mesh.submeshes[0]
        .vertices
        .iter()
        .map(|vertex| vertex.uv)
        .collect();
    let count = project_planar_uv(
        &mut plane_mesh,
        &select_submesh_only(0),
        ProjectionAxis::Z,
        DVec2::new(0.25, 0.5),
        DVec2::new(0.5, 0.5),
    )?;
    assert_eq!(count, 4);
    for (vertex_index, expected_uv) in plane_uvs.iter().enumerate() {
        approx_vec2(
            mesh_vertex(&plane_mesh, 0, vertex_index)?.uv,
            *expected_uv,
            "planar projection reproduces the plane UV layout",
        );
    }

    // Flip and double-side the box as an integration sanity check.
    let mut box_mesh = original.clone();
    let all = Selection::all(&box_mesh);
    assert_eq!(flip_faces(&mut box_mesh, &all)?, 6);
    for face_index in 0..6 {
        approx_vec3(
            face_normal(&box_mesh, FaceId::new(0, face_index))?,
            -face_normal(&original, FaceId::new(0, face_index))?,
            "flipped box face normal",
        );
    }
    let all = Selection::all(&box_mesh);
    assert_eq!(set_double_sided(&mut box_mesh, &all, true)?, 6);
    for face in &box_mesh.submeshes[0].faces {
        assert!(face.double_sided);
    }
    box_mesh.validate()?;

    // Cylinder: box projection picks per-face mappings and keeps UVs finite.
    let mut cylinder_mesh =
        submesh_mesh(&create_cylinder(1.0, 2.0, 6, true, Material::default())?)?;
    let count = project_box_uv(
        &mut cylinder_mesh,
        &select_submesh_only(0),
        DVec2::new(0.25, 0.25),
        DVec2::new(0.5, 0.5),
    )?;
    assert_eq!(count, cylinder_mesh.vertex_count());
    for vertex in &cylinder_mesh.submeshes[0].vertices {
        assert!(vertex.uv.is_finite());
    }
    cylinder_mesh.validate()?;
    Ok(())
}
