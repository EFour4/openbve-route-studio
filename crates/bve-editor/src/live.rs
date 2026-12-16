//! Transient, incremental viewport updates. Only release goes through the CST.
use crate::{
    asset::{AssetKey, AssetLibrary},
    scene::{pose_world, EntityKind as E, RouteScene},
    tools::{alignment, Draft},
};
use anyhow::Result;
use bve_core::{
    IntegrationOptions, RailIndex, RouteCommandKind as K, RouteDocument, RouteIndex,
    SecondaryRailSchedule, SectionIndex, TrackPos, TrackSpline,
};
use glam::{DMat4, DVec3};
use std::collections::HashMap;

pub fn integrate(index: &RouteIndex, d: &Draft) -> Result<TrackSpline> {
    let mut a = index.alignment.clone();
    let mut rails = None;
    match &d.kind {
        K::Curve(v) => {
            if let Some(c) = a
                .curves
                .iter_mut()
                .rev()
                .find(|e| e.track_pos == v.track_pos)
            {
                c.radius = v.radius;
                c.cant = v.cant;
            }
        }
        K::Height(v) => {
            if let Some(c) = a
                .heights
                .iter_mut()
                .rev()
                .find(|e| e.track_pos == v.track_pos)
            {
                c.height = v.height;
            }
        }
        K::Pitch(v) => {
            if let Some(c) = a
                .pitches
                .iter_mut()
                .rev()
                .find(|e| e.track_pos == v.track_pos)
            {
                c.permille = v.permille;
            }
        }
        K::Rail(v) => {
            let mut commands = index.rails.clone();
            for r in commands.iter_mut().filter(|r| r.origin.node == d.node) {
                r.x = v.x;
                r.y = v.y;
            }
            rails = Some(SecondaryRailSchedule::from_commands(&commands));
        }
        _ => {}
    }
    // Block integration is analytic between joints. Dense follower samples
    // are needed for final overlays only, not for the interactive solve.
    let block = index.options.block_length;
    let opts =
        IntegrationOptions::new(TrackPos::ZERO, index.extent(), block).with_block_length(block);
    let mut spline = a.integrate(opts)?;
    spline.attach_secondary_rails(rails.unwrap_or_else(|| index.secondary_rails.clone()));
    Ok(spline)
}

pub fn world(s: &TrackSpline, d: &Draft) -> Option<DMat4> {
    let primary = s.attachment_frame(RailIndex::PRIMARY, d.pos)?;
    if let K::Rail(r) = &d.kind {
        let mut frame = primary;
        frame.w_axis += primary.x_axis * r.x.0 + DVec3::Y.extend(0.) * r.y.0;
        return Some(frame);
    }
    let base = s.attachment_frame(d.rail(), d.pos).unwrap_or(primary);
    Some(pose_world(&base, &d.pose))
}

fn frame(s: &TrackSpline, rail: RailIndex, p: TrackPos, kind: E) -> Option<DMat4> {
    if !matches!(
        kind,
        E::Rail | E::Wall | E::Dike | E::Ground | E::Form | E::Roof | E::Pole | E::Crack
    ) {
        return s.attachment_frame(rail, p);
    }
    let b = s.rail_block(rail, p)?;
    let mut z = (b.end - b.start) / s.block_length().0;
    let x = DVec3::Y.cross(z).try_normalize()?;
    let mut origin = b.start;
    if kind == E::Ground {
        origin.y -= s.follow(p)?.ground_height.0;
        z.y = 0.;
    } else if kind == E::Pole {
        z = z.normalize();
    }
    let y = z.normalize().cross(x);
    Some(DMat4::from_cols(
        x.extend(0.),
        y.extend(0.),
        z.extend(0.),
        origin.extend(1.),
    ))
}

pub fn preview(
    scene: &mut RouteScene,
    doc: &RouteDocument,
    old: &Draft,
    new: &Draft,
    library: &AssetLibrary,
) -> Result<()> {
    let changing = alignment(&new.kind);
    let next = if changing {
        Some(integrate(doc.index(), new)?)
    } else {
        None
    };
    preview_spline(scene, doc, old, new, library, next)
}

