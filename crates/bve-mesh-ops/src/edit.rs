//! In-editor mesh editing primitives: selections, affine transforms, normals,
//! double-sided toggling, UV projection/edit operations, and procedural
//! primitives.
//!
//! # Conventions
//!
//! * All geometry stays in openBVE's native **left-handed** coordinates
//!   (`+X` right, `+Y` up, `+Z` forward); no renderer handedness conversion is
//!   applied here. Positions, normals, and UVs are `f64`.
//! * A face's geometric normal is its algebraic Newell normal: the
//!   unnormalized Newell vector is `2 * area * unit_normal`, so for a triangle
//!   it is `(p1 - p0) x (p2 - p0)` before normalization. Outward winding is
//!   the winding that makes this algebraic normal point away from the solid,
//!   matching openBVE's `Cube` / `AddFace` convention. Every primitive in this
//!   module emits outward algebraic winding; no display-side winding flip is
//!   baked in.
//! * `+u` points right and `+v` points down in texture space (openBVE
//!   convention).
//!
//! # Selections
//!
//! A [`Selection`] stores three independent sets: explicitly selected
//! submeshes, faces, and vertices. Resolution is an additive union:
//!
//! * a selected submesh implies **all** of its faces and vertices;
//! * a selected face implies all of its vertices;
//! * selected vertices apply directly.
//!
//! `deselect_*` only removes the explicit entry. A face is still affected
//! while its submesh is selected, and a vertex is still affected while a
//! selected face or submesh references it. Call [`Selection::clear`] (or build
//! a fresh selection) to drop everything.
//!
//! Every operation validates the full selection against the mesh and returns
//! [`MeshOpError::InvalidData`] for an out-of-range submesh, face, or vertex
//! index. Resolution also validates that every face index in the mesh points
//! at an existing vertex, so malformed topology is rejected before anything is
//! mutated.

use std::collections::{BTreeMap, BTreeSet};

use bve_formats::mesh::{
    BuilderProvenance, Face, Material, Mesh, MeshSourceFormat, SubMesh, Vertex,
};
use glam::{DQuat, DVec2, DVec3};

use crate::error::{MeshOpError, Result};

/// Length below which a Newell vector is treated as degenerate (zero area).
///
/// This matches
/// [`SubMesh::face_normal`](bve_formats::mesh::SubMesh::face_normal)'s
/// threshold; a degenerate face reports a zero normal rather than a random
/// direction.
const NORMAL_EPSILON: f64 = 1e-20;

/// Builds an invalid-data diagnostic.
fn invalid(message: impl Into<String>) -> MeshOpError {
    MeshOpError::invalid_data(message)
}

// ---------------------------------------------------------------------------
// Identifiers and selection
// ---------------------------------------------------------------------------

/// Identifier of a polygon face inside a [`Mesh`].
///
/// Faces are addressed by their owning submesh and their index within that
/// submesh's `faces` vector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FaceId {
    /// Zero-based index of the submesh that owns the face.
    pub submesh: usize,
    /// Zero-based index of the face within the owning submesh.
    pub face: usize,
}

impl FaceId {
    /// Creates a face identifier from a submesh index and a face index.
    #[must_use]
    pub const fn new(submesh: usize, face: usize) -> Self {
        Self { submesh, face }
    }
}

/// Identifier of a vertex inside a [`Mesh`].
///
/// Vertices are addressed by their owning submesh and their index within that
/// submesh's `vertices` vector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VertexId {
    /// Zero-based index of the submesh that owns the vertex.
    pub submesh: usize,
    /// Zero-based index of the vertex within the owning submesh.
    pub vertex: usize,
}

impl VertexId {
    /// Creates a vertex identifier from a submesh index and a vertex index.
    #[must_use]
    pub const fn new(submesh: usize, vertex: usize) -> Self {
        Self { submesh, vertex }
    }
}

/// An additive set of selected submeshes, faces, and vertices.
///
/// See the [module documentation](self) for the resolution rules. All three
/// sets are stored independently, so builders may be chained:
///
/// ```
/// use bve_formats::mesh::Mesh;
/// use bve_mesh_ops::edit::Selection;
///
/// let mesh = Mesh::default();
/// let mut selection = Selection::new();
/// selection.select_submesh(0).select_face(0, 1).select_vertex(0, 3);
/// assert!(!selection.is_empty());
/// let all = Selection::all(&mesh);
/// assert!(all.is_empty());
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    submeshes: BTreeSet<usize>,
    faces: BTreeSet<FaceId>,
    vertices: BTreeSet<VertexId>,
}

impl Selection {
    /// Creates an empty selection.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Checks explicit builder membership without expanding its faces.
    #[must_use]
    pub fn contains_submesh(&self, index: usize) -> bool {
        self.submeshes.contains(&index)
    }

    /// Checks explicit face membership during incremental box selection.
    #[must_use]
    pub fn contains_face(&self, id: FaceId) -> bool {
        self.faces.contains(&id)
    }

    /// Checks explicit vertex membership during incremental box selection.
    #[must_use]
    pub fn contains_vertex(&self, id: VertexId) -> bool {
        self.vertices.contains(&id)
    }

    /// Selects every submesh, face, and vertex currently present in `mesh`.
    ///
    /// An empty mesh produces an empty selection. Because resolution is
    /// additive, later `deselect_*` calls only remove explicit entries; use
    /// [`Selection::clear`] to start over.
    #[must_use]
    pub fn all(mesh: &Mesh) -> Self {
        let mut selection = Self::new();
        selection.submeshes.extend(0..mesh.submeshes.len());
        for (submesh_index, submesh) in mesh.submeshes.iter().enumerate() {
            selection
                .faces
                .extend((0..submesh.faces.len()).map(|face| FaceId::new(submesh_index, face)));
            selection.vertices.extend(
                (0..submesh.vertices.len()).map(|vertex| VertexId::new(submesh_index, vertex)),
            );
        }
        selection
    }

