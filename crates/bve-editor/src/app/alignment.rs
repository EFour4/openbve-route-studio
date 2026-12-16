//! Block-grid alignment transactions.
use super::*;
use anyhow::ensure;
use bve_core::{IntegrationOptions, RailAction, RouteCommandKind as K, RouteIndex, TrackSpline};
#[derive(Default)]
pub(super) struct Panel {
    drag: Option<(usize, DVec2, [f64; 4])>,
    pub at: f64,
    pub end: f64,
    pub rail: u32,
    values: [f64; 4],
    pub target: u32,
    pub active: bool,
}
fn state(idx: &RouteIndex, p: f64, spline: &TrackSpline) -> [f64; 4] {
    let a = &idx.alignment;
    let c = a.curves.iter().rev().find(|c| c.track_pos.0 <= p);
    [
        c.map_or(0., |c| c.radius.0),
        c.map_or(0., |c| c.cant.0),
        a.pitches
            .iter()
            .rev()
            .find(|c| c.track_pos.0 <= p)
            .map_or(0., |c| c.permille.0),
        spline
            .follow_clamped(TrackPos(p))
            .map_or(0., |f| f.ground_height.0),
    ]
}
fn range(
    idx: &RouteIndex,
    spline: &TrackSpline,
    start: f64,
    end: f64,
    values: [f64; 4],
    mask: [bool; 3],
) -> Vec<Patch> {
    let mut ops = vec![];
    let unit = idx.options.units_of_length.last().copied().unwrap_or(1.);
    let authored = |v: [f64; 4]| [vec![v[0] / unit, v[1]], vec![v[2]], vec![v[3] / unit]];
    let mut start_exists = [false; 3];
    let mut restore = [true; 3];
    for c in &idx.commands {
        let i = match c.kind {
            K::Curve(_) => 0,
            K::Pitch(_) => 1,
            K::Height(_) => 2,
            _ => continue,
        };
        if !mask[i] {
            continue;
        }
        let pos = c.track_pos.0;
        if pos == end {
            restore[i] = false
        }
        if pos < start || pos >= end {
            continue;
        }
        start_exists[i] |= pos == start;
        for (j, x) in authored(values)[i].iter().enumerate() {
            ops.push(Patch::Set(c.origin.node, j, x.to_string()));
        }
    }
    for (p, v, needs) in [
        (start, values, start_exists.map(|v| !v)),
        (end, state(idx, end, spline), restore),
    ] {
        for (i, name) in ["Curve", "Pitch", "Height"].iter().enumerate() {
            if mask[i] && needs[i] {
                let args = authored(v)[i]
                    .iter()
                    .map(f64::to_string)
                    .collect::<Vec<_>>()
                    .join(";");
                ops.push(Patch::Insert(
                    Some(TrackPos(p)),
                    format!("Track.{name} {args}"),
                ))
            }
        }
    }
    ops
}
/// Equal, opposite circular arcs finish with parallel heading. The lateral
/// displacement is L*(1-cos(a))/a. Solve for a, allowing for the grade.
fn swap(doc: &mut RouteDocument, p: &Panel) -> Result<()> {
    let idx = doc.index();
    let id = RailIndex(p.target);
    let end = p.end;
    let start = p.at;
    let len = end - start;
    let step = idx.options.block_length.0;
    ensure!(
        len >= 2. * step && (len / (2. * step)).fract().abs() < 1e-7 && id.0 > 0,
        "Select an even number of blocks and a secondary rail / 請選雙數個區段及副軌"
    );
    let at = |s| {
        idx.secondary_rails
            .offset_at(id, TrackPos(s))
            .context("Inactive rail / 軌道未啟用")
    };
    let offset = at(end)?;
    let x = offset.x.0;
    let y = offset.y.0;
    let spline = idx.integrate(IntegrationOptions::to(idx.extent()))?;
    let units = idx.options.units_of_length.last().copied().unwrap_or(1.);
    ensure!(x.hypot(y) < len * 0.25, "Transition too short / 過渡段太短");
    for i in 0..=((idx.extent().0 - start) / step) as usize {
        let pos = start + i as f64 * step;
        let v = state(idx, pos, &spline);
        ensure!(
            v[0] == 0. && v[2] == 0. && at(pos)?.x == offset.x && at(pos)?.y == offset.y,
            "Requires level, parallel tracks to route end / 需平直並行至路線終點"
        );
    }
    let h = (len * len - y * y).sqrt();
    let mut a = 2. * x / h;
    for _ in 0..8 {
        if a.abs() > 1e-10 {
            a *= x * a / (h * (1. - a.cos()))
        }
    }
    let radius = if a.abs() < 1e-9 { 0. } else { h / (2. * a) };
    let mut ops = range(
        idx,
        &spline,
        start,
        end,
        [radius, 0., 1000. * y / h, 0.],
        [true, true, false],
    );
    let mid = start + len * 0.5;
    for op in &mut ops {
        if let Patch::Set(n, 0, v) = op {
            if idx
                .command_at(*n)
                .is_some_and(|c| matches!(c.kind, K::Curve(_)) && c.track_pos.0 >= mid)
            {
                *v = (-radius / units).to_string()
            }
        }
    }
    ops.push(Patch::Insert(
        Some(TrackPos(mid)),
        format!("Track.Curve {};0", -radius / units),
    ));
    for rail in &idx.rails {
        if rail.track_pos.0 >= end && rail.rail.0 != 0 && rail.action != RailAction::TypeChange {
            let (dx, dy) = if rail.rail == id {
                (-x, -y)
            } else {
                (rail.x.0 - x, rail.y.0 - y)
            };
            ops.push(Patch::Set(rail.origin.node, 1, (dx / units).to_string()));
            ops.push(Patch::Set(rail.origin.node, 2, (dy / units).to_string()));
        }
    }
    // Resample every joint inside the turnout. The old player track becomes
    // the opposing S, while other parallel tracks keep their transverse world
    // coordinates. OpenBVE measures the offset along each block's chord X.
    let blocks = (len / step).round() as usize;
    for i in 0..=blocks {
        let pos = TrackPos(start + i as f64 * step);
        let t = i as f64 / blocks as f64;
        let half_angle = a * 2. * t.min(1. - t);
        let rise = radius * (1. - half_angle.cos());
        let travel = if t <= 0.5 { rise } else { x - rise };
        let next = t + 0.5 / blocks as f64;
        let chord_cos = if i == blocks {
            1.
        } else {
            (a * 2. * next.min(1. - next)).cos()
        };
        for span in idx.secondary_rails.spans() {
            if !span.contains(pos) || span.rail.is_primary() {
                continue;
            }
            let Some(old) = idx.secondary_rails.offset_at(span.rail, pos) else {
                continue;
            };
            let factor = if span.rail == id { 2. } else { 1. };
            let dx = (old.x.0 - factor * travel) / (units * chord_cos);
            let dy = (old.y.0 - factor * y * t) / units;
            if let Some(existing) = idx.rails.iter().rev().find(|r| {
                r.track_pos == pos && r.rail == span.rail && r.action != RailAction::TypeChange
            }) {
                if i < blocks {
                    ops.push(Patch::Set(existing.origin.node, 1, dx.to_string()));
                    ops.push(Patch::Set(existing.origin.node, 2, dy.to_string()));
                }
            } else {
                ops.push(Patch::Insert(
                    Some(pos),
                    format!(
                        "Track.Rail {};{};{};{}",
                        span.rail.0, dx, dy, old.rail_type.0
                    ),
                ));
            }
        }
    }
    let shortfall = if radius == 0. {
        len - h
    } else {
        len - 2. * radius * a.sin()
    };
    let mut moves = vec![];
    for obj in &idx.free_objects {
        if obj.track_pos.0 >= end {
            let new = if obj.rail == id {
                0
            } else if obj.rail.0 == 0 {
                id.0
            } else {
                obj.rail.0
            };
            ops.push(Patch::Set(obj.origin.node, 0, new.to_string()));
            moves.push((obj.origin.node, TrackPos(obj.track_pos.0 + shortfall)));
        }
    }
    doc.batch(&ops)?;
    for (node, pos) in moves {
        doc.relocate_command(node, pos)?;
    }
    Ok(())
}
impl EditorApp {
    pub(super) fn block_drag(&mut self, pointer: &crate::gizmo::Pointer) -> bool {
        use bve_core::{CantMm, CurveCommand, CurveEvent, CurveRadius, PitchEvent, PitchPermille};
        let Some(r) = &mut self.route else {
            return false;
        };
        let p = &mut self.studio.align;
        if !p.active
            || self.work.placing.is_some()
            || !self
                .selected
                .and_then(|i| r.scene.entity(i))
                .is_some_and(|e| e.kind == EntityKind::Rail)
        {
            p.drag = None;
            return false;
        }
        let Some(frame) = r
            .scene
            .spline
            .attachment_frame(RailIndex(p.rail), TrackPos(p.at))
        else {
            return false;
        };
        let origin = frame.transform_point3(DVec3::new(0., 1., r.scene.block_length * 0.5));
        let length = (pointer.camera.position.distance(origin) * 0.12).clamp(0.5, 7.);
        for (i, dir, color) in [
            (0, frame.x_axis.truncate(), [1., 0.2, 0.1, 1.]),
            (2, frame.y_axis.truncate(), [0.2, 1., 0.2, 1.]),
        ] {
            let tip = origin + dir * length;
            r.scene.overlays.push(([origin, tip], color));
            for side in [pointer.camera.right, pointer.camera.up] {
                r.scene.overlays.push((
                    [tip - side * length * 0.09, tip + side * length * 0.09],
                    color,
                ))
            }
            if pointer.press
                && pointer
                    .camera
                    .world_point_to_pixel(tip, pointer.size)
                    .is_some_and(|q| q.distance(pointer.mouse) < 13.)
            {
                p.drag = Some((i, pointer.mouse, p.values));
                return true;
            }
        }
        let Some((i, mouse, initial)) = p.drag else {
            return false;
        };
        let idx = r.history.doc.index();
        let step = r.scene.block_length;
        let cancel = !pointer.down && pointer.mouse == mouse;
        if !pointer.down {
            p.drag = None;
            let ops = range(
                idx,
                &r.scene.spline,
                p.at,
                p.end,
                p.values,
                [initial[0] != p.values[0], initial[2] != p.values[2], false],
            );
            if !cancel && !ops.is_empty() {
                self.apply(ops)
            } else if let Ok(scene) = RouteScene::build(&r.history.doc) {
                p.values = initial;
                r.scene = scene;
                r.scene.refresh_bounds(&r.library);
                self.pick_stale = true;
            }
            return true;
        }
        if p.end <= p.at || p.at % step != 0. || p.end % step != 0. {
            return true;
        }
        let delta = pointer.mouse - mouse;
        let x = if i == 0 {
            let curve = if initial[0] == 0. {
                0.
            } else {
                1. / initial[0]
            } + delta.x * 0.000025;
            if curve.abs() < 1e-8 {
                0.
            } else {
                1. / curve
            }
        } else {
            (initial[2] - delta.y * 0.25).clamp(-250., 250.)
        };
        if p.values[i] == x {
            return true;
        }
        p.values[i] = x;
        let mut a = idx.alignment.clone();
        let end = state(idx, p.end, &r.scene.spline);
        let keep = |s: TrackPos| s.0 < p.at || s.0 >= p.end;
        if i == 0 {
            a.curves.retain(|v| keep(v.track_pos));
            for (at, v) in [(p.at, p.values), (p.end, end)] {
                a.curves.push(CurveEvent {
                    track_pos: TrackPos(at),
                    radius: CurveRadius(v[0]),
                    cant: CantMm(v[1]),
                })
            }
            a.curves
                .sort_by(|a, b| a.track_pos.0.total_cmp(&b.track_pos.0))
        } else {
            a.pitches.retain(|v| keep(v.track_pos));
            for (at, v) in [(p.at, p.values), (p.end, end)] {
                a.pitches.push(PitchEvent {
                    track_pos: TrackPos(at),
                    permille: PitchPermille(v[2]),
                })
            }
            a.pitches
                .sort_by(|a, b| a.track_pos.0.total_cmp(&b.track_pos.0))
        }
        let block = idx.options.block_length;
        if let (Ok(mut spline), Some(c)) = (
            a.integrate(
                IntegrationOptions::new(TrackPos(0.), idx.extent(), block).with_block_length(block),
            ),
            idx.commands.first(),
        ) {
            spline.attach_secondary_rails(idx.secondary_rails.clone());
            let d = crate::tools::Draft {
                node: c.origin.node,
                kind: K::Curve(CurveCommand {
                    origin: c.origin,
                    track_pos: TrackPos(p.at),
                    radius: CurveRadius(p.values[0]),
                    cant: CantMm(p.values[1]),
                }),
                pos: TrackPos(p.at),
                pose: Default::default(),
                list: String::new(),
            };
            if let Err(e) = crate::live::preview_spline(
                &mut r.scene,
                &r.history.doc,
                &d,
                &d,
                &r.library,
                Some(spline),
            ) {
                self.last_error = Some(e.to_string())
            }
            if let Some(index) = &mut self.pick_index {
                index.refit(&r.scene, &r.library)
            }
        }
        true
    }
    pub(super) fn studio_pick(&mut self) {
        let Some(r) = &self.route else { return };
        let Some(e) = self
            .selected
            .and_then(|i| r.scene.entity(i))
            .filter(|e| e.kind == EntityKind::Rail)
        else {
            return;
        };
        let p = &mut self.studio.align;
        p.at = e.track_pos;
        p.end = p.at + r.scene.block_length;
        p.rail = e.rail;
        p.active = true;
        p.values = state(r.history.doc.index(), p.at, &r.scene.spline);
        if p.rail != 0 {
            p.target = p.rail
        }
        if self.studio.pick_stop {
            let mut w = bve_core::traffic::Waypoint {
                pos: self
                    .selected_hit
                    .as_ref()
                    .and_then(|hit| {
                        let frame = r
                            .scene
                            .spline
                            .attachment_frame(RailIndex(e.rail), TrackPos(p.at))?;
                        let dz = frame
                            .inverse()
                            .transform_point3(hit.point)
                            .z
                            .clamp(0., r.scene.block_length - 1e-6);
                        Some(TrackPos((p.at + dz).min(r.scene.extent)))
                    })
                    .unwrap_or(TrackPos(p.at)),
                rail: RailIndex(e.rail),
                ..Default::default()
            };
            if let Some(last) = self.studio.table.draft.stops.last_mut() {
                if w.pos < last.pos {
                    last.direction = -1;
                    w.direction = -1;
                }
            }
            self.studio.table.draft.stops.push(w);
            self.studio.pick_stop = false;
        }
        if self.studio.objects.spline {
            self.studio.objects.pick(p.at, p.rail)
        }
    }
    pub(super) fn block_inspector(&mut self, ui: &mut egui::Ui) {
        let l = self.locale;
        let t = |a, b| tr(l, a, b);
        let Some(r) = &self.route else { return };
        let p = &mut self.studio.align;
        if !p.active
            || !self
                .selected
                .and_then(|i| r.scene.entity(i))
                .is_some_and(|e| e.kind == EntityKind::Rail)
        {
            return;
        }
        let step = r.scene.block_length;
        ui.strong(t("Track alignment", "軌道線形"));
        ui.horizontal(|ui| {
            ui.label(format!("Rail {}", p.rail));
            if ui
                .button(t("Drive / Follow This Rail", "在此軌道試乘"))
                .clicked()
            {
                self.mode = CameraMode::TrackFollow;
                self.track_view = TrackView::Cab;
                self.track_pos = p.at;
                self.track_rail = p.rail;
                self.reference_track_pos = p.at;
            }
        });
        ui.horizontal(|ui| {
            ui.label(t("Range (m)", "里程範圍（米）"));
            ui.add(egui::DragValue::new(&mut p.at).speed(step));
            ui.label("→");
            ui.add(egui::DragValue::new(&mut p.end).speed(step));
        });
        egui::Grid::new("curve-values").show(ui, |ui| {
            for (name, x) in [
                t("Radius (m) · 0 straight", "彎道半徑（米）· 0 直線"),
                t("Cant (mm)", "超高（毫米）"),
                t("Grade (‰)", "坡度斜率（‰）"),
                t("Ground height (m)", "地面高度（米）"),
            ]
            .into_iter()
            .zip(&mut p.values)
            {
                ui.label(name);
                ui.add(egui::DragValue::new(x).speed(0.1));
                ui.end_row()
            }
        });
        let apply = ui.button(t("Apply to range", "套用至範圍")).clicked();
        let mut crossover = false;
        ui.collapsing(
            t("Player path crossover", "列車行駛軌道切換精靈"),
            |ui| {
                ui.horizontal(|ui| {
                    ui.label("Rail 0 ⇄");
                    ui.add(egui::DragValue::new(&mut p.target));
                });
                ui.label(t(
                    "Level parallel tracks only. Chainage changes along the S curve.",
                    "只適用於平直並行路段。S 彎會改變縱向里程。",
                ));
                crossover = ui.button(t("Create crossover", "建立道岔")).clicked();
            },
        );
        if !apply && !crossover {
            return;
        }
        if p.at < 0. || p.end <= p.at || p.at % step != 0. || p.end % step != 0. {
            self.last_error = Some(t("Use whole blocks", "請選取完整區段").into());
            return;
        }
        if apply {
            let old = state(r.history.doc.index(), p.at, &r.scene.spline);
            let ops = range(
                r.history.doc.index(),
                &r.scene.spline,
                p.at,
                p.end,
                p.values,
                [
                    old[..2] != p.values[..2],
                    old[2] != p.values[2],
                    old[3] != p.values[3],
                ],
            );
            self.apply(ops);
        } else {
            let panel = std::mem::take(p);
            let result = (|| -> Result<()> {
                let Some(r) = self.route.as_mut() else {
                    return Ok(());
                };
                let mut doc = r.history.doc.clone();
                let moved = doc
                    .index()
                    .free_objects
                    .iter()
                    .filter(|o| o.track_pos.0 >= panel.end)
                    .map(|o| o.origin.node)
                    .collect::<Vec<_>>();
                swap(&mut doc, &panel)?;
                let scene = RouteScene::build(&doc)?;
                r.history.transaction(doc, None, &moved)?;
                self.present(scene, None);
                Ok(())
            })();
            if let Err(e) = result {
                self.studio.align = panel;
                self.last_error = Some(e.to_string())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edits::History;
    #[test]
    fn inherited_range_crossover_and_undo() -> Result<()> {
        let source="With Track\n0,.RailStart 10002;4;0;0,.RailStart 3;-6;1;0,.Curve 0,.Pitch 0\n75,.Pitch 0\n200,.FreeObj 0;1;1;2\n300,.Pitch 0\n";
        let doc = RouteDocument::from_text("route.csv", source)?;
        let mut h = History::new(doc.clone());
        let mut edited = doc.clone();
        let spline = doc
            .index()
            .integrate(IntegrationOptions::to(TrackPos(300.)))?;
        edited.batch(&range(
            doc.index(),
            &spline,
            50.,
            100.,
            [300., 80., 30., 0.],
            [true, true, false],
        ))?;
        let s = edited
            .index()
            .integrate(IntegrationOptions::to(TrackPos(300.)))?;
        assert_eq!(
            s.follow(TrackPos(80.)).context("grade")?.pitch_permille.0,
            30.
        );
        assert_eq!(s.follow(TrackPos(105.)).context("restore")?.radius.0, 0.);
        h.commit(edited, None)?;
        h.step(false, None)?;
        assert_eq!(h.doc.render_root(), source);
        let mut swapped = doc.clone();
        let id = doc.index().free_objects[0].origin.node;
        swap(
            &mut swapped,
            &Panel {
                at: 25.,
                end: 125.,
                target: 10002,
                ..Default::default()
            },
        )?;
        let updated = swapped
            .index()
            .integrate(IntegrationOptions::to(TrackPos(300.)))?;
        for pos in [25., 50., 75., 100., 125., 175.] {
            let other = updated
                .attachment_frame(RailIndex(3), TrackPos(pos))
                .context("neighbour")?
                .w_axis;
            assert!(
                (other.x + 6.).abs() < 1e-6 && (other.y - 1.).abs() < 1e-6,
                "{pos} {other:?}"
            );
        }
        let crossing = updated
            .attachment_frame(RailIndex(10002), TrackPos(75.))
            .context("crossing")?
            .w_axis;
        assert!((crossing.x - 2.).abs() < 1e-6);
        let obj = &swapped.index().free_objects[0];
        let pos = updated
            .attachment_frame(obj.rail, obj.track_pos)
            .context("rail")?
            .w_axis
            .truncate();
        assert!(
            pos.distance(DVec3::new(0., 0., 200.)) < 1e-5,
            "{pos:?} {}",
            swapped.render_root()
        );
        h.transaction(swapped, None, &[id])?;
        h.step(false, None)?;
        assert_eq!(h.doc.render_root(), source);
        Ok(())
    }
}
