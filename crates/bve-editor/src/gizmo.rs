//! Camera-relative native axes. Hit testing uses the same projected segments
//! that the reversed-depth line pass draws. Drag deltas always use press-time
//! coordinates, so no movement means no re-quantization of the original pose.
use crate::{
    camera::CameraPose,
    live,
    scene::RouteScene,
    tools::{alignment, Draft},
};
use bve_core::{CstNodeId, RailIndex, RouteCommandKind as K, RouteDocument, TrackPos, TrackSpline};
use glam::{DMat4, DVec2, DVec3, EulerRot};

#[derive(Default, PartialEq, Eq, Clone, Copy)]
pub enum Mode {
    #[default]
    Translate,
    Rotate,
    Slide,
}
pub struct Gizmo {
    pub mode: Mode,
    pub local: bool,
    pub step: f64,
    pub angle: f64,
    pub snap: bool,
    pub handles: bool,
    drag: Option<Drag>,
}
impl Default for Gizmo {
    fn default() -> Self {
        Self {
            mode: Mode::Translate,
            local: false,
            step: 0.01,
            angle: 5.,
            snap: true,
            handles: false,
            drag: None,
        }
    }
}
struct Drag {
    start: Draft,
    axis: usize,
    dir: DVec3,
    origin: DVec3,
    mouse: DVec2,
    unit: DVec2,
    mode: Mode,
    world: DMat4,
}

pub enum Interaction {
    None,
    Select(CstNodeId),
    Begin,
    Update(Box<Draft>),
    Release(Box<Draft>),
}

fn spin(s: &TrackSpline, d: &mut Draft, world: DMat4, axis: DVec3, radians: f64) {
    let Some(base) = s.attachment_frame(d.rail(), d.pos) else {
        return;
    };
    let rotation = base.inverse() * DMat4::from_axis_angle(axis, radians) * world;
    let (y, x, z) = rotation
        .to_scale_rotation_translation()
        .1
        .to_euler(EulerRot::YXZ);
    let nearest =
        |angle: f64, old: f64| old + (angle.to_degrees() - old + 180.).rem_euclid(360.) - 180.;
    d.pose.yaw.0 = nearest(y, d.pose.yaw.0);
    d.pose.pitch.0 = nearest(-x, d.pose.pitch.0);
    d.pose.roll.0 = nearest(-z, d.pose.roll.0);
}