    /// Returns `true` when no submesh, face, or vertex is explicitly selected.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.submeshes.is_empty() && self.faces.is_empty() && self.vertices.is_empty()
    }

    /// Removes every explicit submesh, face, and vertex selection.
    pub fn clear(&mut self) {
        self.submeshes.clear();
        self.faces.clear();
        self.vertices.clear();
    }

    /// Selects a whole submesh (all of its faces and vertices).
    pub fn select_submesh(&mut self, submesh: usize) -> &mut Self {
        self.submeshes.insert(submesh);
        self
    }

    /// Selects one face of a submesh.
    pub fn select_face(&mut self, submesh: usize, face: usize) -> &mut Self {
        self.faces.insert(FaceId::new(submesh, face));
        self
    }

    /// Selects one vertex of a submesh.
    pub fn select_vertex(&mut self, submesh: usize, vertex: usize) -> &mut Self {
        self.vertices.insert(VertexId::new(submesh, vertex));
        self
    }

    /// Removes the explicit selection of a whole submesh.
    ///
    /// Explicitly selected faces and vertices of that submesh remain selected.
    pub fn deselect_submesh(&mut self, submesh: usize) -> &mut Self {
        self.submeshes.remove(&submesh);
        self
    }

    /// Removes the explicit selection of one face.
    ///
    /// The face remains affected while its submesh is selected; its vertices
    /// may also remain affected through other selected faces, vertices, or
    /// submeshes.
    pub fn deselect_face(&mut self, submesh: usize, face: usize) -> &mut Self {
        self.faces.remove(&FaceId::new(submesh, face));
        self
    }

    /// Removes the explicit selection of one vertex.
    ///
    /// The vertex remains affected while a selected face references it or
    /// while its submesh is selected.
    pub fn deselect_vertex(&mut self, submesh: usize, vertex: usize) -> &mut Self {
        self.vertices.remove(&VertexId::new(submesh, vertex));
        self
    }

    /// Iterates over the explicitly selected submesh indices in ascending order.
    pub fn submeshes(&self) -> impl Iterator<Item = usize> + '_ {
        self.submeshes.iter().copied()
    }

    /// Iterates over the explicitly selected faces in ascending order.
    ///
    /// Faces implied by selected submeshes are not listed; use
    /// [`Selection::resolve_faces`] for the fully resolved set.
    pub fn faces(&self) -> impl Iterator<Item = FaceId> + '_ {
        self.faces.iter().copied()
    }

    /// Iterates over the explicitly selected vertices in ascending order.
    ///
    /// Vertices implied by selected submeshes or faces are not listed; use
    /// [`Selection::resolve_vertices`] for the fully resolved set.
    pub fn vertices(&self) -> impl Iterator<Item = VertexId> + '_ {
        self.vertices.iter().copied()
    }

    /// Resolves this selection against `mesh` and returns every affected face.
    ///
    /// The result is the union of explicitly selected faces and all faces of
    /// explicitly selected submeshes. Selected vertices do not imply faces.
    ///
    /// # Errors
    ///
    /// Returns [`MeshOpError::InvalidData`] when any selected submesh, face,
    /// or vertex index is out of range, or when any face in the mesh
    /// references a vertex that does not exist.
    pub fn resolve_faces(&self, mesh: &Mesh) -> Result<BTreeSet<FaceId>> {
        Ok(resolve_selection(mesh, self)?.faces)
    }

    /// Resolves this selection against `mesh` and returns every affected
    /// vertex.
    ///
    /// The result is the union of explicitly selected vertices, vertices
    /// referenced by selected faces, and all vertices of selected submeshes.
    ///
    /// # Errors
    ///
    /// Returns [`MeshOpError::InvalidData`] when any selected submesh, face,
    /// or vertex index is out of range, or when any face in the mesh
    /// references a vertex that does not exist.
    pub fn resolve_vertices(&self, mesh: &Mesh) -> Result<BTreeSet<VertexId>> {
        Ok(resolve_selection(mesh, self)?.vertices)
    }
}

/// Fully resolved selection sets for one mesh.
struct ResolvedSelection {
    /// Explicitly selected faces plus every face of every selected submesh.
    faces: BTreeSet<FaceId>,
    /// Every affected vertex.
    vertices: BTreeSet<VertexId>,
    /// Explicitly selected vertices (the ones that pull in adjacent faces for
    /// [`recompute_normals`]).
    explicit_vertices: BTreeSet<VertexId>,
    /// Every face whose vertices are all affected. Always a superset of
    /// `faces`; used for winding flips under reflection and for box UV
    /// projection.
    covering_faces: BTreeSet<FaceId>,
}

/// Validates a selection against `mesh` and expands it into resolved sets.
///
/// Besides the selected indices, this validates every face index in the mesh
/// (needed to compute `covering_faces`), so callers can rely on all face
/// indices being in range afterwards.
fn resolve_selection(mesh: &Mesh, selection: &Selection) -> Result<ResolvedSelection> {
    let mut faces = BTreeSet::new();
    let mut vertices = BTreeSet::new();
    let mut explicit_vertices = BTreeSet::new();

    for &submesh_index in &selection.submeshes {
        let submesh = mesh.submeshes.get(submesh_index).ok_or_else(|| {
            invalid(format!(
                "selection references submesh {submesh_index}, but the mesh contains {} submesh(es)",
                mesh.submeshes.len()
            ))
        })?;
        vertices
            .extend((0..submesh.vertices.len()).map(|vertex| VertexId::new(submesh_index, vertex)));
        faces.extend((0..submesh.faces.len()).map(|face| FaceId::new(submesh_index, face)));
    }

    for &face_id in &selection.faces {
        let submesh = mesh.submeshes.get(face_id.submesh).ok_or_else(|| {
            invalid(format!(
                "selection references face {} of submesh {}, but the mesh contains {} submesh(es)",
                face_id.face,
                face_id.submesh,
                mesh.submeshes.len()
            ))
        })?;
        let face = submesh.faces.get(face_id.face).ok_or_else(|| {
            invalid(format!(
                "selection references face {} of submesh {}, but the submesh contains {} face(s)",
                face_id.face,
                face_id.submesh,
                submesh.faces.len()
            ))
        })?;
        for &index in &face.indices {
            let vertex_index = usize::try_from(index).map_err(|_| {
                invalid(format!(
                    "face {} of submesh {} has vertex index {index}, which does not fit in usize",
                    face_id.face, face_id.submesh
                ))
            })?;
            if vertex_index >= submesh.vertices.len() {
                return Err(invalid(format!(
                    "face {} of submesh {} references vertex {vertex_index}, but the submesh has {} vertex/vertices",
                    face_id.face,
                    face_id.submesh,
                    submesh.vertices.len()
                )));
            }
            vertices.insert(VertexId::new(face_id.submesh, vertex_index));
        }
        faces.insert(face_id);
    }

    for &vertex_id in &selection.vertices {
        let submesh = mesh.submeshes.get(vertex_id.submesh).ok_or_else(|| {
            invalid(format!(
                "selection references vertex {} of submesh {}, but the mesh contains {} submesh(es)",
                vertex_id.vertex,
                vertex_id.submesh,
                mesh.submeshes.len()
            ))
        })?;
        if vertex_id.vertex >= submesh.vertices.len() {
            return Err(invalid(format!(
                "selection references vertex {} of submesh {}, but the submesh has {} vertex/vertices",
                vertex_id.vertex,
                vertex_id.submesh,
                submesh.vertices.len()
            )));
        }
        explicit_vertices.insert(vertex_id);
        vertices.insert(vertex_id);
    }

    let mut covering_faces = BTreeSet::new();
    for (submesh_index, submesh) in mesh.submeshes.iter().enumerate() {
        for (face_index, face) in submesh.faces.iter().enumerate() {
            let mut covered = !face.indices.is_empty();
            for &index in &face.indices {
                let vertex_index = usize::try_from(index).map_err(|_| {
                    invalid(format!(
                        "face {face_index} of submesh {submesh_index} has vertex index {index}, which does not fit in usize"
                    ))
                })?;
                if vertex_index >= submesh.vertices.len() {
                    return Err(invalid(format!(
                        "face {face_index} of submesh {submesh_index} references vertex {vertex_index}, but the submesh has {} vertex/vertices",
                        submesh.vertices.len()
                    )));
                }
                if !vertices.contains(&VertexId::new(submesh_index, vertex_index)) {
                    covered = false;
                }
            }
            if covered {
                covering_faces.insert(FaceId::new(submesh_index, face_index));
            }
        }
    }

    Ok(ResolvedSelection {
        faces,
        vertices,
        explicit_vertices,
        covering_faces,
    })
}

