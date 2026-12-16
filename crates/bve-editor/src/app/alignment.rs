//! Block-grid alignment transactions.
use super::*;
use anyhow::ensure;
use bve_core::{IntegrationOptions, RailAction, RouteCommandKind as K, RouteIndex, TrackSpline};
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) enum Step {
    #[default]
    Off,
    Start,
    End,
    Review,
}

#[derive(Default)]
pub(super) struct Panel {
    pub phase: Step,
    pub hard: bool,
    drag: Option<(usize, DVec2, [f64; 4])>,
    pub at: f64,
    pub end: f64,
    pub rail: u32,
    pub(super) values: [f64; 4],
    pub target: u32,
    pub active: bool,
}
impl Panel {
    pub(super) fn span(at: f64, end: f64) -> Self {
        Self {
            at,
            end,
            ..Self::default()
        }
    }
    pub fn crossing(&self) -> bool {
        self.phase != Step::Off
    }
    fn pick_joint(&mut self, rail: RailIndex, at: TrackPos, block: f64) {
        match self.phase {
            Step::Start => {
                self.at = at.0;
                self.end = self.at + 4. * block;
                self.phase = Step::End;
            }
            Step::End | Step::Review if !rail.is_primary() && at.0 >= self.at + 50. => {
                self.end = at.0;
                self.target = rail.0;
                self.phase = Step::Review;
            }
            _ => {}
        }
    }
}
pub(super) fn state(idx: &RouteIndex, p: f64, spline: &TrackSpline) -> [f64; 4] {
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
fn smooth(t: f64) -> f64 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}
fn eased(p: &Panel, first: [f64; 4], last: [f64; 4], i: usize, count: usize) -> [f64; 4] {
    if p.hard || p.end - p.at < 75. {
        return p.values;
    }
    let mut v = p.values;
    let edge = if i < count / 2 { first } else { last };
    let u = smooth((i + 1).min(count - i) as f64 / count.div_ceil(2).min(4) as f64);
    let inverse = |x: f64| if x.abs() < 1e-10 { 0. } else { 1. / x };
    v[0] = inverse(mix(inverse(edge[0]), inverse(v[0]), u));
    for j in 1..3 {
        v[j] = mix(edge[j], v[j], u)
    }
    v
}
pub(super) fn transition(
    idx: &RouteIndex,
    s: &TrackSpline,
    p: &Panel,
    mask: [bool; 3],
) -> Vec<Patch> {
    let step = idx.options.block_length.0;
    if p.hard || p.end - p.at < 75. {
        return range(idx, s, p.at, p.end, p.values, mask);
    }
    let first = state(idx, (p.at - step).max(0.), s);
    let last = state(idx, p.end, s);
    let mut ops = Vec::new();
    let count = ((p.end - p.at) / step).round() as usize;
    for i in 0..count {
        let at = p.at + i as f64 * step;
        let v = eased(p, first, last, i, count);
        let mut local = range(idx, s, at, at + step, v, mask);
        // Only the last interval restores inherited alignment.
        if i + 1 < count {
            local.retain(|op| !matches!(op,Patch::Insert(Some(x),_) if x.0>at))
        }
        ops.extend(local)
    }
    ops
}

fn offset(s: &TrackSpline, id: RailIndex, x: f64) -> Option<DVec2> {
    let a = s.secondary_rail_at(id, TrackPos(x))?.offset;
    Some(DVec2::new(a.x.0, a.y.0))
}
fn target(s: &TrackSpline, p: &Panel, x: f64) -> Option<DVec2> {
    let k = RailIndex(p.target);
    let end = offset(s, k, p.end)?;
    let d = offset(s, k, x).unwrap_or(end);
    Some(d * smooth((x - p.at) / (p.end - p.at)))
}
fn ideal(s: &TrackSpline, p: &Panel, x: f64) -> Option<DVec3> {
    let a = s.follow(TrackPos(x))?;
    let d = target(s, p, x)?;
    Some(a.world_position + DVec3::new(a.yaw.0.cos() * d.x, d.y, -a.yaw.0.sin() * d.x))
}