pub(crate) fn preview_spline(
    scene: &mut RouteScene,
    doc: &RouteDocument,
    old: &Draft,
    new: &Draft,
    library: &AssetLibrary,
    next: Option<TrackSpline>,
) -> Result<()> {
    let delta = world(&scene.spline, old)
        .zip(world(&scene.spline, new))
        .map(|(a, b)| b * a.inverse());
    let mut updates = HashMap::new();
    let mut widths = HashMap::new();
    if let (Some(spline), K::Rail(node)) = (&next, &new.kind) {
        // Either edge may have moved, even if the attachment rail is fixed.
        let spans = doc
            .index()
            .cracks
            .iter()
            .map(|v| (v.origin.node, v.rail1, v.rail2, v.track_pos))
            .chain(
                doc.index()
                    .forms
                    .iter()
                    .map(|v| (v.origin.node, v.rail1, v.rail2, v.track_pos)),
            );
        for (id, a, b, pos) in spans.filter(|(_, a, b, _)| *a == node.rail || *b == node.rail) {
            if let Some(pair) = spline.block_spacing(a, b, pos) {
                if scene.spline.block_spacing(a, b, pos) != Some(pair) {
                    widths.insert(id, (pair, a, b));
                }
            }
        }
    }
    let start = match &new.kind {
        K::Height(h) => doc
            .index()
            .alignment
            .heights
            .iter()
            .rev()
            .find(|e| e.track_pos < h.track_pos)
            .map_or(0., |e| e.track_pos.0),
        _ => new.pos.0 - 2. * scene.block_length,
    };
    for e in &mut scene.entities {
        let dx = if let Some(next) = &next {
            if e.track_pos < start {
                continue;
            }
            let rail = RailIndex(e.rail);
            let p = TrackPos(e.track_pos);
            let (Some(a), Some(b)) = (
                frame(&scene.spline, rail, p, e.kind),
                frame(next, rail, p, e.kind),
            ) else {
                continue;
            };
            let width = e.provenance.node.and_then(|id| widths.get(&id));
            if a == b && width.is_none() && !matches!(e.kind, E::Rail | E::Dike | E::Wall) {
                continue;
            }
            b * a.inverse()
        } else {
            if e.provenance.node != Some(new.node) {
                continue;
            }
            let Some(dx) = delta else { continue };
            e.track_pos = new.pos.0;
            dx
        };
        for part in &mut e.procedural {
            part.world = dx * part.world;
            if e.kind == E::Rail {
                if let Some(block) = next
                    .as_ref()
                    .and_then(|s| s.rail_block(RailIndex(e.rail), TrackPos(e.track_pos)))
                {
                    part.world.x_axis = block.basis.x_axis.extend(0.);
                    part.world.y_axis = block.basis.y_axis.extend(0.);
                }
            }
        }
        if let (Some(next), Some((pair, a, b))) =
            (&next, e.provenance.node.and_then(|n| widths.get(&n)))
        {
            if let Some(asset) = e.asset.as_mut() {
                if let Some(key) = asset.key.clone().filter(AssetKey::is_span) {
                    std::sync::Arc::make_mut(asset).key = Some(key.span(*pair));
                }
            }
            if e.kind == E::Crack {
                if let (Some(part), Some(left), Some(right)) = (
                    e.procedural.first_mut(),
                    next.rail_block(*a, TrackPos(e.track_pos)),
                    next.rail_block(*b, TrackPos(e.track_pos)),
                ) {
                    let across = right.start - left.start;
                    let along = (left.end - left.start + right.end - right.start) * 0.5;
                    part.world.x_axis = (across * pair[0].0.signum()).extend(0.);
                    part.world.z_axis = along.extend(0.);
                    part.world.w_axis =
                        ((left.start + right.start + along) * 0.5 - DVec3::Y * 0.25).extend(1.);
                }
            }
        }
        e.fallback_bounds = crate::geom::Aabb::from_center_half(
            dx.transform_point3(e.fallback_bounds.center()),
            DVec3::splat(0.5),
        );
        for part in &e.procedural {
            e.fallback_bounds = e
                .fallback_bounds
                .union(crate::procedural::procedural_bounds(part.mesh).transformed(part.world));
        }
        e.bounds = e.fallback_bounds;
        updates.insert(e.id, dx);
    }
    for p in &mut scene.placements {
        if let Some(dx) = updates.get(&p.entity) {
            p.world = *dx * p.world;
            let e = &mut scene.entities[p.entity];
            if let Some(spline) = next
                .as_ref()
                .filter(|_| matches!(e.kind, E::Rail | E::Dike | E::Wall))
            {
                let shape = crate::bend::Bend::new(
                    spline,
                    RailIndex(e.rail),
                    e.track_pos,
                    scene.block_length,
                    p.world,
                );
                p.asset = p.asset.clone().curved(shape);
                if let Some(asset) = &mut e.asset {
                    std::sync::Arc::make_mut(asset).key = Some(p.asset.clone());
                }
            }
            if p.asset.is_span() {
                if let Some((pair, _, _)) = e.provenance.node.and_then(|n| widths.get(&n)) {
                    p.asset = p.asset.clone().span(*pair);
                }
            }
            if let Some(asset) = library.get(&p.asset) {
                e.bounds = e.bounds.union(asset.local_bounds().transformed(p.world));
            }
        }
    }
    if let Some(spline) = next {
        scene.track_polyline = spline.samples().iter().map(|s| s.world_position).collect();
        scene.spline = spline;
    }
    Ok(())
}