/// Returns a mutable reference to a selected vertex, or an error if it has
/// disappeared from the mesh.
fn selected_vertex_mut(mesh: &mut Mesh, id: VertexId) -> Result<&mut Vertex> {
    mesh.submeshes
        .get_mut(id.submesh)
        .and_then(|submesh| submesh.vertices.get_mut(id.vertex))
        .ok_or_else(|| {
            invalid(format!(
                "vertex {} of submesh {} is out of range",
                id.vertex, id.submesh
            ))
        })
}

fn check_finite_scalar(value: f64, name: &str) -> Result<()> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(invalid(format!("{name} must be finite, got {value}")))
    }
}

fn check_finite_vec2(value: DVec2, name: &str) -> Result<()> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(invalid(format!(
            "{name} must be finite, got ({}, {})",
            value.x, value.y
        )))
    }
}

fn check_finite_vec3(value: DVec3, name: &str) -> Result<()> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(invalid(format!(
            "{name} must be finite, got ({}, {}, {})",
            value.x, value.y, value.z
        )))
    }
}

// ---------------------------------------------------------------------------
// Affine transforms
// ---------------------------------------------------------------------------

/// Translates every selected vertex by `delta` in native openBVE coordinates.
///
/// Normals are directions and are left untouched. Explicitly selected
/// vertices, vertices of selected faces, and all vertices of selected
/// submeshes are translated; all other vertices are untouched.
///
/// Returns the number of translated vertices.
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when `delta` is not finite or when the
/// selection references out-of-range indices.
pub fn translate(mesh: &mut Mesh, selection: &Selection, delta: DVec3) -> Result<usize> {
    check_finite_vec3(delta, "translation delta")?;
    let resolved = resolve_selection(mesh, selection)?;
    for vertex_id in &resolved.vertices {
        selected_vertex_mut(mesh, *vertex_id)?.position += delta;
    }
    Ok(resolved.vertices.len())
}

/// Rotates every selected vertex and normal about `pivot` around `axis`.
///
/// `axis` must be finite and non-zero; it is normalized internally. The
/// rotation is the standard right-handed rotation (`glam::DQuat::from_axis_angle`):
/// looking from the tip of `axis` towards the origin, a positive
/// `angle_radians` turns counter-clockwise. In openBVE's left-handed world this
/// maps `+Z` to `+X` for `+90°` about `+Y`, i.e. a clockwise yaw when looking
/// down on a map drawn with `+Z` up-screen.
///
/// Positions are rotated as `pivot + rotation * (p - pivot)`. Normals are
/// rotated as directions (`rotation * n`, no pivot translation, no
/// renormalization), so unit normals stay unit and zero normals ("auto
/// calculate") stay zero. Vertices outside the selection are untouched.
///
/// Returns the number of rotated vertices.
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when `axis` is zero or non-finite,
/// when `angle_radians` or `pivot` is not finite, or when the selection
/// references out-of-range indices.
pub fn rotate(
    mesh: &mut Mesh,
    selection: &Selection,
    axis: DVec3,
    angle_radians: f64,
    pivot: DVec3,
) -> Result<usize> {
    check_finite_vec3(axis, "rotation axis")?;
    check_finite_scalar(angle_radians, "rotation angle")?;
    check_finite_vec3(pivot, "rotation pivot")?;
    let max_abs = axis.x.abs().max(axis.y.abs()).max(axis.z.abs());
    if max_abs == 0.0 {
        return Err(invalid("rotation axis must be non-zero, got (0, 0, 0)"));
    }
    // Scale by the largest component first so extreme (but finite) axes cannot
    // overflow or underflow while normalizing.
    let unit_axis = (axis / max_abs).normalize();
    let rotation = DQuat::from_axis_angle(unit_axis, angle_radians);

    let resolved = resolve_selection(mesh, selection)?;
    for vertex_id in &resolved.vertices {
        let vertex = selected_vertex_mut(mesh, *vertex_id)?;
        vertex.position = pivot + rotation * (vertex.position - pivot);
        vertex.normal = rotation * vertex.normal;
    }
    Ok(resolved.vertices.len())
}

/// Scales every selected vertex about `pivot` by per-axis `factors`.
///
/// Positions become `pivot + factors * (p - pivot)` (component-wise).
/// Normals are transformed by the normalized inverse-transpose
/// `normalize(n / factors)`; zero normals stay zero.
///
/// When the product of the factors is negative (an odd number of negative
/// axes, a reflection), winding of the affected faces is reversed so that
/// their algebraic outward normals stay consistent with the transformed
/// vertex normals. Affected faces are all faces whose vertices are entirely
/// selected: explicit faces, every face of selected submeshes, and any other
/// face whose vertices were all selected individually. Faces with at least one
/// unselected vertex keep their current winding, so a partially selected face
/// can end up with a geometric normal that no longer matches its transformed
/// vertex normals; select whole faces or the submesh when reflecting.
///
/// Returns the number of scaled vertices.
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when `factors` or `pivot` is not
/// finite, when any factor is zero, or when the selection references
/// out-of-range indices.
pub fn scale(
    mesh: &mut Mesh,
    selection: &Selection,
    factors: DVec3,
    pivot: DVec3,
) -> Result<usize> {
    check_finite_vec3(factors, "scale factors")?;
    check_finite_vec3(pivot, "scale pivot")?;
    if factors.x == 0.0 || factors.y == 0.0 || factors.z == 0.0 {
        return Err(invalid(format!(
            "scale factors must be non-zero on every axis, got ({}, {}, {})",
            factors.x, factors.y, factors.z
        )));
    }
    let negative_count = [factors.x, factors.y, factors.z]
        .into_iter()
        .filter(|factor| *factor < 0.0)
        .count();
    let reverses_winding = negative_count % 2 == 1;

    let resolved = resolve_selection(mesh, selection)?;
    for vertex_id in &resolved.vertices {
        let vertex = selected_vertex_mut(mesh, *vertex_id)?;
        vertex.position = pivot + (vertex.position - pivot) * factors;
        if vertex.normal.length_squared() > 0.0 {
            let transformed = DVec3::new(
                vertex.normal.x / factors.x,
                vertex.normal.y / factors.y,
                vertex.normal.z / factors.z,
            );
            let length = transformed.length();
            if length > 0.0 && length.is_finite() {
                vertex.normal = transformed / length;
            }
        }
    }

    if reverses_winding {
        for face_id in &resolved.covering_faces {
            let submesh = mesh
                .submeshes
                .get_mut(face_id.submesh)
                .ok_or_else(|| invalid(format!("face submesh {} disappeared", face_id.submesh)))?;
            let face = submesh.faces.get_mut(face_id.face).ok_or_else(|| {
                invalid(format!(
                    "face {} of submesh {} disappeared",
                    face_id.face, face_id.submesh
                ))
            })?;
            face.indices.reverse();
        }
    }

    Ok(resolved.vertices.len())
}

// ---------------------------------------------------------------------------
// Normals
// ---------------------------------------------------------------------------

/// Looks up the position of a vertex referenced by a face.
fn face_vertex_position(submesh: &SubMesh, face_id: FaceId, index: u32) -> Result<DVec3> {
    let vertex_index = usize::try_from(index).map_err(|_| {
        invalid(format!(
            "face {} of submesh {} has vertex index {index}, which does not fit in usize",
            face_id.face, face_id.submesh
        ))
    })?;
    let vertex = submesh.vertices.get(vertex_index).ok_or_else(|| {
        invalid(format!(
            "face {} of submesh {} references vertex {vertex_index}, but the submesh has {} vertex/vertices",
            face_id.face,
            face_id.submesh,
            submesh.vertices.len()
        ))
    })?;
    if !vertex.position.is_finite() {
        return Err(invalid(format!(
            "vertex {vertex_index} of submesh {} (referenced by face {}) has a non-finite position",
            face_id.submesh, face_id.face
        )));
    }
    Ok(vertex.position)
}

