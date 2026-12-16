//! Project local geometry with the same double-precision camera used for picking.
use super::*;
use crate::geom::Ray;
use egui::{pos2, vec2, Painter, Pos2, Rect, Stroke, Vec2};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Vertex,
    Face,
    Batch,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tool {
    Translate,
    Rotate,
    Scale,
}
pub(super) enum Gesture {
    Box {
        origin: Pos2,
        shift: bool,
    },
    Transform {
        origin: Pos2,
        handle: Handle,
        pivot: DVec3,
        original: Option<Mesh>,
    },
}
#[derive(Clone, Copy)]
pub(super) struct Handle {
    axis: DVec3,
    direction: Vec2,
    metres: f64,
    start: Pos2,
    end: Pos2,
    label: &'static str,
    color: Color32,
}
struct View {
    rect: Rect,
    pose: CameraPose,
    world: DMat4,
}
impl View {
    fn size(&self) -> DVec2 {
        DVec2::new(self.rect.width().into(), self.rect.height().into())
    }
    fn project(&self, v: DVec3) -> Option<Pos2> {
        let p = self
            .pose
            .world_point_to_pixel(self.world.transform_point3(v), self.size())?;
        Some(self.rect.min + vec2(p.x as f32, p.y as f32))
    }
    fn ray(&self, p: Pos2) -> Option<Ray> {
        let p = p - self.rect.min;
        let ray = self
            .pose
            .pixel_ray(DVec2::new(p.x.into(), p.y.into()), self.size())?;
        let inv = self.world.inverse();
        Ray::new(
            inv.transform_point3(ray.origin),
            inv.transform_vector3(ray.direction),
        )
    }
    fn handles(&self, pivot: DVec3) -> impl Iterator<Item = Handle> + '_ {
        let size = self
            .pose
            .position
            .distance(self.world.transform_point3(pivot))
            * 0.001;
        axes().into_iter().filter_map(move |(axis, label, color)| {
            let start = self.project(pivot)?;
            let delta = self.project(pivot + axis * size)? - start;
            let direction = delta.normalized();
            (delta.length() > 0.025).then_some(Handle {
                axis,
                label,
                color,
                start,
                direction,
                metres: size / f64::from(delta.length()),
                end: start + direction * 84.,
            })
        })
    }
}
fn axes() -> [(DVec3, &'static str, Color32); 3] {
    [
        (DVec3::X, "X", Color32::from_rgb(255, 107, 94)),
        (DVec3::Y, "Y", Color32::from_rgb(112, 241, 139)),
        (DVec3::Z, "Z", Color32::from_rgb(94, 198, 255)),
    ]
}

impl MeshEditor {
    fn toggle(&mut self, mode: Mode, i: usize, j: usize, shift: bool) {
        let s = &mut self.selection;
        match mode {
            Mode::Batch => {
                if shift && s.contains_submesh(i) {
                    s.deselect_submesh(i)
                } else {
                    s.select_submesh(i)
                }
            }
            Mode::Face => {
                if shift && s.contains_face(bve_mesh_ops::FaceId::new(i, j)) {
                    s.deselect_face(i, j)
                } else {
                    s.select_face(i, j)
                }
            }
            Mode::Vertex => {
                if shift && s.contains_vertex(bve_mesh_ops::VertexId::new(i, j)) {
                    s.deselect_vertex(i, j)
                } else {
                    s.select_vertex(i, j)
                }
            }
        };
    }
    pub(super) fn fill_selection(&mut self, mode: Mode, all: bool) {
        self.selection.clear();
        if !all {
            return;
        }
        for i in 0..self.mesh.submeshes.len() {
            let m = &self.mesh.submeshes[i];
            let count = match mode {
                Mode::Vertex => m.vertices.len(),
                Mode::Face => m.faces.len(),
                Mode::Batch => 1,
            };
            for j in 0..count {
                self.toggle(mode, i, j, false);
            }
        }
    }
    fn pick(&mut self, view: &View, mode: Mode, region: Rect, shift: bool) {
        if !shift {
            self.selection.clear();
        }
        let click = region.size().length() < 5.;
        let ray = view.ray(region.center());
        let mut nearest = None;
        let mut best = f64::INFINITY;
        let mut hits = std::collections::BTreeSet::new();
        for (i, m) in self.mesh.submeshes.iter().enumerate() {
            if mode == Mode::Vertex {
                for (j, v) in m.vertices.iter().enumerate() {
                    let Some(p) = view.project(v.position) else {
                        continue;
                    };
                    if click {
                        let dist = p.distance(region.center());
                        let score = f64::from(dist)
                            + view
                                .world
                                .transform_point3(v.position)
                                .distance(view.pose.position)
                                * 1e-6;
                        if dist < 10. && score < best {
                            nearest = Some((i, j));
                            best = score;
                        }
                    } else if region.contains(p) {
                        hits.insert((i, j));
                    }
                }
                continue;
            }
            let positions = m.vertices.iter().map(|v| v.position).collect::<Vec<_>>();
            for (j, f) in m.faces.iter().enumerate() {
                let id = (i, if mode == Mode::Batch { 0 } else { j });
                if click {
                    let Some(ray) = &ray else {
                        continue;
                    };
                    for tri in f.indices.get(1..).unwrap_or_default().windows(2) {
                        if let Some((d, _, _)) = crate::picking::hit_triangles(
                            &positions,
                            &[[f.indices[0], tri[0], tri[1]]],
                            ray,
                            view.world,
                        ) {
                            if d < best {
                                nearest = Some(id);
                                best = d;
                            }
                        }
                    }
                } else {
                    let center = f
                        .indices
                        .iter()
                        .map(|&v| positions[v as usize])
                        .sum::<DVec3>()
                        / f.indices.len() as f64;
                    if view.project(center).is_some_and(|p| region.contains(p)) {
                        hits.insert(id);
                    }
                }
            }
        }
        hits.extend(nearest);
        for (i, j) in hits {
            self.toggle(mode, i, j, shift);
        }
    }
}
// Keep the viewport independent of mesh-operation validation. A single
// per-batch mask gives constant-time highlighting and a unique vertex sum
// without expanding every face into multiple ordered sets every frame.
#[derive(Default)]
struct Highlight {
    faces: Vec<bool>,
    vertices: Vec<bool>,
}
impl MeshEditor {
    fn highlights(&self) -> Vec<Highlight> {
        let mut marks: Vec<_> = self
            .mesh
            .submeshes
            .iter()
            .map(|b| Highlight {
                faces: vec![false; b.faces.len()],
                vertices: vec![false; b.vertices.len()],
            })
            .collect();
        for i in self.selection.submeshes() {
            marks[i].faces.fill(true);
            marks[i].vertices.fill(true);
        }
        for id in self.selection.faces() {
            let mark = &mut marks[id.submesh];
            mark.faces[id.face] = true;
            for &v in &self.mesh.submeshes[id.submesh].faces[id.face].indices {
                mark.vertices[v as usize] = true;
            }
        }
        for id in self.selection.vertices() {
            marks[id.submesh].vertices[id.vertex] = true;
        }
        marks
    }

    fn centre(&self, marks: &[Highlight]) -> Option<DVec3> {
        let mut total = DVec3::ZERO;
        let mut count = 0usize;
        for (b, mark) in self.mesh.submeshes.iter().zip(marks) {
            for (v, &selected) in b.vertices.iter().zip(&mark.vertices) {
                if selected {
                    total += v.position;
                    count += 1;
                }
            }
        }
        (count > 0).then(|| total / count as f64)
    }
}
impl Editor {
    fn pivot(&self) -> Option<DVec3> {
        match &self.doc {
            Document::Animated(a) => a
                .position()
                .map(|p| self.part_center.unwrap_or(p) + self.delta),
            Document::Mesh(m) => m.centre(&m.highlights()),
        }
    }
    pub(super) fn cancel_drag(&mut self) {
        if let (
            Some(Gesture::Transform {
                original: Some(mesh),
                ..
            }),
            Document::Mesh(m),
        ) = (self.gesture.take(), &mut self.doc)
        {
            m.mesh = mesh;
            m.revision += 1;
        }
        self.delta = DVec3::ZERO;
    }
    fn pointer(&mut self, ui: &egui::Ui, response: &egui::Response, view: &View) -> Result<()> {
        let (point, start, down, mods) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.modifiers,
            )
        });
        let Some(p) = point else {
            if !down {
                self.cancel_drag();
            }
            return Ok(());
        };
        if start && response.hovered() && !mods.alt && !self.pending() {
            self.gesture = self
                .pivot()
                .and_then(|pivot| {
                    view.handles(pivot)
                        .find(|h| {
                            p.distance(
                                h.start
                                    + h.direction * (p - h.start).dot(h.direction).clamp(14., 84.),
                            ) < 9.
                        })
                        .map(|handle| Gesture::Transform {
                            origin: p,
                            handle,
                            pivot,
                            original: match &self.doc {
                                Document::Mesh(m) => Some(m.mesh.clone()),
                                _ => None,
                            },
                        })
                })
                .or_else(|| {
                    matches!(self.doc, Document::Mesh(_)).then_some(Gesture::Box {
                        origin: p,
                        shift: mods.shift,
                    })
                });
        }
        if let Some(Gesture::Transform {
            origin,
            handle: h,
            pivot,
            original,
        }) = &self.gesture
        {
            let offset = f64::from((p - *origin).dot(h.direction));
            let delta = h.axis * (offset * h.metres);
            if let (Document::Mesh(m), Some(mesh)) = (&mut self.doc, original) {
                let mut next = mesh.clone();
                match self.tool {
                    Tool::Translate => bve_mesh_ops::translate(&mut next, &m.selection, delta)?,
                    Tool::Rotate => bve_mesh_ops::rotate(
                        &mut next,
                        &m.selection,
                        h.axis,
                        offset.to_radians(),
                        *pivot,
                    )?,
                    Tool::Scale => bve_mesh_ops::scale(
                        &mut next,
                        &m.selection,
                        DVec3::ONE + h.axis * ((offset / 100.).clamp(-5., 5.).exp() - 1.),
                        *pivot,
                    )?,
                };
                if next != m.mesh {
                    m.mesh = next;
                    m.revision += 1;
                }
            } else {
                self.delta = delta;
            }
        }
        if !down {
            let delta = std::mem::take(&mut self.delta);
            match (self.gesture.take(), &mut self.doc) {
                (Some(Gesture::Box { origin, shift }), Document::Mesh(m)) => {
                    m.pick(view, self.mode, Rect::from_two_pos(origin, p), shift)
                }
                (
                    Some(Gesture::Transform {
                        original: Some(before),
                        ..
                    }),
                    Document::Mesh(m),
                ) => m.commit(before),
                (Some(Gesture::Transform { .. }), Document::Animated(a))
                    if delta != DVec3::ZERO =>
                {
                    a.set_position(a.position().context("select a block")? + delta)?
                }
                _ => {}
            }
        }
        Ok(())
    }
    fn overlay(&self, painter: &Painter, view: &View, cursor: Option<Pos2>, distance: f64) {
        let line = |a, b, stroke: Stroke| {
            if let (Some(a), Some(b)) = (view.project(a), view.project(b)) {
                painter.line_segment([a, b], stroke);
            }
        };
        if self.grid {
            let unit = 10f64.powf((distance * 0.15).log10().floor());
            let span = unit * 10.;
            for j in -10..=10 {
                let n = f64::from(j) * unit;
                let s = Stroke::new(1., Color32::from_white_alpha(if j == 0 { 135 } else { 54 }));
                line(DVec3::new(n, 0., -span), DVec3::new(n, 0., span), s);
                line(DVec3::new(-span, 0., n), DVec3::new(span, 0., n), s);
            }
            for (axis, _, color) in axes() {
                line(
                    DVec3::ZERO,
                    axis * span,
                    Stroke::new(1.5, color.gamma_multiply(0.8)),
                );
            }
        }
        let pivot = if let Document::Mesh(m) = &self.doc {
            let marks = m.highlights();
            let gold = Color32::from_rgb(255, 196, 72);
            let mut projected = Vec::new();
            for (i, (b, mark)) in m.mesh.submeshes.iter().zip(&marks).enumerate() {
                if !self.wire
                    && !m.normals
                    && self.mode != Mode::Vertex
                    && !mark.faces.contains(&true)
                {
                    continue;
                }
                projected.clear();
                projected.extend(b.vertices.iter().map(|v| view.project(v.position)));
                for (j, f) in b.faces.iter().enumerate() {
                    let selected = mark.faces[j];
                    if m.normals && !f.indices.is_empty() {
                        let center = f
                            .indices
                            .iter()
                            .map(|&k| b.vertices[k as usize].position)
                            .sum::<DVec3>()
                            / f.indices.len() as f64;
                        if let Ok(n) = bve_mesh_ops::face_normal(
                            &m.mesh,
                            bve_mesh_ops::FaceId {
                                submesh: i,
                                face: j,
                            },
                        ) {
                            line(
                                center,
                                center + n * distance * 0.055,
                                Stroke::new(2., Color32::LIGHT_GREEN),
                            );
                        }
                    }
                    if !self.wire && !selected {
                        continue;
                    }
                    let stroke = if selected {
                        Stroke::new(1.6, gold)
                    } else {
                        Stroke::new(1., Color32::from_rgba_unmultiplied(105, 220, 255, 170))
                    };
                    for (&a, &c) in f.indices.iter().zip(f.indices.iter().cycle().skip(1)) {
                        if let (Some(a), Some(c)) = (projected[a as usize], projected[c as usize]) {
                            if view.rect.intersects(Rect::from_two_pos(a, c)) {
                                painter.line_segment([a, c], stroke);
                            }
                        }
                    }
                }
                if !m.normals && self.mode != Mode::Vertex {
                    continue;
                }
                for (j, v) in b.vertices.iter().enumerate() {
                    if m.normals {
                        line(
                            v.position,
                            v.position + v.normal.normalize_or_zero() * distance * 0.038,
                            Stroke::new(1.5, Color32::LIGHT_GREEN),
                        );
                    }
                    if self.mode == Mode::Vertex {
                        if let Some(p) = projected[j].filter(|pos| view.rect.contains(*pos)) {
                            let selected = mark.vertices[j];
                            painter.circle(
                                p,
                                if selected { 4.5 } else { 3. },
                                if selected { gold } else { Color32::WHITE },
                                Stroke::new(1., Color32::BLACK),
                            );
                        }
                    }
                }
            }
            m.centre(&marks)
        } else {
            self.pivot()
        };
        if let (Some(Gesture::Box { origin, .. }), Some(p)) = (&self.gesture, cursor) {
            painter.rect(
                Rect::from_two_pos(*origin, p),
                0.,
                Color32::from_white_alpha(30),
                Stroke::new(1., Color32::LIGHT_BLUE),
                egui::StrokeKind::Inside,
            );
        }
        if let Some(pivot) = pivot {
            for h in view.handles(pivot) {
                let c = if matches!(&self.gesture,Some(Gesture::Transform{handle,..})if handle.axis==h.axis)
                {
                    Color32::YELLOW
                } else {
                    h.color
                };
                let border = Stroke::new(1.5, Color32::from_black_alpha(190));
                painter.line_segment([h.start, h.end], Stroke::new(5., border.color));
                painter.line_segment([h.start, h.end], Stroke::new(3., c));
                match self.tool {
                    Tool::Rotate => {
                        painter.circle_stroke(h.end, 8., Stroke::new(3., c));
                    }
                    Tool::Scale => {
                        painter.rect(
                            Rect::from_center_size(h.end, Vec2::splat(12.)),
                            1.,
                            c,
                            border,
                            egui::StrokeKind::Inside,
                        );
                    }
                    Tool::Translate => painter.arrow(h.start, h.end - h.start, Stroke::new(3., c)),
                }
                let label = h.end + 18. * h.direction;
                painter.circle_filled(label, 10., c);
                painter.text(
                    label,
                    egui::Align2::CENTER_CENTER,
                    h.label,
                    egui::FontId::monospace(14.),
                    Color32::BLACK,
                );
            }
        }
    }
}
impl EditorApp {
    pub(in crate::app) fn draw_local_scene(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        rect: Rect,
        before: CameraPose,
    ) {
        if ui.input(|i| i.modifiers.alt || !i.pointer.primary_down())
            && self.local.as_ref().is_some_and(|e| e.gesture.is_none())
        {
            self.handle_viewport_input(ui, response, rect, 1.);
        }
        if !ui.ctx().text_edit_focused() && ui.input(|i| i.key_pressed(Key::F)) {
            if let Some(ed) = &self.local {
                if let Some(p) = ed.pivot() {
                    self.orbit.target = ed.world.transform_point3(p);
                }
            }
        }
        let pose = self.current_pose().unwrap_or(before);
        self.cached_pose = Some(pose);
        let Some(ed) = &mut self.local else {
            return;
        };
        let view = View {
            rect,
            pose,
            world: ed.world,
        };
        if !ed.leaving && ed.review.is_none() {
            if let Err(e) = ed.pointer(ui, response, &view) {
                ed.cancel_drag();
                ed.message = Some(e.to_string());
            }
        }
        self.local_extras();
        let (Some(r), Some(ed)) = (&self.route, &self.local) else {
            return;
        };
        if let Some(stats) = self.renderer.paused_frame(&FrameInput {
            scene: &r.scene,
            library: &r.library,
            pose: &pose,
            settings: &self.settings,
            selected_entity: None,
        }) {
            self.last_stats = stats;
        }
        if let Some(id) = self.texture_id {
            let painter = ui.painter_at(rect);
            painter.image(
                id,
                rect,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
            ed.overlay(
                &painter,
                &view,
                ui.input(|i| i.pointer.interact_pos()),
                self.orbit.distance,
            );
            if self.studio.prefs.compass {
                studio::compass(&painter, rect, pose);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn projected_selection_respects_nearest_face_toggle_and_box_at_50km() -> Result<()> {
        let path = Path::new("plane.csv");
        let mesh=bve_formats::parse_csv("CreateMeshBuilder\nAddVertex,-1,-1,1\nAddVertex,1,-1,1\nAddVertex,0,1,1\nAddFace,0,1,2\nCreateMeshBuilder\nAddVertex,-1,-1,0\nAddVertex,1,-1,0\nAddVertex,0,1,0\nAddFace,0,1,2\n",path)?;
        let mut editor = MeshEditor::new(path, mesh);
        let origin = DVec3::new(40_000., 10., 50_000.);
        let view = View {
            rect: Rect::from_min_size(pos2(143., 52.), vec2(900., 600.)),
            pose: CameraPose::from_basis(
                origin - DVec3::Z * 5.,
                DVec3::Z,
                DVec3::Y,
                0.9,
                0.1,
                1000.,
            )
            .context("camera")?,
            world: DMat4::from_translation(origin),
        };
        let region = Rect::from_center_size(view.rect.center(), Vec2::ZERO);
        editor.pick(&view, Mode::Face, region, false);
        assert_eq!(editor.selection.faces().next().context("face")?.submesh, 1);
        editor.pick(&view, Mode::Face, region, true);
        assert!(editor.selection.is_empty());
        editor.pick(&view, Mode::Batch, view.rect, false);
        assert_eq!(editor.selection.submeshes().count(), 2);
        editor.pick(&view, Mode::Vertex, view.rect, false);
        assert_eq!(editor.selection.vertices().count(), 6);
        let point = view.project(DVec3::Y).context("projected vertex")?;
        editor.pick(
            &view,
            Mode::Vertex,
            Rect::from_center_size(point, Vec2::ZERO),
            false,
        );
        assert_eq!(
            editor.selection.vertices().next().context("vertex")?.vertex,
            2
        );
        editor.fill_selection(Mode::Face, true);
        assert_eq!(editor.selection.faces().count(), 2);
        let marks = editor.highlights();
        assert!(marks
            .iter()
            .all(|mark| mark.faces == [true] && mark.vertices == [true, true, true]));
        assert_eq!(editor.centre(&marks), Some(DVec3::new(0., -1. / 3., 0.5)));
        Ok(())
    }
}
