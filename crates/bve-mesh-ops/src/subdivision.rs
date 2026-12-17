//! Longitudinal rings for straight rail, platform, and wall builders.
use crate::{FaceId, MeshOpError, Result, Selection};
use bve_core::Meters;
use bve_formats::{Face, Mesh, Vertex};
use std::collections::BTreeMap;

/// Divide selected straight quads into equal strips no longer than the
/// requested local +Z spacing, returning the number of additional faces.
/// Each eligible quad has two adjacent vertices at each end of its Z span.
/// Other polygons and end caps are unchanged. Shared edges retain shared
/// vertices, while distinct authored vertices preserve seams. All pieces
/// of an explicitly selected face remain selected after the operation.
///
/// # Errors
/// Invalid geometry, selections, nonpositive or nonfinite spacing, and
/// excessive output sizes leave both the mesh and selection unchanged.
pub fn subdivide_z(mesh: &mut Mesh, selection: &mut Selection, spacing: Meters) -> Result<usize> {
    if !spacing.0.is_finite() || spacing.0 <= 0. {
        return Err(MeshOpError::invalid_data(
            "expected positive finite Z spacing",
        ));
    }
    mesh.validate().map_err(MeshOpError::invalid_data)?;
    let selected = selection.resolve_faces(mesh)?;
    let mut next = selection.clone();
    for id in selection.faces() {
        next.deselect_face(id.submesh, id.face);
    }
    let explicit: std::collections::BTreeSet<_> = selection.faces().collect();
    let mut added = 0usize;
    let mut edits = Vec::new();
    for (i, batch) in mesh.submeshes.iter().enumerate() {
        if selected
            .range(FaceId::new(i, 0)..=FaceId::new(i, usize::MAX))
            .next()
            .is_none()
        {
            continue;
        }
        let mut vertices = batch.vertices.clone();
        let mut faces = Vec::with_capacity(batch.faces.len());
        let mut edges = BTreeMap::new();
        for (j, face) in batch.faces.iter().enumerate() {
            let start = faces.len();
            let id = FaceId::new(i, j);
            if let Some(([a, b, c, d], count)) = selected
                .contains(&id)
                .then(|| strip(&batch.vertices, face, spacing))
                .flatten()
            {
                // Limit the whole operation, including repeated source faces.
                if count - 1 > 1_000_000 - added {
                    return Err(MeshOpError::invalid_data(
                        "too many strips, increase Z spacing",
                    ));
                }
                added += count - 1;
                let mut edge = |lo: u32, hi: u32, k: usize| -> Result<u32> {
                    if k == count {
                        return Ok(hi);
                    }
                    if let Some(&index) = edges.get(&(lo, hi, k)) {
                        return Ok(index);
                    }
                    let index = u32::try_from(vertices.len())
                        .map_err(|_| MeshOpError::invalid_data("too many vertices"))?;
                    let t = k as f64 / count as f64;
                    let va = batch.vertices[lo as usize];
                    let vb = batch.vertices[hi as usize];
                    vertices.push(Vertex {
                        position: va.position.lerp(vb.position, t),
                        normal: va.normal.lerp(vb.normal, t).normalize_or_zero(),
                        uv: va.uv.lerp(vb.uv, t),
                        light_uv: va.light_uv.zip(vb.light_uv).map(|(a, b)| a.lerp(b, t)),
                    });
                    edges.insert((lo, hi, k), index);
                    Ok(index)
                };
                let mut left = a;
                let mut right = b;
                for k in 1..=count {
                    let l = edge(a, d, k)?;
                    let r = edge(b, c, k)?;
                    faces.push(Face {
                        indices: vec![left, right, r, l],
                        double_sided: face.double_sided,
                    });
                    (left, right) = (l, r);
                }
            } else {
                faces.push(face.clone());
            }
            if explicit.contains(&id) {
                for f in start..faces.len() {
                    next.select_face(i, f);
                }
            }
        }
        edits.push((i, vertices, faces));
    }
    for (i, vertices, faces) in edits {
        mesh.submeshes[i].vertices = vertices;
        mesh.submeshes[i].faces = faces;
    }
    *selection = next;
    Ok(added)
}