/// Computes the unnormalized Newell vector of a face.
///
/// The vector has length `2 * area`, so it is zero for a degenerate face and
/// can be summed directly for area-weighted smooth normals.
fn newell_vector(mesh: &Mesh, face_id: FaceId) -> Result<DVec3> {
    let submesh = mesh.submeshes.get(face_id.submesh).ok_or_else(|| {
        invalid(format!(
            "face {} of submesh {} does not exist: the mesh contains {} submesh(es)",
            face_id.face,
            face_id.submesh,
            mesh.submeshes.len()
        ))
    })?;
    let face = submesh.faces.get(face_id.face).ok_or_else(|| {
        invalid(format!(
            "face {} of submesh {} does not exist: the submesh contains {} face(s)",
            face_id.face,
            face_id.submesh,
            submesh.faces.len()
        ))
    })?;
    let count = face.indices.len();
    if count < 3 {
        return Err(invalid(format!(
            "face {} of submesh {} has {count} vertices; at least three are required",
            face_id.face, face_id.submesh
        )));
    }

    let mut normal = DVec3::ZERO;
    for offset in 0..count {
        let current = *face.indices.get(offset).ok_or_else(|| {
            invalid(format!(
                "face {} of submesh {} is missing vertex index {offset}",
                face_id.face, face_id.submesh
            ))
        })?;
        let next = *face.indices.get((offset + 1) % count).ok_or_else(|| {
            invalid(format!(
                "face {} of submesh {} is missing vertex index {}",
                face_id.face,
                face_id.submesh,
                (offset + 1) % count
            ))
        })?;
        let a = face_vertex_position(submesh, face_id, current)?;
        let b = face_vertex_position(submesh, face_id, next)?;
        normal.x += (a.y - b.y) * (a.z + b.z);
        normal.y += (a.z - b.z) * (a.x + b.x);
        normal.z += (a.x - b.x) * (a.y + b.y);
    }

    if !normal.is_finite() {
        return Err(invalid(format!(
            "face {} of submesh {} has a non-finite Newell normal; check its vertex positions",
            face_id.face, face_id.submesh
        )));
    }
    Ok(normal)
}

/// Computes the unit algebraic (Newell) normal of a face.
///
/// The normal follows the face's winding in native openBVE coordinates: for a
/// triangle it is `normalize((p1 - p0) x (p2 - p0))`, matching
/// [`SubMesh::face_normal`](bve_formats::mesh::SubMesh::face_normal). No
/// handedness conversion is applied.
///
/// A degenerate face (fewer than three distinct corners, collinear corners, or
/// zero area) has no defined normal and yields `DVec3::ZERO`. This lets
/// callers treat it like an "auto-calculate" normal; use the returned length to
/// detect the degenerate case.
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when `face` does not exist, when the
/// face has fewer than three vertices, when it references a missing vertex,
/// when any referenced position is not finite, or when the Newell sum
/// overflows to a non-finite value.
pub fn face_normal(mesh: &Mesh, face: FaceId) -> Result<DVec3> {
    let vector = newell_vector(mesh, face)?;
    let length = vector.length();
    if length > NORMAL_EPSILON {
        Ok(vector / length)
    } else {
        Ok(DVec3::ZERO)
    }
}

/// Recomputes area-weighted smooth normals for every affected vertex.
///
/// The contributing face set is the union of:
///
/// * every face of every selected submesh;
/// * every explicitly selected face;
/// * every face adjacent to an explicitly selected vertex (for each such
///   vertex, all faces of its submesh that reference it).
///
/// Every affected vertex accumulates the unnormalized Newell vector of every
/// contributing face that references it, then its normal is set to the
/// normalized sum. Because a Newell vector has length `2 * area`, larger faces
/// weigh more. Vertices outside the affected set are untouched; vertices whose
/// accumulated vector is zero (no contributing face, or opposing faces that
/// cancel exactly) keep their previous normal and are not counted.
///
/// Returns the number of vertices whose normal was updated.
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when the selection references
/// out-of-range indices, when topology is malformed, or when a referenced
/// position is not finite.
pub fn recompute_normals(mesh: &mut Mesh, selection: &Selection) -> Result<usize> {
    let resolved = resolve_selection(mesh, selection)?;

    // Explicitly selected vertices pull in all of their adjacent faces in
    // addition to the selected faces / selected-submesh faces.
    let mut contributing_faces = resolved.faces.clone();
    for &vertex_id in &resolved.explicit_vertices {
        let submesh = mesh
            .submeshes
            .get(vertex_id.submesh)
            .ok_or_else(|| invalid(format!("submesh {} does not exist", vertex_id.submesh)))?;
        let adjacent = submesh
            .faces
            .iter()
            .enumerate()
            .filter_map(|(face_index, face)| {
                face.indices
                    .iter()
                    .any(|index| usize::try_from(*index).ok() == Some(vertex_id.vertex))
                    .then_some(FaceId::new(vertex_id.submesh, face_index))
            });
        contributing_faces.extend(adjacent);
    }

    let mut accumulators: BTreeMap<VertexId, DVec3> = resolved
        .vertices
        .iter()
        .map(|vertex_id| (*vertex_id, DVec3::ZERO))
        .collect();

    for face_id in &contributing_faces {
        let vector = newell_vector(mesh, *face_id)?;
        let submesh = mesh
            .submeshes
            .get(face_id.submesh)
            .ok_or_else(|| invalid(format!("face submesh {} disappeared", face_id.submesh)))?;
        let face = submesh.faces.get(face_id.face).ok_or_else(|| {
            invalid(format!(
                "face {} of submesh {} disappeared",
                face_id.face, face_id.submesh
            ))
        })?;
        for &index in &face.indices {
            let vertex_index = usize::try_from(index).map_err(|_| {
                invalid(format!(
                    "face {} of submesh {} has vertex index {index}, which does not fit in usize",
                    face_id.face, face_id.submesh
                ))
            })?;
            if let Some(accumulator) =
                accumulators.get_mut(&VertexId::new(face_id.submesh, vertex_index))
            {
                *accumulator += vector;
            }
        }
    }

    let mut updated = 0;
    for (vertex_id, accumulator) in accumulators {
        let length = accumulator.length();
        if length > NORMAL_EPSILON && length.is_finite() {
            selected_vertex_mut(mesh, vertex_id)?.normal = accumulator / length;
            updated += 1;
        }
    }
    Ok(updated)
}