// Fit the native constant-radius blocks to the desired heading field.
// Solve one amplitude for the S component. This keeps the two boundary
// headings fixed, including across the middle block of an odd-length run.
pub(super) fn swap(doc: &mut RouteDocument, p: &Panel) -> Result<()> {
    let idx = doc.index();
    let step = idx.options.block_length.0;
    let extent = idx.extent();
    let len = p.end - p.at;
    ensure!(
        p.target > 0
            && len >= 50.
            && (p.at / step - (p.at / step).round()).abs() < 1e-7
            && (len / step - (len / step).round()).abs() < 1e-7
            && p.at >= 0.
            && p.end <= extent.0
            && (len / step).round() >= 2.,
        "Pick a secondary rail at least 50 m ahead / 請在前方最少 50 米點選副軌"
    );
    let id = RailIndex(p.target);
    let s = idx.integrate(IntegrationOptions::to(extent))?;
    let exit = offset(&s, id, p.end)
        .context("Pick a block where the target rail is active / 請點選目標副軌有效的區段")?;
    let unit = idx.options.units_of_length.last().copied().unwrap_or(1.);
    let count = (len / step).round() as usize;
    let total = ((extent.0 - p.at) / step).floor() as usize;
    let joint = |i: usize| p.at + i as f64 * step;
    let base = s.follow(TrackPos(p.at)).context("Start / 起點")?;
    let out = s.follow(TrackPos(p.end)).context("End / 終點")?;
    let side = |yaw: f64| DVec3::new(yaw.cos(), 0., -yaw.sin());
    let mut nodes = vec![];
    let span = idx
        .secondary_rails
        .spans()
        .iter()
        .find(|v| v.rail == id && v.contains(TrackPos(p.end)))
        .context("Target / 目標軌")?;
    let last = span.end.map_or(extent.0, |x| x.0);
    let final_offset = offset(&s, id, last).unwrap_or(exit);
    for i in 0..=total {
        let x = joint(i);
        let a = s.follow(TrackPos(x)).context("Mileage / 里程")?;
        // A reused rail number starts a new lifetime. Ease back to the
        // base alignment after this turnout's target actually ends.
        let active = x <= last;
        let d = if active {
            target(&s, p, x).context("Target / 目標軌")?
        } else {
            final_offset * (1. - smooth((x - last) / len))
        };
        let u = (i as f64 / count as f64).min(1.);
        let grad = (offset(&s, id, x + step).unwrap_or(d) - offset(&s, id, x - step).unwrap_or(d))
            / (2. * step);
        let yaw = a.yaw.0
            + if active {
                (grad.x * smooth(u)).atan()
            } else {
                0.
            };
        nodes.push((
            a.world_position + side(a.yaw.0) * d.x + DVec3::Y * d.y,
            yaw,
            6. * u * (1. - u),
            active,
        ));
    }
    let arc = |yaw: f64, turn: f64, h: f64| {
        let mid = yaw + 0.5 * turn;
        let chord = if turn.abs() < 1e-9 {
            h
        } else {
            2. * h * (turn * 0.5).sin() / turn
        };
        DVec3::new(mid.sin(), 0., mid.cos()) * chord
    };
    let fit = |amp: f64| {
        let mut pos = base.world_position;
        for w in nodes[..=count].windows(2) {
            let [a, b] = [w[0], w[1]];
            let yaw = a.1 + a.2 * amp;
            let dz = (step * step - (b.0.y - a.0.y).powi(2)).max(0.).sqrt();
            pos += arc(yaw, b.1 + b.2 * amp - yaw, dz);
        }
        (pos - nodes[count].0).dot(side(out.yaw.0))
    };
    let mut amp = exit.x / len;
    for _ in 0..6 {
        let err = fit(amp);
        if err.abs() < 1e-8 {
            break;
        }
        let deriv = (fit(amp + 1e-5) - err) * 1e5;
        ensure!(deriv.abs() > 1e-6, "Extend transition / 請延長換軌範圍");
        amp -= err / deriv;
    }
    ensure!(
        fit(amp).abs() < 0.001 && amp.abs() < 1.5,
        "Extend transition / 請延長換軌範圍"
    );
    let mut ops = vec![];
    let mut pos = base.world_position;
    let mut yaw = base.yaw.0;
    let mut prev = [f64::NAN; 3];
    for (i, w) in nodes.windows(2).enumerate() {
        let [a, b] = [w[0], w[1]];
        let at = joint(i);
        let rise = b.0.y - a.0.y;
        ensure!(
            rise.abs() < step,
            "Extend grade transition / 請延長坡度過渡段"
        );
        let h = (step * step - rise * rise).sqrt();
        let mut end_yaw = b.1 + amp * b.2;
        if i >= count {
            // Correct lateral drift while retaining the original base curve.
            let error = (pos + arc(yaw, end_yaw - yaw, h) - b.0).dot(side(b.1));
            end_yaw -= error / h;
        }
        // A microscopic correction otherwise emits radii so large that
        // legacy sqrt(1-cos(angle)) collapses the entire chord to zero.
        if (end_yaw - yaw).abs() < 0.00001 {
            end_yaw = yaw;
        }
        let turn = end_yaw - yaw;
        let r = if turn.abs() < 1e-10 { 0. } else { h / turn };
        let values = [r, state(idx, at, &s)[1], 1000. * rise / h, 0.];
        let mask = [
            (prev[0] - r).abs() > 1e-6
                || prev[1] != values[1]
                || idx.alignment.curves.iter().any(|c| c.track_pos.0 == at),
            i == 0
                || (prev[2] - values[2]).abs() > 1e-7
                || idx.alignment.pitches.iter().any(|c| c.track_pos.0 == at),
            false,
        ];
        if mask[0] || mask[1] {
            let mut patches = range(idx, &s, at, at + step, values, mask);
            if i + 1 < total {
                patches.retain(|op| !matches!(op,Patch::Insert(Some(x),_) if x.0>at))
            }
            ops.extend(patches);
        }
        prev = [r, values[1], values[2]];
        pos += arc(yaw, turn, h) + DVec3::Y * rise;
        yaw = end_yaw;
    }
    let mut next = doc.clone();
    next.batch(&ops)?;
    let changed = next.index().integrate(IntegrationOptions::to(extent))?;
    ops.clear();
    for (i, node) in nodes.iter().enumerate() {
        let x = joint(i);
        let at = TrackPos(x);
        let a = s.follow(at).context("Track")?;
        let frame = changed
            .attachment_frame(RailIndex(0), at)
            .with_context(|| format!("Check alignment at {x} m / 請檢查 {x} 米的線形"))?;
        let dir = side(a.yaw.0);
        let delta = frame.w_axis.truncate() - a.world_position;
        let projected = dir.dot(frame.x_axis.truncate());
        ensure!(projected.abs() > 0.1, "Extend transition / 請延長換軌範圍");
        for span in idx
            .secondary_rails
            .spans()
            .iter()
            .filter(|v| v.contains(at))
        {
            let Some(old) = offset(&s, span.rail, x) else {
                continue;
            };
            let d = if span.rail == id && node.3 {
                old * (1. - smooth((x - p.at) / len))
            } else {
                old
            };
            let dx = (d.x - delta.dot(dir)) / (projected * unit);
            let dy = (d.y - delta.y) / unit;
            if let Some(cmd) = idx.rails.iter().rev().find(|r| {
                r.rail == span.rail && r.track_pos == at && r.action != RailAction::TypeChange
            }) {
                ops.push(Patch::Set(cmd.origin.node, 1, dx.to_string()));
                ops.push(Patch::Set(cmd.origin.node, 2, dy.to_string()));
            } else {
                ops.push(Patch::Insert(
                    Some(at),
                    format!("Track.Rail {};{dx};{dy}", span.rail.0),
                ));
            }
        }
    }
    next.batch(&ops)?;
    let after = next.index().integrate(IntegrationOptions::to(extent))?;
    ops.clear();
    for obj in idx.free_objects.iter().filter(|o| o.track_pos.0 >= p.at) {
        let Some(old) = s.attachment_frame(obj.rail, obj.track_pos) else {
            continue;
        };
        let world = crate::scene::pose_world(&old, &obj.pose);
        let mut rail = obj.rail;
        if obj.track_pos.0 >= p.end && obj.track_pos.0 <= last {
            if rail == id {
                rail = RailIndex(0)
            } else if rail.is_primary() {
                rail = id
            }
        }
        let mut mileage = obj.track_pos;
        let mut best = None;
        for _ in 0..6 {
            let Some(frame) = after.attachment_frame(rail, mileage) else {
                break;
            };
            let local = frame.inverse() * world;
            let err = local.w_axis.z;
            if best
                .as_ref()
                .is_none_or(|(_, m): &(TrackPos, glam::DMat4)| err.abs() < m.w_axis.z.abs())
            {
                best = Some((mileage, local))
            }
            if err.abs() < 1e-7 {
                break;
            }
            mileage.0 = (mileage.0 + err).clamp(0., extent.0);
        }
        let Some((at, m)) = best else { continue };
        let (y, x, z) = m
            .to_scale_rotation_translation()
            .1
            .to_euler(glam::EulerRot::YXZ);
        let text = format!(
            "Track.FreeObj {};{};{};{};{};{};{}",
            rail.0,
            obj.structure.0,
            m.w_axis.x / unit,
            m.w_axis.y / unit,
            y.to_degrees(),
            -x.to_degrees(),
            -z.to_degrees()
        );
        ops.push(Patch::Delete(obj.origin.node));
        ops.push(Patch::Insert(Some(at), text));
    }
    next.batch(&ops)?;
    *doc = next;
    Ok(())
}