pub fn aspect(
    scene: &mut RouteScene,
    index: &RouteIndex,
    target: SectionIndex,
    value: u32,
) -> Vec<AssetKey> {
    let nodes: std::collections::HashSet<_> = index
        .sigfs
        .iter()
        .filter(|s| s.resolved_section(&index.sections) == Some(target))
        .map(|s| s.origin.node)
        .collect();
    let mut keys = vec![];
    for p in &mut scene.placements {
        let e = &mut scene.entities[p.entity];
        if e.kind != E::SigF || !e.provenance.node.is_some_and(|n| nodes.contains(&n)) {
            continue;
        }
        p.asset = p.asset.clone().aspect(value);
        if let Some(a) = &mut e.asset {
            std::sync::Arc::make_mut(a).key = Some(p.asset.clone());
        }
        if !keys.contains(&p.asset) {
            keys.push(p.asset.clone());
        }
    }
    keys
}

pub fn links(
    scene: &mut RouteScene,
    doc: &RouteDocument,
    selected: Option<&Draft>,
    colors: bool,
    signals: bool,
) {
    let s = &scene.spline;
    let sections = &doc.index().sections;
    let frame = |p| s.attachment_frame(RailIndex::PRIMARY, p);
    let gate = |i: SectionIndex| {
        Some(frame(sections.get(i.0)?.track_pos)?.transform_point3(DVec3::Y * 5.55))
    };
    let lines = &mut scene.overlays;
    if signals {
        for v in &doc.index().sigfs {
            if let (Some(a), Some(b)) = (
                frame(v.track_pos),
                v.resolved_section(sections).and_then(gate),
            ) {
                lines.push((
                    [pose_world(&a, &v.pose).transform_point3(DVec3::Y * 3.35), b],
                    [1., 0.64, 0.06, 1.],
                ));
            }
        }
        if let Some(d) = selected.filter(|d| matches!(d.kind, K::Beacon(_))) {
            if let (Some(a), Some(b)) = (world(s, d), d.target(doc).and_then(gate)) {
                lines.push((
                    [a.w_axis.truncate() + DVec3::Y * 0.2, b],
                    [1., 0.15, 0.8, 1.],
                ));
            }
        }
    }
    if !colors {
        return;
    }
    let palette = [
        [0.05, 0.85, 1., 1.],
        [1., 0.45, 0.05, 1.],
        [0.35, 1., 0.12, 1.],
        [0.85, 0.2, 1., 1.],
    ];
    for section in sections {
        let i = section.block_index.0;
        let tint = palette[i % palette.len()];
        if let Some(a) = frame(section.track_pos) {
            for j in -4..=4 {
                let mut c = tint;
                c[3] = if j == 0 { 1. } else { 0.25 };
                let corners = [(-6., 0.), (-6., 5.65), (6., 5.65), (6., 0.)]
                    .map(|(x, y)| a.transform_point3(DVec3::new(x, y, f64::from(j) * 0.035)));
                for w in corners.windows(2) {
                    lines.push(([w[0], w[1]], c));
                }
            }
        }
        let mut p = section.track_pos.0;
        let end = sections.get(i + 1).map_or(scene.extent, |v| v.track_pos.0);
        while p < end {
            let q = (p + 5.).min(end);
            if let (Some(a), Some(b)) = (frame(TrackPos(p)), frame(TrackPos(q))) {
                for x in [-0.65, 0.65] {
                    let local = DVec3::new(x, 0.19, 0.);
                    lines.push(([a.transform_point3(local), b.transform_point3(local)], tint));
                }
            }
            p = q;
        }
    }
}