/// Reverses the winding of selected faces and negates the normals of the
/// vertices they reference.
///
/// Faces affected are the explicitly selected faces plus all faces of selected
/// submeshes. Faces whose vertices are merely selected one by one are **not**
/// flipped. For each flipped face the vertex index order is reversed (so the
/// algebraic Newell normal changes sign), and every vertex referenced by a
/// flipped face has its normal negated once. Vertices shared with unflipped
/// faces still have their normal negated, so shading remains consistent with
/// the flipped face rather than the neighbours.
///
/// Returns the number of flipped faces.
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when the selection references
/// out-of-range indices or the mesh topology is malformed.
pub fn flip_faces(mesh: &mut Mesh, selection: &Selection) -> Result<usize> {
    let resolved = resolve_selection(mesh, selection)?;
    let mut referenced = BTreeSet::new();
    for face_id in &resolved.faces {
        let submesh = mesh
            .submeshes
            .get_mut(face_id.submesh)
            .ok_or_else(|| invalid(format!("face submesh {} disappeared", face_id.submesh)))?;
        let face = submesh.faces.get_mut(face_id.face).ok_or_else(|| {
            invalid(format!(
                "face {} of submesh {} disappeared",
                face_id.face, face_id.submesh
            ))
        })?;
        face.indices.reverse();
        for &index in &face.indices {
            let vertex_index = usize::try_from(index).map_err(|_| {
                invalid(format!(
                    "face {} of submesh {} has vertex index {index}, which does not fit in usize",
                    face_id.face, face_id.submesh
                ))
            })?;
            referenced.insert(VertexId::new(face_id.submesh, vertex_index));
        }
    }
    for vertex_id in &referenced {
        let vertex = selected_vertex_mut(mesh, *vertex_id)?;
        vertex.normal = -vertex.normal;
    }
    Ok(resolved.faces.len())
}

// ---------------------------------------------------------------------------
// Double-sided toggling
// ---------------------------------------------------------------------------

/// Sets or clears the double-sided (`AddFace2` / `Face2`) flag on selected
/// faces.
///
/// Faces affected are the explicitly selected faces plus all faces of selected
/// submeshes. Selected vertices alone do not affect any face.
///
/// Returns the number of faces whose flag actually changed: faces that already
/// had the requested value are left alone and not counted. This makes repeated
/// "make double-sided" commands idempotent, reporting `0` when nothing needed
/// changing. Use [`toggle_double_sided`] to flip every selected face.
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when the selection references
/// out-of-range indices or the mesh topology is malformed.
pub fn set_double_sided(
    mesh: &mut Mesh,
    selection: &Selection,
    double_sided: bool,
) -> Result<usize> {
    let resolved = resolve_selection(mesh, selection)?;
    let mut changed = 0;
    for face_id in &resolved.faces {
        let submesh = mesh
            .submeshes
            .get_mut(face_id.submesh)
            .ok_or_else(|| invalid(format!("face submesh {} disappeared", face_id.submesh)))?;
        let face = submesh.faces.get_mut(face_id.face).ok_or_else(|| {
            invalid(format!(
                "face {} of submesh {} disappeared",
                face_id.face, face_id.submesh
            ))
        })?;
        if face.double_sided != double_sided {
            face.double_sided = double_sided;
            changed += 1;
        }
    }
    Ok(changed)
}

/// Toggles the double-sided (`AddFace2` / `Face2`) flag on selected faces.
///
/// Faces affected are the explicitly selected faces plus all faces of selected
/// submeshes. Selected vertices alone do not affect any face.
///
/// Returns the number of faces whose flag was toggled (every affected face
/// changes, so this equals the number of affected faces).
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when the selection references
/// out-of-range indices or the mesh topology is malformed.
pub fn toggle_double_sided(mesh: &mut Mesh, selection: &Selection) -> Result<usize> {
    let resolved = resolve_selection(mesh, selection)?;
    for face_id in &resolved.faces {
        let submesh = mesh
            .submeshes
            .get_mut(face_id.submesh)
            .ok_or_else(|| invalid(format!("face submesh {} disappeared", face_id.submesh)))?;
        let face = submesh.faces.get_mut(face_id.face).ok_or_else(|| {
            invalid(format!(
                "face {} of submesh {} disappeared",
                face_id.face, face_id.submesh
            ))
        })?;
        face.double_sided = !face.double_sided;
    }
    Ok(resolved.faces.len())
}

// ---------------------------------------------------------------------------
// UV operations
// ---------------------------------------------------------------------------

/// Projection axis for [`project_planar_uv`].
///
/// Each variant selects the two position components used as `(u, v)` before
/// scaling and offsetting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProjectionAxis {
    /// Project along X: `(u, v) = (z, -y)`.
    X,
    /// Project along Y: `(u, v) = (x, z)`.
    Y,
    /// Project along Z: `(u, v) = (x, -y)`.
    Z,
}

impl ProjectionAxis {
    /// Projects a position onto the plane perpendicular to this axis.
    fn project(self, position: DVec3) -> DVec2 {
        match self {
            Self::X => DVec2::new(position.z, -position.y),
            Self::Y => DVec2::new(position.x, position.z),
            Self::Z => DVec2::new(position.x, -position.y),
        }
    }
}

/// Sets the UV of every affected vertex from a planar projection of its
/// position.
///
/// The exact mappings are:
///
/// | axis | mapped `(u, v)` before scale/offset |
/// |------|-------------------------------------|
/// | `X`  | `(z, -y)`                           |
/// | `Y`  | `(x, z)`                            |
/// | `Z`  | `(x, -y)`                           |
///
/// The final UV is `mapped * scale + offset`, where `*` is component-wise
/// multiplication. Affected vertices are the resolved selection: explicitly
/// selected vertices, vertices of selected faces, and all vertices of selected
/// submeshes.
///
/// Returns the number of vertices whose UV was set.
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when `scale` or `offset` is not
/// finite, when the selection references out-of-range indices, or when an
/// affected position is not finite.
pub fn project_planar_uv(
    mesh: &mut Mesh,
    selection: &Selection,
    axis: ProjectionAxis,
    scale: DVec2,
    offset: DVec2,
) -> Result<usize> {
    check_finite_vec2(scale, "UV scale")?;
    check_finite_vec2(offset, "UV offset")?;
    let resolved = resolve_selection(mesh, selection)?;
    for vertex_id in &resolved.vertices {
        let vertex = selected_vertex_mut(mesh, *vertex_id)?;
        if !vertex.position.is_finite() {
            return Err(invalid(format!(
                "vertex {} of submesh {} has a non-finite position",
                vertex_id.vertex, vertex_id.submesh
            )));
        }
        vertex.uv = axis.project(vertex.position) * scale + offset;
    }
    Ok(resolved.vertices.len())
}

/// One of the six axis-aligned box faces used by [`project_box_uv`].
#[derive(Clone, Copy, Debug)]
enum BoxProjectionFace {
    PosX,
    NegX,
    PosY,
    NegY,
    PosZ,
    NegZ,
}

impl BoxProjectionFace {
    /// Picks the box face whose direction is closest to `normal`.
    ///
    /// The dominant absolute component wins. Ties are broken in `X`, then `Y`,
    /// then `Z` order, so e.g. `(1, 1, 1)` picks `+X`. The normal must be
    /// non-zero (callers skip degenerate faces).
    fn from_normal(normal: DVec3) -> Self {
        let ax = normal.x.abs();
        let ay = normal.y.abs();
        let az = normal.z.abs();
        if ax >= ay && ax >= az {
            if normal.x >= 0.0 {
                Self::PosX
            } else {
                Self::NegX
            }
        } else if ay >= az {
            if normal.y >= 0.0 {
                Self::PosY
            } else {
                Self::NegY
            }
        } else if normal.z >= 0.0 {
            Self::PosZ
        } else {
            Self::NegZ
        }
    }