pub(super) fn preview(scene: &mut RouteScene, p: &Panel) {
    if !p.crossing() || p.end - p.at < 50. || p.end > scene.extent {
        return;
    }
    let n = ((p.end - p.at) / 2.).ceil().min(4096.) as usize;
    let mut prev = None;
    for i in 0..=n {
        let Some(v) = ideal(&scene.spline, p, mix(p.at, p.end, i as f64 / n as f64)) else {
            return;
        };
        if let Some(last) = prev {
            let cross = DVec3::Y.cross(v - last).normalize_or_zero();
            for j in -6..=6 {
                let off = cross * (0.035 * f64::from(j)) + DVec3::Y * 0.28;
                scene
                    .overlays
                    .push(([last + off, v + off], [0.08, 1., 0.38, 1.]));
            }
        }
        prev = Some(v);
    }
}
impl EditorApp {
    pub(super) fn block_drag(&mut self, pointer: &crate::gizmo::Pointer) -> bool {
        use bve_core::{CantMm, CurveCommand, CurveEvent, CurveRadius, PitchEvent, PitchPermille};
        let Some(r) = &mut self.route else {
            return false;
        };
        let p = &mut self.studio.align;
        if p.crossing()
            || self.studio.objects.spline
            || !p.active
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
            let ops = transition(
                idx,
                &r.scene.spline,
                p,
                [initial[0] != p.values[0], initial[2] != p.values[2], false],
            );
            if !cancel && !ops.is_empty() {
                self.apply(ops)
            } else if let Ok(scene) = RouteScene::build(&r.history.doc) {
                p.values = initial;
                self.renderer.invalidate_view();
                self.studio.live.invalidate();
                self.panels.rebuild(&scene);
                r.scene = scene;
                r.scene.refresh_bounds(&r.library);
                self.pick_stale = true;
            }
            return true;
        }
        if p.at < 0.
            || p.end > r.scene.extent
            || p.end <= p.at
            || p.at % step != 0.
            || p.end % step != 0.
        {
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
        let first = state(idx, (p.at - step).max(0.), &r.scene.spline);
        let count = ((p.end - p.at) / step).round() as usize;
        let events = (0..count)
            .map(|j| (p.at + step * j as f64, eased(p, first, end, j, count)))
            .chain([(p.end, end)]);
        if i == 0 {
            a.curves.retain(|v| keep(v.track_pos));
            for (at, v) in events {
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
            for (at, v) in events {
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
            self.renderer.invalidate_view();
            self.studio.live.invalidate();
            self.work.refresh_variants(r, &mut self.renderer);
            if let Some(index) = &mut self.pick_index {
                self.panels.hover = None;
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
        if p.crossing() {
            p.pick_joint(
                RailIndex(e.rail),
                TrackPos(e.track_pos),
                r.scene.block_length,
            );
            return;
        }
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
        if p.crossing()
            || self.studio.objects.spline
            || !p.active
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
        let mut ease = !p.hard;
        ui.checkbox(
            &mut ease,
            t(
                "Ease curve and grade ≥ 75 m",
                "自動緩和曲線／豎曲線過渡 ≥ 75 m",
            ),
        );
        p.hard = !ease;
        if ui.button(t("Track crossover", "道岔換軌")).clicked() {
            self.start_crossover();
            return;
        }
        if !apply {
            return;
        }
        if p.at < 0.
            || p.end > r.scene.extent
            || p.end <= p.at
            || p.at % step != 0.
            || p.end % step != 0.
        {
            self.last_error = Some(t("Use whole blocks", "請選取完整區段").into());
            return;
        }
        if apply {
            let old = state(r.history.doc.index(), p.at, &r.scene.spline);
            let ops = transition(
                r.history.doc.index(),
                &r.scene.spline,
                p,
                [
                    old[..2] != p.values[..2],
                    old[2] != p.values[2],
                    old[3] != p.values[3],
                ],
            );
            self.apply(ops);
        }
    }
    pub(super) fn guide(&mut self, ui: &mut egui::Ui) {
        let Some(r) = &self.route else { return };
        let l = self.locale;
        let t = |a, b| tr(l, a, b);
        let p = &mut self.studio.align;
        let b = &mut self.studio.objects;
        let mut apply = false;
        let mut cancel = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let prompt = match p.phase {
            Step::Start => t(
                "Crossover · 1/2   Pick the starting block on Rail 0",
                "道岔換軌   1/2   請在 3D 視口點選換軌起點區塊（預設主軌 0）",
            ),
            Step::End => t(
                "Crossover · 2/2   Pick a secondary rail ≥ 50 m ahead",
                "道岔換軌   2/2   請在前方目標副軌點選匯入終點（至少 50 米，單雙數區塊皆可）",
            ),
            Step::Review => t(
                "Crossover · 2/2   Check the green path and apply",
                "道岔換軌   2/2   核對綠色預覽，確認後套用",
            ),
            _ if self.studio.pick_stop => t(
                "Pick the next train stop on a rail",
                "點選軌道以設定下一個停車點",
            ),
            _ if b.spline && b.ready => t(
                "Spline / Loft · 2/2   Check the range and apply",
                "連續樣條／放樣   2/2   核對里程範圍後套用",
            ),
            _ if b.spline && b.pick_end => t(
                "Spline / Loft · 2/2   Pick end on same rail, apply in panel",
                "連續樣條／放樣   2/2   點選同一軌道的終點，再於面板套用",
            ),
            _ if b.spline => t(
                "Spline / Loft · 1/2   Pick start rail or enter range in panel",
                "連續樣條／放樣   1/2   點選起點軌道或在面板輸入範圍",
            ),
            _ if self.work.placing.is_some() => t(
                "Stamp · Wheel to rotate, click to place repeatedly",
                "擺放物件   滾輪旋轉，按左鍵連續放置",
            ),
            _ if self.studio.page == 1 => t(
                "Alignment · Click a rail, then drag curve or grade handles",
                "線形坡彎   點選軌道區塊，再拖曳控制柄調整曲率或坡度",
            ),
            _ if self.work.current.is_some() && !self.studio.select => match self.work.gizmo.mode {
                crate::gizmo::Mode::Translate => t(
                    "Move · Drag an axis to offset the selection",
                    "平移   拖曳座標軸移動已選物件",
                ),
                crate::gizmo::Mode::Rotate => {
                    t("Rotate · Drag a ring to rotate", "旋轉   拖曳圓環調整方向")
                }
                crate::gizmo::Mode::Slide => t(
                    "Slide · Drag along the running rail",
                    "沿軌滑動   拖曳控制柄調整里程",
                ),
            },
            _ => return,
        };
        egui::Frame::new()
            .fill(egui::Color32::from_rgb(30, 66, 79))
            .inner_margin(6)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.strong(prompt);
                    if b.spline {
                        ui.label(t("From", "起點"));
                        ui.add(egui::DragValue::new(&mut b.a).suffix(" m"));
                        ui.label(t("To", "終點"));
                        ui.add(egui::DragValue::new(&mut b.b).suffix(" m"));
                        ui.label(t("Rail", "軌道"));
                        ui.add(egui::DragValue::new(&mut b.rail));
                        if ui.button(t("Apply", "套用")).clicked() {
                            b.commit = true;
                        }
                    }
                    if p.crossing() {
                        let step = r.scene.block_length;
                        for (label, x) in [
                            (t("From", "起點"), &mut p.at),
                            (t("To", "終點"), &mut p.end),
                        ] {
                            ui.label(label);
                            ui.add(
                                egui::DragValue::new(x)
                                    .speed(step)
                                    .suffix(" m")
                                    .range(0.0..=r.scene.extent),
                            );
                            *x = (*x / step).round() * step;
                        }
                        egui::ComboBox::from_id_salt("target")
                            .width(90.)
                            .selected_text(format!("Rail {}", p.target))
                            .show_ui(ui, |ui| {
                                for id in r.scene.rail_ids().into_iter().filter(|i| *i > 0) {
                                    ui.selectable_value(&mut p.target, id, format!("Rail {id}"));
                                }
                            });
                        let valid = p.end - p.at >= 50.
                            && p.target != 0
                            && target(&r.scene.spline, p, p.end).is_some();
                        apply = ui
                            .add_enabled(valid, egui::Button::new(t("Apply", "套用")))
                            .clicked();
                    }
                    cancel |= ui.button(t("Cancel  Esc", "取消  Esc")).clicked();
                });
            });
        if cancel {
            if self.studio.page == 1 {
                self.studio.page = 0;
                self.work.gizmo.handles = false;
            }
            p.phase = Step::Off;
            b.spline = false;
            b.commit = false;
            b.ready = false;
            b.pick_end = false;
            self.work.placing = None;
            self.studio.pick_stop = false
        } else if apply {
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
                    .filter(|o| o.track_pos.0 >= panel.at)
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
    fn east_rail_turnout_in_memory() -> Result<()> {
        let Some(path) = std::env::var_os("BVE_EAST_RAIL_ROUTE") else {
            return Ok(());
        };
        let doc = RouteDocument::load(path)?;
        let mut h = History::new(doc.clone());
        let mut d = doc.clone();
        let panel = Panel {
            at: 22675.,
            end: 22750.,
            target: 1,
            ..Default::default()
        };
        let moved = doc
            .index()
            .free_objects
            .iter()
            .filter(|o| o.track_pos.0 >= panel.at)
            .map(|o| o.origin.node)
            .collect::<Vec<_>>();
        swap(&mut d, &panel)?;
        assert_eq!(doc.index().free_objects.len(), d.index().free_objects.len());
        RouteScene::build(&d)?;
        h.transaction(d, None, &moved)?;
        h.step(false, None)?;
        assert_eq!(doc.render_root(), h.doc.render_root());
        Ok(())
    }
    #[test]
    fn transition_eases_both_boundaries() -> Result<()> {
        let mut doc =
            RouteDocument::from_text("test.csv", "With Track\n0,.Pitch 0,.Curve 0\n250,.Pitch 0")?;
        let idx = doc.index();
        let s = idx.integrate(IntegrationOptions::to(idx.extent()))?;
        let p = Panel {
            at: 25.,
            end: 100.,
            values: [100., 50., 12., 0.],
            ..Default::default()
        };
        doc.batch(&transition(idx, &s, &p, [true, true, false]))?;
        let s = doc
            .index()
            .integrate(IntegrationOptions::to(TrackPos(250.)))?;
        for (pos, r, grade) in [
            (25., 200., 6.),
            (50., 100., 12.),
            (75., 200., 6.),
            (100., 0., 0.),
        ] {
            let v = state(doc.index(), pos, &s);
            assert_eq!((v[0], v[2]), (r, grade));
        }
        Ok(())
    }
    #[test]
    fn curved_graded_turnout() -> Result<()> {
        for end in [75., 100., 125.] {
            let mut d=RouteDocument::from_text("route.csv","With Track\n0,.RailStart 5;4;0;0,.Curve -300,.Pitch 12\n150,.Rail 5;4.5;1\n168,.FreeObj 0;4;1.25;0.3;15;2;5\n250,.RailEnd 5;5;1\n300,.Pitch 0\n")?;
            let mut p = Panel {
                phase: Step::Start,
                ..Default::default()
            };
            p.pick_joint(RailIndex(0), TrackPos(25.), 25.);
            p.pick_joint(RailIndex(5), TrackPos(50.), 25.);
            assert_eq!(p.phase, Step::End);
            p.pick_joint(RailIndex(5), TrackPos(end), 25.);
            assert_eq!(p.phase, Step::Review);
            let s = d
                .index()
                .integrate(IntegrationOptions::to(TrackPos(300.)))?;
            let a = s.follow(TrackPos(end)).context("end")?;
            let obj_pose = d.index().free_objects[0].pose;
            swap(&mut d, &p)?;
            let new = d
                .index()
                .integrate(IntegrationOptions::to(TrackPos(300.)))?;
            let obj = &d.index().free_objects[0];
            let old_pose = crate::scene::pose_world(
                &s.attachment_frame(RailIndex(0), TrackPos(168.))
                    .context("before")?,
                &obj_pose,
            );
            let new_pose = crate::scene::pose_world(
                &new.attachment_frame(obj.rail, obj.track_pos)
                    .context("after")?,
                &obj.pose,
            );
            assert!(
                old_pose.abs_diff_eq(new_pose, 1e-5),
                "{old_pose:?} vs {new_pose:?}"
            );
            let err = new.follow(TrackPos(end)).context("exit")?.world_position
                - ideal(&s, &p, end).context("target")?;
            assert!(
                err.dot(DVec3::new(a.yaw.0.cos(), 0., -a.yaw.0.sin())).abs() < 1e-4
                    && err.y.abs() < 1e-6,
                "{err}"
            );
        }
        Ok(())
    }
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