fn strip(vertices: &[Vertex], face: &Face, spacing: Meters) -> Option<([u32; 4], usize)> {
    let mut indices: [u32; 4] = face.indices.as_slice().try_into().ok()?;
    let z = indices.map(|i| vertices[i as usize].position.z);
    let lo = z.into_iter().fold(f64::INFINITY, f64::min);
    let hi = z.into_iter().fold(f64::NEG_INFINITY, f64::max);
    let count = ((hi - lo) / spacing.0).ceil() as usize;
    if count <= 1 {
        return None;
    }
    let start = (0..4).find(|&k| {
        z[k] == lo && z[(k + 1) % 4] == lo && z[(k + 2) % 4] == hi && z[(k + 3) % 4] == hi
    })?;
    indices.rotate_left(start);
    Some((indices, count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bve_formats::{Material, MeshSourceFormat, SubMesh};
    use glam::{DVec2, DVec3};

    fn wall() -> Mesh {
        let mut s = SubMesh::new(Some("Wall".into()));
        s.material = Material {
            daytime_texture: Some("wall.png".into()),
            ..Default::default()
        };
        s.provenance.first_line = 21;
        s.provenance.source_format = MeshSourceFormat::B3d;
        for z in [0., 25.] {
            for y in [0., 1., 2.] {
                s.vertices.push(Vertex::with_attributes(
                    DVec3::new(2., y, z),
                    DVec3::X,
                    DVec2::new(z / 5., y),
                ));
            }
        }
        s.faces = vec![
            Face {
                indices: vec![4, 3, 0, 1],
                double_sided: true,
            },
            Face::quad([1, 2, 5, 4]),
            Face::triangle([0, 1, 2]),
        ];
        Mesh::from_submeshes(vec![s])
    }

    #[test]
    fn adjacent_quads_share_rings_and_keep_provenance() -> Result<()> {
        let mut mesh = wall();
        for v in &mut mesh.submeshes[0].vertices {
            v.light_uv = Some(v.uv * 0.5);
        }
        let old = mesh.submeshes[0].clone();
        let mut sel = Selection::new();
        sel.select_face(0, 0).select_face(0, 1);
        assert_eq!(subdivide_z(&mut mesh, &mut sel, Meters(2.5))?, 18);
        let s = &mesh.submeshes[0];
        assert_eq!(s.vertices.len(), 33);
        assert_eq!(s.faces.len(), 21);
        assert_eq!(sel.faces().count(), 20);
        for (i, f) in s.faces[..20].iter().enumerate() {
            assert_eq!(s.face_normal(i), Some(DVec3::X));
            assert_eq!(f.double_sided, i < 10);
            for &v in &f.indices {
                let v = &s.vertices[v as usize];
                assert!((v.uv.x - v.position.z / 5.).abs() < 1e-12);
                assert_eq!(v.normal, DVec3::X);
                assert_eq!(v.light_uv, Some(v.uv * 0.5));
            }
        }
        assert_eq!(s.faces[20], old.faces[2]);
        assert_eq!(s.material, old.material);
        assert_eq!(s.provenance, old.provenance);
        Ok(())
    }

    #[test]
    fn bad_spacing_rolls_back_and_caps_stay_unchanged() -> Result<()> {
        let mut mesh = wall();
        let mut sel = Selection::new();
        sel.select_submesh(0);
        let original = (mesh.clone(), sel.clone());
        for size in [0., -1., f64::NAN, 1e-60] {
            assert!(subdivide_z(&mut mesh, &mut sel, Meters(size)).is_err());
            assert_eq!((&mesh, &sel), (&original.0, &original.1));
        }
        assert_eq!(subdivide_z(&mut mesh, &mut sel, Meters(1.))?, 48);
        assert_eq!(
            mesh.submeshes[0].faces.last(),
            original.0.submeshes[0].faces.last()
        );
        assert_eq!(sel, original.1);
        Ok(())
    }
}