    /// Maps a position to the un-scaled `(u, v)` of this box face.
    fn project(self, position: DVec3) -> DVec2 {
        match self {
            Self::PosX => DVec2::new(position.z, -position.y),
            Self::NegX => DVec2::new(-position.z, -position.y),
            Self::PosY => DVec2::new(position.x, position.z),
            Self::NegY => DVec2::new(position.x, -position.z),
            Self::PosZ => DVec2::new(position.x, -position.y),
            Self::NegZ => DVec2::new(-position.x, -position.y),
        }
    }
}

/// Sets UVs with a box projection: each affected face picks its own mapping
/// from the axis most aligned with its Newell normal.
///
/// Per-face mappings before scale/offset:
///
/// | dominant normal | mapped `(u, v)` |
/// |-----------------|-----------------|
/// | `+X` | `(z, -y)` |
/// | `-X` | `(-z, -y)` |
/// | `+Y` | `(x, z)` |
/// | `-Y` | `(x, -z)` |
/// | `+Z` | `(x, -y)` |
/// | `-Z` | `(-x, -y)` |
///
/// The dominant axis has the largest absolute normal component; ties prefer
/// `X`, then `Y`, then `Z`. The final UV is `mapped * scale + offset`. Faces
/// with a degenerate (zero) normal are skipped and their vertices are left
/// unchanged. Vertices are written in face order: ascending submesh index,
/// then ascending face index within the submesh.
///
/// # Shared vertices limitation
///
/// `bve_formats::mesh::Vertex` stores a single UV per vertex, so when adjacent
/// faces share vertices (for example a cube built from 8 vertices) the last
/// processed face that references a vertex decides its final UV. The earlier
/// faces that share that vertex will then sample the wrong part of the texture.
/// Faces with dedicated vertices (such as [`create_box`]) do not suffer from
/// this; for arbitrary shared-vertex meshes, split vertices or accept the
/// last-writer-wins result.
///
/// # Affected faces and vertices
///
/// Faces processed are all faces whose vertices are entirely selected:
/// explicit faces, every face of selected submeshes, and any face whose
/// vertices were all selected individually. Vertices written are exactly the
/// vertices of those faces; an explicitly selected vertex that belongs to no
/// fully selected face is left unchanged. Vertices are deduplicated for the
/// returned count.
///
/// Returns the number of distinct vertices whose UV was written.
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when `scale` or `offset` is not
/// finite, when the selection references out-of-range indices, when topology
/// is malformed, or when a position of a processed face is not finite.
pub fn project_box_uv(
    mesh: &mut Mesh,
    selection: &Selection,
    scale: DVec2,
    offset: DVec2,
) -> Result<usize> {
    check_finite_vec2(scale, "UV scale")?;
    check_finite_vec2(offset, "UV offset")?;
    let resolved = resolve_selection(mesh, selection)?;
    let mut touched = BTreeSet::new();

    for face_id in &resolved.covering_faces {
        let vector = newell_vector(mesh, *face_id)?;
        let length = vector.length();
        if length <= NORMAL_EPSILON {
            // Degenerate face: no meaningful dominant axis; leave UVs alone.
            continue;
        }
        let mapping = BoxProjectionFace::from_normal(vector / length);
        let submesh = mesh
            .submeshes
            .get_mut(face_id.submesh)
            .ok_or_else(|| invalid(format!("face submesh {} disappeared", face_id.submesh)))?;
        let face = submesh.faces.get(face_id.face).ok_or_else(|| {
            invalid(format!(
                "face {} of submesh {} disappeared",
                face_id.face, face_id.submesh
            ))
        })?;
        let indices = face.indices.clone();
        let vertex_count = submesh.vertices.len();
        for &index in &indices {
            let vertex_index = usize::try_from(index).map_err(|_| {
                invalid(format!(
                    "face {} of submesh {} has vertex index {index}, which does not fit in usize",
                    face_id.face, face_id.submesh
                ))
            })?;
            let vertex = submesh.vertices.get_mut(vertex_index).ok_or_else(|| {
                invalid(format!(
                    "face {} of submesh {} references vertex {vertex_index}, but the submesh has {vertex_count} vertex/vertices",
                    face_id.face, face_id.submesh
                ))
            })?;
            if !vertex.position.is_finite() {
                return Err(invalid(format!(
                    "vertex {vertex_index} of submesh {} (referenced by face {}) has a non-finite position",
                    face_id.submesh, face_id.face
                )));
            }
            vertex.uv = mapping.project(vertex.position) * scale + offset;
            touched.insert(VertexId::new(face_id.submesh, vertex_index));
        }
    }

    Ok(touched.len())
}

/// Adds `delta` to the UV of every affected vertex.
///
/// Affected vertices are the resolved selection: explicitly selected vertices,
/// vertices of selected faces, and all vertices of selected submeshes.
///
/// Returns the number of vertices whose UV was offset.
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when `delta` is not finite or when the
/// selection references out-of-range indices.
pub fn offset_uv(mesh: &mut Mesh, selection: &Selection, delta: DVec2) -> Result<usize> {
    check_finite_vec2(delta, "UV delta")?;
    let resolved = resolve_selection(mesh, selection)?;
    for vertex_id in &resolved.vertices {
        selected_vertex_mut(mesh, *vertex_id)?.uv += delta;
    }
    Ok(resolved.vertices.len())
}

/// Scales the UV of every affected vertex about `pivot`:
/// `uv = pivot + (uv - pivot) * scale`.
///
/// Affected vertices are the resolved selection: explicitly selected vertices,
/// vertices of selected faces, and all vertices of selected submeshes. Zero is
/// a valid scale component (it collapses the UV onto the pivot); only finite
/// values are required.
///
/// Returns the number of vertices whose UV was scaled.
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when `scale` or `pivot` is not finite
/// or when the selection references out-of-range indices.
pub fn scale_uv(
    mesh: &mut Mesh,
    selection: &Selection,
    scale: DVec2,
    pivot: DVec2,
) -> Result<usize> {
    check_finite_vec2(scale, "UV scale")?;
    check_finite_vec2(pivot, "UV pivot")?;
    let resolved = resolve_selection(mesh, selection)?;
    for vertex_id in &resolved.vertices {
        let vertex = selected_vertex_mut(mesh, *vertex_id)?;
        vertex.uv = pivot + (vertex.uv - pivot) * scale;
    }
    Ok(resolved.vertices.len())
}

/// Sets the UV of every affected vertex to `uv`.
///
/// Affected vertices are the resolved selection: explicitly selected vertices,
/// vertices of selected faces, and all vertices of selected submeshes.
///
/// Returns the number of vertices whose UV was set.
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when `uv` is not finite or when the
/// selection references out-of-range indices.
pub fn set_uv(mesh: &mut Mesh, selection: &Selection, uv: DVec2) -> Result<usize> {
    check_finite_vec2(uv, "UV value")?;
    let resolved = resolve_selection(mesh, selection)?;
    for vertex_id in &resolved.vertices {
        selected_vertex_mut(mesh, *vertex_id)?.uv = uv;
    }
    Ok(resolved.vertices.len())
}

// ---------------------------------------------------------------------------
// Procedural primitives
// ---------------------------------------------------------------------------

