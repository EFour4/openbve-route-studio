//! Shared CPU/GPU block geometry. Stationing and attachment chords stay native.
use bve_core::{RailIndex, TrackPos, TrackSpline};
use bve_formats::{Face, Mesh, Vertex};
use glam::{DMat4, DVec3};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

// Quantise local frames to 0.1 micrometre for sharing along constant curves.
const SCALE: f64 = 1e7;
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Bend {
    length: u64,
    digest: u64,
    frames: Arc<[[i64; 12]]>,
}

// Asset lookups happen per visible placement per frame. Hash the large
// frame array once and retain structural comparison for collision safety.
impl Hash for Bend {
    fn hash<H: Hasher>(&self, h: &mut H) {
        h.write_u64(self.length);
        h.write_u64(self.digest);
    }
}
impl Bend {
    pub fn new(
        s: &TrackSpline,
        rail: RailIndex,
        start: f64,
        length: f64,
        world: DMat4,
    ) -> Option<Self> {
        let inv = world.inverse();
        let sample = |p| s.secondary_rail_at(rail, TrackPos(p));
        let a = sample(start)?;
        let b = sample(start + length)?;
        let point = |v: &bve_core::SecondaryRailFollower| {
            let (sin, cos) = v.primary.yaw.0.sin_cos();
            v.primary.world_position
                + DVec3::new(v.offset.x.0 * cos, v.offset.y.0, -v.offset.x.0 * sin)
        };
        let from = point(&a);
        let to = point(&b);
        let rise = to.y - from.y;
        let prev = sample(start - length).map_or(rise, |v| from.y - point(&v).y);
        let next = sample(start + length * 2.).map_or(rise, |v| point(&v).y - to.y);
        let slope0 = (prev + rise) * 0.5;
        let slope1 = (next + rise) * 0.5;
        let delta = b.offset.x.0 - a.offset.x.0;
        let slope_x0 =
            sample(start - length).map_or(delta, |v| (b.offset.x.0 - v.offset.x.0) * 0.5);
        let slope_x1 =
            sample(start + length * 2.).map_or(delta, |v| (v.offset.x.0 - a.offset.x.0) * 0.5);
        let angle = (b.primary.yaw.0 - a.primary.yaw.0).abs();
        if angle < 1e-10
            && (rise - prev).abs()
                + (rise - next).abs()
                + delta.abs()
                + slope_x0.abs()
                + slope_x1.abs()
                < 1e-7
            && (from - world.w_axis.truncate()).length() < 1e-7
            && (to - world.transform_point3(DVec3::Z * length)).length() < 1e-7
        {
            return None;
        }
        let n = if angle > 0.15 { 32 } else { 16 };
        let mut frames = Vec::with_capacity(n + 1);
        for i in 0..=n {
            let u = i as f64 / n as f64;
            let v = sample(start + length * u)?;
            let (sin, cos) = v.primary.yaw.0.sin_cos();
            let right = DVec3::new(cos, 0., -sin);
            let forward = DVec3::new(sin, 0., cos);
            let hermite = |d: f64, m0: f64, m1: f64| {
                let aa = m0 + m1 - 2. * d;
                let bb = 3. * d - 2. * m0 - m1;
                (
                    u * (m0 + u * (bb + u * aa)),
                    m0 + u * (2. * bb + 3. * aa * u),
                )
            };
            let (dy, vy) = hermite(rise, slope0, slope1);
            let (dx, vx) = hermite(delta, slope_x0, slope_x1);
            let x = a.offset.x.0 + dx;
            let mut p = v.primary.world_position + right * x;
            p.y = from.y + dy;
            // Use the same endpoint sample on both sides of a joint.
            let horizontal = length / (1. + v.primary.slope.powi(2)).sqrt();
            let z = (forward * (horizontal * (1. - x * v.primary.curvature))
                + right * vx
                + DVec3::Y * vy)
                .try_normalize()?;
            let side = DVec3::Y.cross(z).try_normalize()?;
            let mut frame = [0; 12];
            for (j, t) in [
                inv.transform_point3(p),
                inv.transform_vector3(side),
                inv.transform_vector3(z.cross(side)),
                inv.transform_vector3(z),
            ]
            .iter()
            .enumerate()
            {
                frame[j * 3..j * 3 + 3]
                    .copy_from_slice(&t.to_array().map(|q| (q * SCALE).round() as i64));
            }
            frames.push(frame);
        }
        let mut hash = DefaultHasher::new();
        frames.hash(&mut hash);
        Some(Self {
            digest: hash.finish(),
            length: length.to_bits(),
            frames: frames.into(),
        })
    }
    fn warp(&self, mut v: Vertex) -> Vertex {
        let length = f64::from_bits(self.length);
        let z = v.position.z.clamp(0., length);
        let u = z / length * (self.frames.len() - 1) as f64;
        let i = (u.floor() as usize).min(self.frames.len() - 2);
        let vec = |j: usize| {
            let get = |k: usize| {
                DVec3::new(
                    self.frames[k][j] as f64,
                    self.frames[k][j + 1] as f64,
                    self.frames[k][j + 2] as f64,
                ) / SCALE
            };
            get(i).lerp(get(i + 1), u - i as f64)
        };
        let rotate = |p: DVec3| vec(3) * p.x + vec(6) * p.y + vec(9) * p.z;
        v.position = vec(0) + rotate(v.position - DVec3::Z * z);
        v.normal = rotate(v.normal).normalize_or_zero();
        v
    }
    pub fn apply(&self, mesh: &mut Mesh) {
        let step = f64::from_bits(self.length) / (self.frames.len() - 1) as f64;
        for part in &mut mesh.submeshes {
            let old = std::mem::take(&mut part.vertices);
            for face in std::mem::take(&mut part.faces) {
                let mut poly: Vec<_> = face
                    .indices
                    .iter()
                    .filter_map(|&i| old.get(i as usize).copied())
                    .collect();
                if poly.len() < 3 {
                    continue;
                }
                let emit = |p: &[Vertex], part: &mut bve_formats::SubMesh| {
                    if p.len() < 3 {
                        return;
                    }
                    let base = part.vertices.len() as u32;
                    part.vertices.extend(p.iter().map(|v| self.warp(*v)));
                    part.faces.push(Face {
                        indices: (base..part.vertices.len() as u32).collect(),
                        double_sided: face.double_sided,
                    })
                };
                let min = poly
                    .iter()
                    .map(|v| v.position.z)
                    .fold(f64::INFINITY, f64::min);
                let max = poly
                    .iter()
                    .map(|v| v.position.z)
                    .fold(f64::NEG_INFINITY, f64::max);
                for i in 1..self.frames.len() - 1 {
                    let z = step * i as f64;
                    if z <= min + 1e-8 || z >= max - 1e-8 {
                        continue;
                    }
                    let (mut lo, mut hi) = (vec![], vec![]);
                    for (&a, &b) in poly.iter().zip(poly.iter().cycle().skip(1)) {
                        let d = a.position.z - z;
                        let e = b.position.z - z;
                        if d <= 0. {
                            lo.push(a)
                        }
                        if d >= 0. {
                            hi.push(a)
                        }
                        if d * e < 0. {
                            let t = d / (d - e);
                            let cut = Vertex::with_attributes(
                                a.position.lerp(b.position, t),
                                a.normal.lerp(b.normal, t),
                                a.uv.lerp(b.uv, t),
                            );
                            lo.push(cut);
                            hi.push(cut)
                        }
                    }
                    emit(&lo, part);
                    poly = hi;
                }
                emit(&poly, part)
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_long_faces_and_share_graded_joints() -> anyhow::Result<()> {
        use anyhow::Context;
        for radius in [-80, 300] {
            let doc = bve_core::RouteDocument::from_text(
                "arc.csv",
                &format!(
                    "With Track\n0,.Curve {radius},.RailStart 5;4;0\n25,.Pitch 45,.Curve 0,.Rail 5;5;1\n50,.Rail 5;6;1\n75,.Pitch 0"
                ),
            )?;
            let s = doc
                .index()
                .integrate(bve_core::IntegrationOptions::to(TrackPos(75.)))?;
            for id in [RailIndex(0), RailIndex(5)] {
                let bend = |start| Bend::new(&s, id, start, 25., DMat4::IDENTITY).context("curve");
                let b = bend(0.)?;
                let mut mesh = Mesh::new();
                let mut part = bve_formats::SubMesh::new(None);
                for (x, z) in [(-1., 0.), (1., 0.), (1., 25.), (-1., 25.)] {
                    part.vertices.push(Vertex::new(DVec3::new(x, 0., z)))
                }
                part.faces.push(Face::new(vec![0, 1, 2, 3]));
                mesh.submeshes.push(part);
                b.apply(&mut mesh);
                assert!(mesh.submeshes[0].faces.len() >= 16);
                let warp = |b: &Bend, z| b.warp(Vertex::new(DVec3::new(1., 3., z))).position;
                assert!(warp(&b, 25.).distance(warp(&bend(25.)?, 0.)) < 1e-6);
                assert!(warp(&b, 12.5).distance(warp(&b, 0.).lerp(warp(&b, 25.), 0.5)) > 0.2);
            }
        }
        Ok(())
    }
}