fn translate(s: &TrackSpline, d: &mut Draft, world: DMat4, delta: DVec3) {
    if delta == DVec3::ZERO {
        return;
    }
    let target = world.w_axis.truncate() + delta;
    // Within one block local Z is exactly the signed TrackPos difference.
    // At a seam reproject on the new chord instead of integrating a tangent.
    for _ in 0..4 {
        let Some(base) = s.attachment_frame(d.rail(), d.pos) else {
            break;
        };
        let v = base.inverse().transform_point3(target);
        if (d.pose.x.0 - v.x).abs() > 1e-9 {
            d.pose.x.0 = v.x;
        }
        if (d.pose.y.0 - v.y).abs() > 1e-9 {
            d.pose.y.0 = v.y;
        }
        if v.z.abs() < 1e-9 {
            break;
        }
        let pos = TrackPos((d.pos.0 + v.z).clamp(0., s.end().0));
        if s.attachment_frame(d.rail(), pos).is_none() {
            break;
        }
        d.pos = pos;
    }
}
fn ring_vector(camera: &CameraPose, size: DVec2, p: DVec2, o: DVec3, axis: DVec3) -> Option<DVec3> {
    let ray = camera.pixel_ray(p, size)?;
    let div = ray.direction.dot(axis);
    if div.abs() < 1e-6 {
        return None;
    }
    (ray.point_at((o - ray.origin).dot(axis) / div) - o).try_normalize()
}
fn distance(p: DVec2, a: DVec2, b: DVec2) -> f64 {
    let ab = b - a;
    p.distance(a + ab * ((p - a).dot(ab) / ab.length_squared().max(1e-10)).clamp(0., 1.))
}
pub struct Pointer {
    pub camera: CameraPose,
    pub size: DVec2,
    pub mouse: DVec2,
    pub press: bool,
    pub down: bool,
}
impl Gizmo {
    pub fn cancel(&mut self) {
        self.drag = None;
    }
    pub fn active(&self) -> bool {
        self.drag.is_some()
    }
    pub fn interact(
        &mut self,
        scene: &mut RouteScene,
        doc: &RouteDocument,
        current: Option<&Draft>,
        input: Pointer,
    ) -> Interaction {
        let Pointer {
            camera,
            size,
            mouse,
            press,
            down,
        } = input;
        let project = |p| camera.world_point_to_pixel(p, size);
        let radius = |p: DVec3| {
            (p - camera.position).dot(camera.forward).max(0.15) * 2. * (camera.fov_y * 0.5).tan()
                / size.y
        };
        let mut hit = None;
        let mut best = 11.;
        let colors = [
            [1., 0.085, 0.035, 1.],
            [0.16, 1., 0.12, 1.],
            [0.06, 0.42, 1., 1.],
        ];
        if self.handles {
            for cmd in doc.index().commands.iter().filter(|c| alignment(&c.kind)) {
                let Some(frame) = scene
                    .spline
                    .attachment_frame(RailIndex::PRIMARY, cmd.track_pos)
                else {
                    continue;
                };
                let (offset, color) = match &cmd.kind {
                    K::Curve(_) => (DVec3::new(-1., 1., 0.), colors[0]),
                    K::Pitch(_) => (DVec3::new(0., 1.5, 0.), colors[1]),
                    K::Height(_) => (DVec3::new(1., 1., 0.), colors[2]),
                    K::Rail(r) => (DVec3::new(r.x.0, r.y.0 + 0.5, 0.), [1., 0.7, 0., 1.]),
                    _ => continue,
                };
                let p = frame.transform_point3(offset);
                if p.distance_squared(camera.position) > 500. * 500. {
                    continue;
                }
                let Some(q) = project(p) else { continue };
                let dist = q.distance(mouse);
                if dist < best {
                    hit = Some(cmd.origin.node);
                    best = dist;
                }
                let r = radius(p) * 8.;
                let mut a = p + camera.up * r;
                for b in [camera.right, -camera.up, -camera.right, camera.up] {
                    let b = p + b * r;
                    scene.overlays.push(([a, b], color));
                    a = b;
                }
            }
        }
        let s = &scene.spline;
        if let Some(d) = current {
            if let Some(world) = live::world(s, d) {
                let aligned = alignment(&d.kind);
                let mode = if matches!(d.kind, K::Section(_)) {
                    Mode::Slide
                } else if aligned && self.mode == Mode::Rotate {
                    Mode::Translate
                } else {
                    self.mode
                };
                let frame = if self.local && mode != Mode::Slide && !aligned {
                    world
                } else {
                    s.attachment_frame(d.rail(), d.pos).unwrap_or(world)
                };
                let o =
                    world.w_axis.truncate() + if aligned { DVec3::Y * 0.5 } else { DVec3::ZERO };
                let r = radius(o) * 86.;
                let axes = [
                    frame.x_axis.truncate(),
                    frame.y_axis.truncate(),
                    frame.z_axis.truncate(),
                ];
                let mut closest = 9.;
                for (i, &dir) in axes.iter().enumerate() {
                    if mode == Mode::Slide && i != 2 {
                        continue;
                    }
                    if aligned
                        && mode != Mode::Slide
                        && match d.kind {
                            K::Curve(_) => i != 0,
                            K::Pitch(_) | K::Height(_) => i != 1,
                            _ => i == 2,
                        }
                    {
                        continue;
                    }
                    let color =
                        if self.drag.as_ref().is_some_and(|v| v.axis == i) || mode == Mode::Slide {
                            [1., 0.8, 0.05, 1.]
                        } else {
                            colors[i]
                        };
                    let mut segment = |a, b| {
                        scene.overlays.push(([a, b], color));
                        if press {
                            if let (Some(x), Some(y)) = (project(a), project(b)) {
                                let dist = distance(mouse, x, y);
                                if dist < closest {
                                    closest = dist;
                                    let unit = project(o + dir * r)
                                        .zip(project(o))
                                        .map_or(DVec2::ZERO, |(end, start)| (end - start) / r);
                                    self.drag = Some(Drag {
                                        start: d.clone(),
                                        axis: i,
                                        dir,
                                        origin: o,
                                        mouse,
                                        unit,
                                        mode,
                                        world,
                                    });
                                }
                            }
                        }
                    };
                    let x = axes[(i + 1) % 3];
                    let y = axes[(i + 2) % 3];
                    if mode == Mode::Rotate {
                        let point = |j| {
                            let t = f64::from(j) * std::f64::consts::TAU / 72.;
                            o + (x * t.cos() + y * t.sin()) * r
                        };
                        for j in 0..72 {
                            segment(point(j), point(j + 1));
                        }
                    } else {
                        let tip = o + dir * r;
                        for v in [x, -x, y, -y] {
                            segment(o + v * r * 0.009, tip + v * r * 0.009);
                            segment(tip, tip - dir * r * 0.16 + v * r * 0.065);
                        }
                        if mode == Mode::Slide {
                            segment(o - dir * r, o);
                        }
                    }
                }
                if press && self.drag.is_some() {
                    return Interaction::Begin;
                }
            }
        }
        if press {
            if let Some(node) = hit {
                return Interaction::Select(node);
            }
        }
        let Some(drag) = &self.drag else {
            return Interaction::None;
        };
        let mut d = drag.start.clone();
        let quantize = |v: f64, step: f64| {
            if self.snap {
                (v / step).round() * step
            } else {
                v
            }
        };
        if drag.mode == Mode::Rotate {
            let v = |p| ring_vector(&camera, size, p, drag.origin, drag.dir);
            if let (Some(a), Some(b)) = (v(drag.mouse), v(mouse)) {
                let angle = quantize(
                    drag.dir.dot(a.cross(b)).atan2(a.dot(b)),
                    self.angle.to_radians(),
                );
                if angle.abs() > 1e-12 {
                    spin(s, &mut d, drag.world, drag.dir, angle);
                }
            }
        } else {
            let u = drag.unit;
            let dist = quantize(
                (mouse - drag.mouse).dot(u) / u.length_squared().max(1e-10),
                self.step,
            );
            if drag.mode == Mode::Slide {
                let pos = TrackPos((d.pos.0 + dist).clamp(0., s.end().0));
                if s.attachment_frame(d.rail(), pos).is_some() {
                    d.pos = pos;
                }
            } else {
                match &mut d.kind {
                    K::Rail(v) => {
                        if drag.axis == 0 {
                            v.x.0 += dist
                        } else {
                            v.y.0 += dist
                        }
                    }
                    K::Curve(v) => v.radius.0 += dist * 10.,
                    K::Pitch(v) => v.permille.0 += dist,
                    K::Height(v) => v.height.0 += dist,
                    _ => translate(s, &mut d, drag.world, drag.dir * dist),
                }
            }
        }
        if down {
            Interaction::Update(Box::new(d))
        } else {
            self.drag = None;
            Interaction::Release(Box::new(d))
        }
    }
}