/// Corner UVs shared by the box and plane layouts.
const UV_TOP_LEFT: DVec2 = DVec2::new(0.0, 0.0);
const UV_TOP_RIGHT: DVec2 = DVec2::new(1.0, 0.0);
const UV_BOTTOM_RIGHT: DVec2 = DVec2::new(1.0, 1.0);
const UV_BOTTOM_LEFT: DVec2 = DVec2::new(0.0, 1.0);

/// Creates an empty `Generated` submesh carrying `material`.
fn generated_submesh(material: Material) -> SubMesh {
    SubMesh {
        name: None,
        vertices: Vec::new(),
        faces: Vec::new(),
        material,
        provenance: BuilderProvenance {
            source_format: MeshSourceFormat::Generated,
            ..BuilderProvenance::default()
        },
    }
}

/// Appends a quad with dedicated vertices, an exact face normal, and per-corner
/// UVs in top-left, top-right, bottom-right, bottom-left order.
///
/// Corners must be listed in that order; the resulting winding's algebraic
/// Newell normal must equal `normal` (this is the caller's contract, checked in
/// tests).
fn push_quad(
    submesh: &mut SubMesh,
    corners: [DVec3; 4],
    normal: DVec3,
    uvs: [DVec2; 4],
) -> Result<()> {
    let base = u32::try_from(submesh.vertices.len())
        .map_err(|_| invalid("submesh vertex count exceeds the u32 index range"))?;
    for (position, uv) in corners.into_iter().zip(uvs) {
        submesh
            .vertices
            .push(Vertex::with_attributes(position, normal, uv));
    }
    submesh
        .faces
        .push(Face::quad([base, base + 1, base + 2, base + 3]));
    Ok(())
}

/// Creates an axis-aligned box centred at the origin.
///
/// The box spans `-size / 2 ..= +size / 2` on every axis and is built from
/// **24 vertices** (four dedicated vertices per face, six quads) so that every
/// face can carry its own flat outward normal and a full `0..1` UV quad. This
/// is intentional: the shared-8-vertex cube topology cannot represent
/// per-face normals or per-face UVs in the `bve_formats` vertex model. All six
/// faces are single-sided with outward algebraic winding (matching openBVE's
/// `Cube` face orientation); normals are exact unit face normals.
///
/// Each face's four vertices are ordered top-left, top-right, bottom-right,
/// bottom-left and carry UVs `(0, 0)`, `(1, 0)`, `(1, 1)`, `(0, 1)` in that
/// order. "Top" and "left" are as seen from outside the box with `+Y` up for
/// the four side faces, `-Z` up for the `+Y` face, and `+Z` up for the `-Y`
/// face.
///
/// The returned submesh has `name: None`, the supplied material, and
/// `MeshSourceFormat::Generated` provenance.
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when any component of `size` is not
/// finite or is not strictly positive.
pub fn create_box(size: DVec3, material: Material) -> Result<SubMesh> {
    check_finite_vec3(size, "box size")?;
    if size.x <= 0.0 || size.y <= 0.0 || size.z <= 0.0 {
        return Err(invalid(format!(
            "box size must be positive on every axis, got ({}, {}, {})",
            size.x, size.y, size.z
        )));
    }
    let half = size * 0.5;
    let (x, y, z) = (half.x, half.y, half.z);
    let mut submesh = generated_submesh(material);
    let corner_uvs = [UV_TOP_LEFT, UV_TOP_RIGHT, UV_BOTTOM_RIGHT, UV_BOTTOM_LEFT];

    // -Z face: outside view has +X right and +Y up.
    push_quad(
        &mut submesh,
        [
            DVec3::new(-x, y, -z),
            DVec3::new(x, y, -z),
            DVec3::new(x, -y, -z),
            DVec3::new(-x, -y, -z),
        ],
        DVec3::new(0.0, 0.0, -1.0),
        corner_uvs,
    )?;
    // +Z face: outside view has -X right and +Y up.
    push_quad(
        &mut submesh,
        [
            DVec3::new(x, y, z),
            DVec3::new(-x, y, z),
            DVec3::new(-x, -y, z),
            DVec3::new(x, -y, z),
        ],
        DVec3::new(0.0, 0.0, 1.0),
        corner_uvs,
    )?;
    // +X face: outside view has +Z right and +Y up.
    push_quad(
        &mut submesh,
        [
            DVec3::new(x, y, -z),
            DVec3::new(x, y, z),
            DVec3::new(x, -y, z),
            DVec3::new(x, -y, -z),
        ],
        DVec3::new(1.0, 0.0, 0.0),
        corner_uvs,
    )?;
    // -X face: outside view has -Z right and +Y up.
    push_quad(
        &mut submesh,
        [
            DVec3::new(-x, y, z),
            DVec3::new(-x, y, -z),
            DVec3::new(-x, -y, -z),
            DVec3::new(-x, -y, z),
        ],
        DVec3::new(-1.0, 0.0, 0.0),
        corner_uvs,
    )?;
    // +Y face: outside view (from above) has -X right and -Z up.
    push_quad(
        &mut submesh,
        [
            DVec3::new(x, y, -z),
            DVec3::new(-x, y, -z),
            DVec3::new(-x, y, z),
            DVec3::new(x, y, z),
        ],
        DVec3::new(0.0, 1.0, 0.0),
        corner_uvs,
    )?;
    // -Y face: outside view (from below) has -X right and +Z up.
    push_quad(
        &mut submesh,
        [
            DVec3::new(x, -y, z),
            DVec3::new(-x, -y, z),
            DVec3::new(-x, -y, -z),
            DVec3::new(x, -y, -z),
        ],
        DVec3::new(0.0, -1.0, 0.0),
        corner_uvs,
    )?;

    Ok(submesh)
}

/// Creates a rectangle in the XY plane at `Z = 0`, centred at the origin.
///
/// The single quad has four vertices, front normal `+Z`, and outward algebraic
/// winding (`bottom-left -> bottom-right -> top-right -> top-left`). UVs use
/// the top-left `(0, 0)` convention: the top-left corner `(-width/2, +height/2)`
/// has UV `(0, 0)`, top-right `(1, 0)`, bottom-right `(1, 1)`, and bottom-left
/// `(0, 1)`. `+u` therefore runs along `+X`, matching the natural reading of
/// the XY plane.
///
/// The face is single-sided unless `double_sided` is `true`. The returned
/// submesh has `name: None`, the supplied material, and
/// `MeshSourceFormat::Generated` provenance.
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when `width` or `height` is not finite
/// or is not strictly positive.
pub fn create_plane(
    width: f64,
    height: f64,
    double_sided: bool,
    material: Material,
) -> Result<SubMesh> {
    check_finite_scalar(width, "plane width")?;
    check_finite_scalar(height, "plane height")?;
    if width <= 0.0 || height <= 0.0 {
        return Err(invalid(format!(
            "plane width and height must be positive, got width {width} and height {height}"
        )));
    }
    let half_width = width * 0.5;
    let half_height = height * 0.5;
    let mut submesh = generated_submesh(material);

    let corners = [
        DVec3::new(-half_width, -half_height, 0.0),
        DVec3::new(half_width, -half_height, 0.0),
        DVec3::new(half_width, half_height, 0.0),
        DVec3::new(-half_width, half_height, 0.0),
    ];
    let uvs = [UV_BOTTOM_LEFT, UV_BOTTOM_RIGHT, UV_TOP_RIGHT, UV_TOP_LEFT];
    push_quad(&mut submesh, corners, DVec3::Z, uvs)?;
    if let Some(face) = submesh.faces.last_mut() {
        face.double_sided = double_sided;
    }
    Ok(submesh)
}

/// Creates an upright closed cylinder centred at the origin, with its axis
/// along `+Y`.
///
/// The cylinder spans `y = -height/2 ..= +height/2` and has `segments` radial
/// sectors (at least three). Radius and height must be finite and positive;
/// the result is symmetric around the Y axis.
///
/// **Sides.** The lateral surface has `segments` quads with smooth radial
/// normals `(cos θ, 0, sin θ)` and outward algebraic winding. The UV seam is
/// duplicated: there are `segments + 1` side columns so `u` runs `0..=1`
/// across the full circumference without squeezing the final sector. The top
/// row has `v = 0`, the bottom row `v = 1`.
///
/// **Caps.** When `caps` is `true`, both the top (`+Y`) and bottom (`-Y`) are
/// closed with triangle fans around a dedicated centre vertex. Cap vertices
/// are separate from the side vertices so their exact `±Y` normals and planar
/// UVs do not conflict with the smooth side normals. Cap UVs are
/// `u = (1 - x / radius) / 2`, with `v = (z / radius + 1) / 2` on the top and
/// `v = (1 - z / radius) / 2` on the bottom; both lie in `0..=1` and the centre
/// maps to `(0.5, 0.5)`.
///
/// Vertex and face counts:
///
/// | `caps` | vertices | faces |
/// |--------|----------|-------|
/// | `false` | `2 * (segments + 1)` | `segments` quads |
/// | `true` | `4 * segments + 4` | `segments` quads, then `segments` top-cap triangles, then `segments` bottom-cap triangles |
///
/// Every face is single-sided with outward algebraic winding. The returned
/// submesh has `name: None`, the supplied material, and
/// `MeshSourceFormat::Generated` provenance.
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when `radius` or `height` is not
/// finite or is not strictly positive, or when `segments < 3`.
pub fn create_cylinder(
    radius: f64,
    height: f64,
    segments: u32,
    caps: bool,
    material: Material,
) -> Result<SubMesh> {
    check_finite_scalar(radius, "cylinder radius")?;
    check_finite_scalar(height, "cylinder height")?;
    if radius <= 0.0 {
        return Err(invalid(format!(
            "cylinder radius must be positive, got {radius}"
        )));
    }
    if height <= 0.0 {
        return Err(invalid(format!(
            "cylinder height must be positive, got {height}"
        )));
    }
    if segments < 3 {
        return Err(invalid(format!(
            "cylinder needs at least 3 segments, got {segments}"
        )));
    }
    let segment_count = usize::try_from(segments).map_err(|_| {
        invalid(format!(
            "cylinder segment count {segments} does not fit in usize"
        ))
    })?;
    let half_height = height * 0.5;
    let mut submesh = generated_submesh(material);

    // (cos θ, sin θ) for columns 0..=segments; the last column duplicates the
    // first position exactly but carries u = 1.
    let mut directions: Vec<(f64, f64)> = Vec::with_capacity(segment_count + 1);
    for column in 0..=segment_count {
        let (sin, cos) = if column == 0 || column == segment_count {
            (0.0, 1.0)
        } else {
            (std::f64::consts::TAU * column as f64 / segment_count as f64).sin_cos()
        };
        directions.push((cos, sin));
    }

    let ring_len = segment_count + 1;
    // Side top row: indices 0..ring_len; side bottom row: ring_len..2*ring_len.
    for (column, &(cos, sin)) in directions.iter().enumerate() {
        let u = column as f64 / segment_count as f64;
        let radial = DVec3::new(cos, 0.0, sin).normalize();
        submesh.vertices.push(Vertex::with_attributes(
            DVec3::new(radius * cos, half_height, radius * sin),
            radial,
            DVec2::new(u, 0.0),
        ));
    }
    for (column, &(cos, sin)) in directions.iter().enumerate() {
        let u = column as f64 / segment_count as f64;
        let radial = DVec3::new(cos, 0.0, sin).normalize();
        submesh.vertices.push(Vertex::with_attributes(
            DVec3::new(radius * cos, -half_height, radius * sin),
            radial,
            DVec2::new(u, 1.0),
        ));
    }

    // Side quads: [top(i+1), bottom(i+1), bottom(i), top(i)] winds outward.
    for column in 0..segment_count {
        let top = u32::try_from(column)
            .map_err(|_| invalid("cylinder vertex count exceeds the u32 index range"))?;
        let top_next = u32::try_from(column + 1)
            .map_err(|_| invalid("cylinder vertex count exceeds the u32 index range"))?;
        let bottom = u32::try_from(ring_len + column)
            .map_err(|_| invalid("cylinder vertex count exceeds the u32 index range"))?;
        let bottom_next = u32::try_from(ring_len + column + 1)
            .map_err(|_| invalid("cylinder vertex count exceeds the u32 index range"))?;
        submesh
            .faces
            .push(Face::quad([top_next, bottom_next, bottom, top]));
    }

    if caps {
        let top_center_index = u32::try_from(submesh.vertices.len())
            .map_err(|_| invalid("cylinder vertex count exceeds the u32 index range"))?;
        submesh.vertices.push(Vertex::with_attributes(
            DVec3::new(0.0, half_height, 0.0),
            DVec3::Y,
            DVec2::new(0.5, 0.5),
        ));

        let top_ring_start = u32::try_from(submesh.vertices.len())
            .map_err(|_| invalid("cylinder vertex count exceeds the u32 index range"))?;
        for &(cos, sin) in &directions[..segment_count] {
            submesh.vertices.push(Vertex::with_attributes(
                DVec3::new(radius * cos, half_height, radius * sin),
                DVec3::Y,
                DVec2::new((1.0 - cos) * 0.5, (sin + 1.0) * 0.5),
            ));
        }

        let bottom_center_index = u32::try_from(submesh.vertices.len())
            .map_err(|_| invalid("cylinder vertex count exceeds the u32 index range"))?;
        submesh.vertices.push(Vertex::with_attributes(
            DVec3::new(0.0, -half_height, 0.0),
            -DVec3::Y,
            DVec2::new(0.5, 0.5),
        ));

        let bottom_ring_start = u32::try_from(submesh.vertices.len())
            .map_err(|_| invalid("cylinder vertex count exceeds the u32 index range"))?;
        for &(cos, sin) in &directions[..segment_count] {
            submesh.vertices.push(Vertex::with_attributes(
                DVec3::new(radius * cos, -half_height, radius * sin),
                -DVec3::Y,
                DVec2::new((1.0 - cos) * 0.5, (1.0 - sin) * 0.5),
            ));
        }

        let count = u32::try_from(segment_count)
            .map_err(|_| invalid("cylinder segment count exceeds the u32 index range"))?;
        for column in 0..count {
            let next = (column + 1) % count;
            // Top fan: descending angle winds towards +Y.
            submesh.faces.push(Face::triangle([
                top_center_index,
                top_ring_start + next,
                top_ring_start + column,
            ]));
        }
        for column in 0..count {
            let next = (column + 1) % count;
            // Bottom fan: ascending angle winds towards -Y.
            submesh.faces.push(Face::triangle([
                bottom_center_index,
                bottom_ring_start + column,
                bottom_ring_start + next,
            ]));
        }
    }

    Ok(submesh)
}
