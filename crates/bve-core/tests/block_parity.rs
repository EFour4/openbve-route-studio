//! Independent reference parity tests for the official openBVE block-grid
//! integrator (`IntegrationMode::OpenBveBlock`, the default).
//!
//! The reference implementation in this file re-derives the geometry from the
//! published official sources:
//!
//! * `CsvRwRouteParser.ApplyRouteData.cs` — block boundary update, world
//!   direction from `(Direction.X, pitch, Direction.Y)`, cant post-processing.
//! * `OpenBveApi/Routes/Track.TrackFollower.cs` — `UpdateAbsolute` within-block
//!   closed form, constant block pitch and zero-tangent cant Hermite.
//!
//! It deliberately shares no code with `bve_core::track` (no production helper
//! is called for an expected value); only the public `follow()` API is queried.

mod support;

use bve_core::alignment::IntegrationMode;
use bve_core::{
    CantBehavior, CantMm, CoreError, CurveEvent, CurveRadius, HeightEvent, IntegrationOptions,
    Meters, PitchEvent, PitchPermille, RouteDocument, TrackAlignment, TrackFollower, TrackPos,
    TrackSpline,
};
use glam::DVec3;
use support::{assert_close, require, TestResult};

// ---------------------------------------------------------------------------
// Independent reference implementation of the official block math
// ---------------------------------------------------------------------------

/// Official `Track.Curve` cant conversion: unsigned behaviour takes `|cant|`
/// and applies the curve direction; signed behaviour keeps the authored sign
/// and applies the curve direction only when the radius is non-zero.
fn reference_cant(radius: f64, cant_mm: f64, behavior: CantBehavior) -> f64 {
    let mut cant = cant_mm / 1000.0;
    match behavior {
        CantBehavior::Signed => {
            if radius != 0.0 {
                cant *= radius.signum();
            }
        }
        CantBehavior::Unsigned => {
            cant = cant.abs() * radius.signum();
        }
    }
    cant
}

/// Horizontal rotation used by the official code.
///
/// `Vector2.Rotate(cos(-a), sin(-a))` (`ApplyRouteData`) and
/// `Vector3.Rotate(Vector3.Down, a)` (`TrackFollower`, where openBVE's
/// `Vector3.Down` is `(0, 1, 0)`) both act on `(X, Z)` as
/// `(cos(a) * x + sin(a) * z, -sin(a) * x + cos(a) * z)`.
fn rotate_down(x: f64, z: f64, angle: f64) -> (f64, f64) {
    let cos_negative = (-angle).cos();
    let sin_negative = (-angle).sin();
    (
        cos_negative * x - sin_negative * z,
        sin_negative * x + cos_negative * z,
    )
}

#[derive(Clone, Copy, Debug)]
struct RefBlock {
    position: DVec3,
    yaw: f64,
    pitch: f64,
    radius: f64,
    cant: f64,
    world_direction: DVec3,
    world_side: DVec3,
    world_up: DVec3,
}

#[derive(Clone, Copy, Debug)]
struct RefFollower {
    position: DVec3,
    direction: DVec3,
    side: DVec3,
    up: DVec3,
    yaw: f64,
    pitch: f64,
    radius: f64,
    cant: f64,
}

struct RefTrack {
    block_length: f64,
    blocks: Vec<RefBlock>,
}

impl RefTrack {
    fn new(
        curves: &[(f64, f64, f64)],
        pitches: &[(f64, f64)],
        end: f64,
        block_length: f64,
        behavior: CantBehavior,
    ) -> Self {
        let block_count = (end / block_length).floor() as usize + 2;

        // Assign authored commands to blocks in ascending order; a later
        // command in the same block overwrites the earlier one (last wins).
        let mut radius_override: Vec<Option<f64>> = vec![None; block_count];
        let mut cant_override: Vec<Option<f64>> = vec![None; block_count];
        let mut pitch_override: Vec<Option<f64>> = vec![None; block_count];
        for &(position, radius, cant_mm) in curves {
            let block = ((position / block_length) + 0.001).floor();
            if (0.0..block_count as f64).contains(&block) {
                radius_override[block as usize] = Some(radius);
                cant_override[block as usize] = Some(reference_cant(radius, cant_mm, behavior));
            }
        }
        for &(position, permille) in pitches {
            let block = ((position / block_length) + 0.001).floor();
            if (0.0..block_count as f64).contains(&block) {
                pitch_override[block as usize] = Some(permille / 1000.0);
            }
        }

        // Blocks inherit the prior block's state when they are created.
        let mut states: Vec<(f64, f64, f64)> = Vec::with_capacity(block_count);
        let mut radius = 0.0_f64;
        let mut cant = 0.0_f64;
        let mut pitch = 0.0_f64;
        for index in 0..block_count {
            if let Some(value) = radius_override[index] {
                radius = value;
            }
            if let Some(value) = cant_override[index] {
                cant = value;
            }
            if let Some(value) = pitch_override[index] {
                pitch = value;
            }
            states.push((radius, cant, pitch));
        }

        // "convert block-based cant into point-based cant": reverse walk over
        // the block array, reading the still-unprocessed previous block.
        for index in (1..block_count).rev() {
            let previous = states[index - 1].1;
            let current = states[index].1;
            if current == 0.0 {
                states[index].1 = previous;
            } else if previous != 0.0 {
                if previous.signum() == current.signum() {
                    if previous.abs() > current.abs() {
                        states[index].1 = previous;
                    }
                } else {
                    states[index].1 = 0.5 * (current + previous);
                }
            }
        }

        // `ApplyRouteData` block loop.
        let mut position = DVec3::ZERO;
        let mut direction = [0.0_f64, 1.0_f64];
        let mut yaw = 0.0_f64;
        let mut blocks = Vec::with_capacity(block_count);
        for &(radius, cant, pitch) in &states {
            // ApplyRouteData: Direction.Normalize() at the top of each block.
            let norm = (direction[0] * direction[0] + direction[1] * direction[1]).sqrt();
            direction[0] /= norm;
            direction[1] /= norm;
            // Vector3.GetVector3(Direction, Pitch).
            let scale = 1.0
                / (direction[0] * direction[0] + direction[1] * direction[1] + pitch * pitch)
                    .sqrt();
            let world_direction =
                DVec3::new(scale * direction[0], scale * pitch, scale * direction[1]);
            let world_side = DVec3::new(direction[1], 0.0, -direction[0]);
            let world_up = world_direction.cross(world_side);
            blocks.push(RefBlock {
                position,
                yaw,
                pitch,
                radius,
                cant,
                world_direction,
                world_side,
                world_up,
            });

            let (a, c, h) = if radius != 0.0 && pitch != 0.0 {
                let s = block_length / (1.0 + pitch * pitch).sqrt();
                let b = s / radius.abs();
                (
                    0.5 * radius.signum() * b,
                    (2.0 * radius * radius * (1.0 - b.cos())).sqrt(),
                    s * pitch,
                )
            } else if radius != 0.0 {
                let b = block_length / radius.abs();
                (
                    0.5 * radius.signum() * b,
                    (2.0 * radius * radius * (1.0 - b.cos())).sqrt(),
                    0.0,
                )
            } else if pitch != 0.0 {
                let c = block_length / (1.0 + pitch * pitch).sqrt();
                (0.0, c, c * pitch)
            } else {
                (0.0, block_length, 0.0)
            };

            // Direction.Rotate(cos(-a), sin(-a)) before the position update.
            let (mid_x, mid_z) = rotate_down(direction[0], direction[1], a);
            position.x += mid_x * c;
            position.y += h;
            position.z += mid_z * c;
            // ...and once more afterwards when a curve is present.
            if a != 0.0 {
                let (end_x, end_z) = rotate_down(mid_x, mid_z, a);
                direction = [end_x, end_z];
                yaw += 2.0 * a;
            }
        }

        Self {
            block_length,
            blocks,
        }
    }

    /// Official `TrackFollower.UpdateAbsolute` evaluation.
    fn at(&self, position: f64) -> RefFollower {
        let length = self.block_length;
        let last = self.blocks.len().saturating_sub(1);
        let ratio = (position / length).floor();
        let mut index = if !ratio.is_finite() || ratio <= 0.0 {
            0
        } else if ratio >= last as f64 {
            last
        } else {
            ratio as usize
        };
        // Same comparison as `newTrackPosition >= Element.StartingTrackPosition`.
        while index < last && (index + 1) as f64 * length <= position {
            index += 1;
        }
        while index > 0 && index as f64 * length > position {
            index -= 1;
        }

        let block = self.blocks[index];
        let db = position - index as f64 * length;
        if db == 0.0 {
            return RefFollower {
                position: block.position,
                direction: block.world_direction,
                side: block.world_side,
                up: block.world_up,
                yaw: block.yaw,
                pitch: block.pitch,
                radius: block.radius,
                cant: block.cant,
            };
        }

        let mut yaw = block.yaw;
        let (position_out, direction, side) = if block.radius != 0.0 {
            // TrackFollower.UpdateAbsolute "curve" branch; p is derived from
            // the stored world direction exactly like the official code.
            let r = block.radius;
            let world_direction = block.world_direction;
            let p = world_direction.y
                / (world_direction.x * world_direction.x + world_direction.z * world_direction.z)
                    .sqrt();
            let s = db / (1.0 + p * p).sqrt();
            let h = s * p;
            let b = s / r.abs();
            let f = 2.0 * r * r * (1.0 - b.cos());
            let c = db.signum() * if f >= 0.0 { f.sqrt() } else { 0.0 };
            let a = 0.5 * r.signum() * b;

            let horizontal = (world_direction.x * world_direction.x
                + world_direction.z * world_direction.z)
                .sqrt();
            let (d_x, d_z) = (
                world_direction.x / horizontal,
                world_direction.z / horizontal,
            );
            // D.Rotate(Vector3.Down, a) before and after the chord offset.
            let (mid_x, mid_z) = rotate_down(d_x, d_z, a);
            let pos = DVec3::new(
                block.position.x + c * mid_x,
                block.position.y + h,
                block.position.z + c * mid_z,
            );
            let (end_x, end_z) = rotate_down(mid_x, mid_z, a);
            let world_dir = DVec3::new(end_x, p, end_z);
            let direction = world_dir / world_dir.length();
            // WorldSide.Rotate(Vector3.Down, 2 * a).
            let world_side = block.world_side;
            let (side_x, side_z) = rotate_down(world_side.x, world_side.z, 2.0 * a);
            let side = DVec3::new(side_x, world_side.y, side_z);
            yaw = block.yaw + r.signum() * b;
            (pos, direction, side)
        } else {
            // Straight (possibly pitched) block: constant world direction.
            (
                block.position + db * block.world_direction,
                block.world_direction,
                block.world_side,
            )
        };
        let up = direction.cross(side);

        // Zero-tangent cubic Hermite between the post-processed block cants.
        let cant = if let Some(next) = self.blocks.get(index + 1) {
            let width = (index + 1) as f64 * length - index as f64 * length;
            let t = (db / width).clamp(0.0, 1.0);
            let t2 = t * t;
            let t3 = t2 * t;
            (2.0 * t3 - 3.0 * t2 + 1.0) * block.cant + (-2.0 * t3 + 3.0 * t2) * next.cant
        } else {
            block.cant
        };

        RefFollower {
            position: position_out,
            direction,
            side,
            up,
            yaw,
            pitch: block.pitch,
            radius: block.radius,
            cant,
        }
    }
}

/// Milestone 1 linear `Track.Height` reference (last authored knot wins).
fn reference_height(heights: &[(f64, f64)], position: f64) -> f64 {
    let mut pairs = heights.to_vec();
    pairs.sort_by(|left, right| left.0.total_cmp(&right.0));
    pairs.dedup_by(|later, earlier| {
        if later.0 == earlier.0 {
            earlier.1 = later.1;
            true
        } else {
            false
        }
    });
    if pairs.is_empty() {
        return 0.0;
    }
    if pairs[0].0 > 0.0 {
        pairs.insert(0, (0.0, 0.0));
    }
    let first = pairs[0];
    if position <= first.0 {
        return first.1;
    }
    for window in pairs.windows(2) {
        if position <= window[1].0 {
            let span = window[1].0 - window[0].0;
            if span <= 0.0 {
                return window[1].1;
            }
            return window[0].1 + (window[1].1 - window[0].1) * (position - window[0].0) / span;
        }
    }
    pairs.last().map_or(0.0, |pair| pair.1)
}

// ---------------------------------------------------------------------------
// Test fixtures and parity measurement helpers
// ---------------------------------------------------------------------------

#[derive(Default, Debug)]
struct ParityReport {
    queries: usize,
    max_position_error: f64,
    max_lateral_error: f64,
    max_vertical_error: f64,
    max_longitudinal_error: f64,
    max_yaw_error: f64,
    max_pitch_error: f64,
    max_cant_error: f64,
    max_direction_error: f64,
    radius_mismatches: usize,
}

fn measure_parity(
    spline: &TrackSpline,
    reference: &RefTrack,
    queries: &[f64],
) -> TestResult<ParityReport> {
    let mut report = ParityReport::default();
    for &x in queries {
        let actual = require(spline.follow(TrackPos(x)), "follower at parity query")?;
        let expected = reference.at(x);
        let delta = actual.world_position - expected.position;
        report.queries += 1;
        report.max_position_error = report.max_position_error.max(delta.length());
        report.max_lateral_error = report.max_lateral_error.max(delta.dot(expected.side).abs());
        report.max_vertical_error = report.max_vertical_error.max(delta.dot(expected.up).abs());
        report.max_longitudinal_error = report
            .max_longitudinal_error
            .max(delta.dot(expected.direction).abs());
        report.max_yaw_error = report
            .max_yaw_error
            .max((actual.yaw.0 - expected.yaw).abs());
        report.max_pitch_error = report
            .max_pitch_error
            .max((actual.slope - expected.pitch).abs());
        report.max_cant_error = report
            .max_cant_error
            .max((actual.cant.0 - expected.cant).abs());
        report.max_direction_error = report
            .max_direction_error
            .max((actual.direction - expected.direction).length());
        if actual.radius.0 != expected.radius {
            report.radius_mismatches += 1;
        }
    }
    Ok(report)
}

fn assert_parity(report: &ParityReport, label: &str) {
    assert!(report.queries > 0, "{label}: no parity queries");
    // Lateral/vertical drift must be negligible. The along-track (longitudinal)
    // component is allowed a slightly looser bound: the literal official
    // `sqrt(2 r^2 (1 - cos b))` chord suffers cancellation for a 0.001 m
    // offset inside a large-radius block, so the independent reference itself
    // is off the true arc by ~1e-7 m there. The production half-angle chord is
    // algebraically identical but numerically stable, hence the residual is
    // along the track, never sideways or vertical.
    assert!(
        report.max_position_error <= 5.0e-7,
        "{label}: max position error {} m",
        report.max_position_error
    );
    assert!(
        report.max_lateral_error <= 1.0e-7,
        "{label}: max lateral error {} m",
        report.max_lateral_error
    );
    assert!(
        report.max_vertical_error <= 1.0e-7,
        "{label}: max vertical error {} m",
        report.max_vertical_error
    );
    assert!(
        report.max_longitudinal_error <= 5.0e-7,
        "{label}: max longitudinal error {} m",
        report.max_longitudinal_error
    );
    assert!(
        report.max_yaw_error <= 1.0e-9,
        "{label}: max yaw error {} rad",
        report.max_yaw_error
    );
    assert!(
        report.max_pitch_error <= 1.0e-12,
        "{label}: max pitch error {}",
        report.max_pitch_error
    );
    assert!(
        report.max_cant_error <= 1.0e-12,
        "{label}: max cant error {} m",
        report.max_cant_error
    );
    assert!(
        report.max_direction_error <= 1.0e-9,
        "{label}: max direction error {}",
        report.max_direction_error
    );
    assert_eq!(report.radius_mismatches, 0, "{label}: radius mismatches");
}

fn print_parity(label: &str, report: &ParityReport) {
    eprintln!(
        "{label} ({} queries): position={:.3e} m lateral={:.3e} m vertical={:.3e} m longitudinal={:.3e} m yaw={:.3e} rad pitch={:.3e} cant={:.3e} m direction={:.3e}",
        report.queries,
        report.max_position_error,
        report.max_lateral_error,
        report.max_vertical_error,
        report.max_longitudinal_error,
        report.max_yaw_error,
        report.max_pitch_error,
        report.max_cant_error,
        report.max_direction_error
    );
}

fn alignment_with(
    curves: &[(f64, f64, f64)],
    pitches: &[(f64, f64)],
    heights: &[(f64, f64)],
) -> TrackAlignment {
    TrackAlignment {
        curves: curves
            .iter()
            .map(|&(track_pos, radius, cant)| CurveEvent {
                track_pos: TrackPos(track_pos),
                radius: CurveRadius(radius),
                cant: CantMm(cant),
            })
            .collect(),
        pitches: pitches
            .iter()
            .map(|&(track_pos, permille)| PitchEvent {
                track_pos: TrackPos(track_pos),
                permille: PitchPermille(permille),
            })
            .collect(),
        heights: heights
            .iter()
            .map(|&(track_pos, height)| HeightEvent {
                track_pos: TrackPos(track_pos),
                height: Meters(height),
            })
            .collect(),
        cant_behavior: CantBehavior::Unsigned,
        gauge: Meters(1.435),
    }
}

fn single_curve_at(position: f64, radius: f64, cant_mm: f64) -> TrackAlignment {
    alignment_with(&[(position, radius, cant_mm)], &[], &[])
}

fn follow(spline: &TrackSpline, position: f64) -> TestResult<TrackFollower> {
    require(
        spline.follow(TrackPos(position)),
        "follower should exist inside the integrated range",
    )
}

/// A long route with non-block-aligned commands, curves, pitch, cant inversions,
/// duplicate same-block commands and areas where state is inherited.
struct LongRoute {
    curves: Vec<(f64, f64, f64)>,
    pitches: Vec<(f64, f64)>,
    heights: Vec<(f64, f64)>,
}

impl LongRoute {
    fn new() -> Self {
        Self {
            curves: vec![
                (0.0, 1200.0, 40.0),
                (137.4, -700.0, 60.0),
                (568.9, 0.0, 0.0),
                (1024.37, 450.0, 110.0),
                (1500.25, -800.0, 50.0),
                (1799.13, -300.0, 80.0),
                (2345.678, 0.0, 0.0),
                (3100.2, 800.0, 55.0),
                (4000.0, -1200.0, 45.0),
                (4000.0, -900.0, 70.0),
                (5123.456, 0.0, 0.0),
                (7400.11, 350.0, 120.0),
                (9800.9, -500.0, 75.0),
                (12345.678, 0.0, 0.0),
                (20000.3, 900.0, 60.0),
                (27500.7, -650.0, 90.0),
                (33000.0, 0.0, 0.0),
                (40000.25, 1500.0, 35.0),
                (45000.75, -400.0, 100.0),
                (48000.0, 0.0, 0.0),
            ],
            pitches: vec![
                (0.0, 0.0),
                (250.5, 6.0),
                (1200.3, 12.0),
                (3000.0, 0.0),
                (4500.6, -8.0),
                (8000.0, -3.0),
                (15000.3, 9.0),
                (22000.0, 0.0),
                (30000.0, -5.0),
                (38000.5, 5.0),
                (45000.0, 0.0),
            ],
            heights: vec![(0.0, 0.0), (1000.5, 3.5), (25000.0, 8.0), (50000.0, 2.0)],
        }
    }

    fn alignment(&self) -> TrackAlignment {
        alignment_with(&self.curves, &self.pitches, &self.heights)
    }

    fn reference(&self, end: f64, block_length: f64) -> RefTrack {
        RefTrack::new(
            &self.curves,
            &self.pitches,
            end,
            block_length,
            CantBehavior::Unsigned,
        )
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn fifty_kilometres_matches_independent_openbve_block_reference() -> TestResult {
    const END: f64 = 50_000.0;
    const BLOCK_LENGTH: f64 = 25.0;
    let route = LongRoute::new();
    let alignment = route.alignment();
    let spline = alignment.integrate(IntegrationOptions::new(
        TrackPos(0.0),
        TrackPos(END),
        Meters(1.0),
    ))?;
    assert_eq!(spline.mode(), IntegrationMode::OpenBveBlock);
    assert_eq!(spline.block_length(), Meters(BLOCK_LENGTH));
    // One-metre grid plus the non-integer 1000.5 m height knot.
    assert_eq!(spline.sample_count(), 50_002);
    let reference = route.reference(END, BLOCK_LENGTH);

    // Block boundaries, offsets inside each block (including the 0.001 and
    // near-boundary positions) and a one-metre sweep over the whole route.
    let mut queries: Vec<f64> = Vec::new();
    for block in 0..=2000_u32 {
        let base = f64::from(block) * BLOCK_LENGTH;
        for offset in [0.0_f64, 0.001, 6.25, 12.5, 18.75, 24.999] {
            let x = base + offset;
            if x <= END {
                queries.push(x);
            }
        }
    }
    let mut sweep = 0.0_f64;
    while sweep <= END {
        queries.push(sweep);
        sweep += 1.0;
    }

    let report = measure_parity(&spline, &reference, &queries)?;
    print_parity("50 km default block parity", &report);
    assert_parity(&report, "50 km default block parity");

    // Block boundaries are the authoritative official positions, so check them
    // separately: the general sweep also contains 0.001 m offsets where the
    // literal reference `sqrt(2 r^2 (1 - cos b))` chord loses precision.
    let boundary_queries: Vec<f64> = (0..=2000_u32)
        .map(|block| f64::from(block) * BLOCK_LENGTH)
        .collect();
    let boundary_report = measure_parity(&spline, &reference, &boundary_queries)?;
    print_parity("50 km block-boundary parity", &boundary_report);
    assert_parity(&boundary_report, "50 km block-boundary parity");
    assert!(
        boundary_report.max_position_error <= 1.0e-7,
        "50 km block-boundary position error {} m",
        boundary_report.max_position_error
    );

    // `Track.Height` stays the Milestone 1 linear profile in block mode.
    let mut max_height_error = 0.0_f64;
    for &x in &queries {
        let actual = follow(&spline, x)?;
        let expected = reference_height(&route.heights, x);
        max_height_error = max_height_error.max((actual.ground_height.0 - expected).abs());
    }
    eprintln!("50 km linear height max error: {max_height_error:.3e} m");
    assert!(
        max_height_error <= 1.0e-12,
        "50 km linear height max error {max_height_error} m"
    );
    Ok(())
}

#[test]
fn block_mode_sampling_includes_block_boundaries_and_respects_step_limit() -> TestResult {
    let curves = [(0.0, 800.0, 50.0), (47.0, -400.0, 80.0)];
    let pitches = [(0.0, 0.0), (63.0, 12.0)];
    let heights = [(0.0, 1.0), (130.0, 2.5)];
    let alignment = alignment_with(&curves, &pitches, &heights);
    let reference = RefTrack::new(&curves, &pitches, 250.0, 25.0, CantBehavior::Unsigned);

    // Step 7 does not divide the 25 m block length.
    let spline = alignment.integrate(IntegrationOptions::new(
        TrackPos(0.0),
        TrackPos(250.0),
        Meters(7.0),
    ))?;
    let positions: Vec<f64> = spline
        .samples()
        .iter()
        .map(|sample| sample.track_pos.0)
        .collect();
    assert_eq!(positions.first().copied(), Some(0.0));
    assert_eq!(positions.last().copied(), Some(250.0));
    for boundary in (25..=250).step_by(25) {
        let boundary = boundary as f64;
        assert!(
            positions
                .iter()
                .any(|position| (position - boundary).abs() <= 1.0e-12),
            "sampling missed block boundary {boundary}: {positions:?}"
        );
    }
    for pair in positions.windows(2) {
        let spacing = pair[1] - pair[0];
        assert!(
            spacing > 0.0 && spacing <= 7.0 + 1.0e-12,
            "invalid sample spacing {spacing} in {positions:?}"
        );
    }
    let report = measure_parity(&spline, &reference, &positions)?;
    print_parity("sampling-grid parity", &report);
    assert_parity(&report, "sampling-grid parity");

    // Arbitrary positions, including 0.001 offsets and exact boundaries, must
    // match the reference even when they are not sample points.
    let probes = [
        0.001_f64, 12.345, 24.999, 25.0, 25.001, 47.0, 49.999, 50.0, 63.0, 73.2, 99.999, 123.456,
        249.999,
    ];
    let probe_report = measure_parity(&spline, &reference, &probes)?;
    print_parity("arbitrary-position parity", &probe_report);
    assert_parity(&probe_report, "arbitrary-position parity");

    // A step larger than the block length must still include every boundary.
    let coarse = alignment.integrate(IntegrationOptions::new(
        TrackPos(0.0),
        TrackPos(250.0),
        Meters(100.0),
    ))?;
    let coarse_positions: Vec<f64> = coarse
        .samples()
        .iter()
        .map(|sample| sample.track_pos.0)
        .collect();
    // The 130 m height knot is also a breakpoint; everything else is a block
    // boundary (multiples of 25 m).
    let expected_coarse: Vec<f64> = vec![
        0.0, 25.0, 50.0, 75.0, 100.0, 125.0, 130.0, 150.0, 175.0, 200.0, 225.0, 250.0,
    ];
    assert_eq!(coarse_positions, expected_coarse);
    for pair in coarse_positions.windows(2) {
        assert!(pair[1] - pair[0] <= 100.0 + 1.0e-12);
    }
    let coarse_report = measure_parity(&coarse, &reference, &coarse_positions)?;
    print_parity("coarse-step parity", &coarse_report);
    assert_parity(&coarse_report, "coarse-step parity");

    // A coarse range starting mid-block breaks at the boundaries and at `end`.
    let mid_block = alignment.integrate(IntegrationOptions::new(
        TrackPos(10.0),
        TrackPos(120.0),
        Meters(100.0),
    ))?;
    let mid_positions: Vec<f64> = mid_block
        .samples()
        .iter()
        .map(|sample| sample.track_pos.0)
        .collect();
    assert_eq!(mid_positions, vec![10.0, 25.0, 50.0, 75.0, 100.0, 120.0]);
    Ok(())
}

#[test]
fn block_pitch_is_constant_and_cant_uses_zero_tangent_hermite() -> TestResult {
    let curves = [(0.0, 1000.0, 100.0), (50.0, 1000.0, 300.0)];
    let pitches = [(0.0, 0.0), (50.0, 10.0)];
    let heights = [(0.0, 1.0), (50.0, 4.0)];
    let alignment = alignment_with(&curves, &pitches, &heights);
    let spline = alignment.integrate_to(TrackPos(100.0))?;
    let reference = RefTrack::new(&curves, &pitches, 100.0, 25.0, CantBehavior::Unsigned);

    // Pitch is a block constant: 0 until block 2 (50 m), then 10 per-mille.
    let at_25 = follow(&spline, 25.0)?;
    let at_49_999 = follow(&spline, 49.999)?;
    let at_50 = follow(&spline, 50.0)?;
    let at_60 = follow(&spline, 60.0)?;
    let at_74_999 = follow(&spline, 74.999)?;
    let at_75 = follow(&spline, 75.0)?;
    assert_eq!(at_25.pitch_permille, PitchPermille(0.0));
    assert_eq!(at_49_999.pitch_permille, PitchPermille(0.0));
    assert_eq!(at_50.pitch_permille, PitchPermille(10.0));
    assert_eq!(at_60.pitch_permille, PitchPermille(10.0));
    assert_eq!(at_74_999.pitch_permille, PitchPermille(10.0));
    assert_eq!(at_75.pitch_permille, PitchPermille(10.0));
    assert_eq!(at_25.slope, 0.0);
    assert_eq!(at_50.slope, 0.01);

    // No pitch before 50 m; then the pitched block rises by the official h.
    assert_eq!(at_50.world_position.y, 0.0);
    let block_rise = (25.0_f64 / (1.0 + 0.01_f64 * 0.01).sqrt()) * 0.01;
    let at_60_expected = (10.0_f64 / (1.0 + 0.01_f64 * 0.01).sqrt()) * 0.01;
    assert_close(
        at_60.world_position.y,
        at_60_expected,
        1.0e-15,
        "rise at 60",
    );
    let at_100 = follow(&spline, 100.0)?;
    assert_close(
        at_100.world_position.y,
        2.0 * block_rise,
        1.0e-15,
        "rise at 100",
    );

    // Cant is post-processed per block, then interpolated with smoothstep
    // inside the block. Here block 0 = block 1 = 0.1 and block 2+ = 0.3.
    assert_close(at_25.cant.0, 0.1, 1.0e-15, "cant at 25");
    let at_37_5 = follow(&spline, 37.5)?;
    assert_close(at_37_5.cant.0, 0.2, 1.0e-15, "cant at 37.5");
    assert_close(at_49_999.cant.0, 0.3, 1.0e-9, "cant at 49.999");
    assert_close(at_50.cant.0, 0.3, 1.0e-15, "cant at 50");
    let at_62_5 = follow(&spline, 62.5)?;
    assert_close(at_62_5.cant.0, 0.3, 1.0e-15, "cant at 62.5");

    // Ground height is the Milestone 1 linear profile.
    assert_eq!(at_25.ground_height, Meters(2.5));
    assert_eq!(at_50.ground_height, Meters(4.0));
    assert_eq!(at_75.ground_height, Meters(4.0));
    assert_eq!(follow(&spline, 0.0)?.ground_height, Meters(1.0));

    // Arc radius and yaw follow the same block grid.
    assert_eq!(at_50.radius, CurveRadius(1000.0));
    assert_eq!(at_50.curvature, 0.001);
    assert_close(at_50.yaw.0, 0.05, 1.0e-12, "yaw at 50");
    assert_close(
        at_100.yaw.0,
        0.05 + 50.0 / (1000.0 * (1.0 + 0.0001_f64).sqrt()),
        1.0e-12,
        "yaw at 100",
    );

    let probes: Vec<f64> = (0..=400).map(|step| f64::from(step) * 0.25).collect();
    let report = measure_parity(&spline, &reference, &probes)?;
    print_parity("focused block semantics parity", &report);
    assert_parity(&report, "focused block semantics parity");
    Ok(())
}

#[test]
fn command_positions_snap_with_the_official_one_thousandth_tolerance() -> TestResult {
    // Block length 25: the snap window is 0.001 * 25 = 25 mm before a boundary.
    let snapped = [24.98_f64, 24.9875, 25.0];
    let not_snapped = [24.9625_f64, 24.97];
    for &position in &snapped {
        let spline = single_curve_at(position, 500.0, 100.0).integrate_to(TrackPos(50.0))?;
        let before = follow(&spline, 24.999)?;
        assert_eq!(before.radius, CurveRadius(0.0), "event at {position}");
        assert_eq!(before.yaw.0, 0.0, "event at {position}");
        let at_25 = follow(&spline, 25.0)?;
        assert_eq!(at_25.radius, CurveRadius(500.0));
        assert_eq!(at_25.yaw.0, 0.0, "snapped event starts at block 1");
        let at_50 = follow(&spline, 50.0)?;
        assert_close(at_50.yaw.0, 25.0 / 500.0, 1.0e-12, "snapped yaw at 50");
    }
    for &position in &not_snapped {
        let spline = single_curve_at(position, 500.0, 100.0).integrate_to(TrackPos(50.0))?;
        let before = follow(&spline, 24.999)?;
        assert_eq!(before.radius, CurveRadius(500.0), "event at {position}");
        assert_close(
            before.yaw.0,
            24.999 / 500.0,
            1.0e-12,
            "event should already apply at 24.999",
        );
        let at_25 = follow(&spline, 25.0)?;
        assert_close(at_25.yaw.0, 0.05, 1.0e-12, "not snapped yaw at 25");
        let at_50 = follow(&spline, 50.0)?;
        assert_close(at_50.yaw.0, 0.1, 1.0e-12, "not snapped yaw at 50");
    }

    // Block length 10: the snap window is 0.001 * 10 = 10 mm.
    let options = IntegrationOptions::to(TrackPos(20.0)).with_block_length(Meters(10.0));
    let snapped = [9.992_f64, 9.995, 10.0];
    let not_snapped = [9.982_f64, 9.985, 9.989];
    for &position in &snapped {
        let spline = single_curve_at(position, 500.0, 100.0).integrate(options)?;
        assert_eq!(spline.block_length(), Meters(10.0));
        assert_eq!(follow(&spline, 9.999)?.radius, CurveRadius(0.0));
        assert_eq!(follow(&spline, 10.0)?.yaw.0, 0.0);
        assert_close(
            follow(&spline, 20.0)?.yaw.0,
            10.0 / 500.0,
            1.0e-12,
            "L=10 snapped",
        );
    }
    for &position in &not_snapped {
        let spline = single_curve_at(position, 500.0, 100.0).integrate(options)?;
        assert_eq!(follow(&spline, 9.999)?.radius, CurveRadius(500.0));
        assert_close(
            follow(&spline, 10.0)?.yaw.0,
            10.0 / 500.0,
            1.0e-12,
            "L=10 no snap at 10",
        );
        assert_close(
            follow(&spline, 20.0)?.yaw.0,
            20.0 / 500.0,
            1.0e-12,
            "L=10 no snap at 20",
        );
    }
    Ok(())
}

#[test]
fn cant_postprocessing_matches_the_official_reverse_loop() -> TestResult {
    // Block-aligned commands give complete control over the raw block cants:
    //   0: +0.10,  1: 0,  2: 0,  3: +0.06,  4: -0.08,
    //   5: -0.12,  6: -0.04,  7: +0.03,  8: 0,  9+: 0.
    let curves = [
        (0.0_f64, 1000.0_f64, 100.0_f64),
        (25.0, 1000.0, 0.0),
        (50.0, 1000.0, 0.0),
        (75.0, 1000.0, 60.0),
        (100.0, -1000.0, 80.0),
        (125.0, -1000.0, 120.0),
        (150.0, -1000.0, 40.0),
        (175.0, 1000.0, 30.0),
        (200.0, 1000.0, 0.0),
    ];
    let alignment = alignment_with(&curves, &[], &[]);
    let spline = alignment.integrate_to(TrackPos(250.0))?;

    // Official reverse loop result, derived by hand from the raw array above:
    // zero inherits the previous raw value (one block deep), same-sign keeps
    // the larger magnitude, and opposite signs average.
    let expected = [
        0.1_f64, 0.1, 0.0, 0.06, -0.01, -0.12, -0.12, -0.005, 0.03, 0.0,
    ];
    for (block, &cant) in expected.iter().enumerate() {
        let follower = follow(&spline, block as f64 * 25.0)?;
        assert_close(follower.cant.0, cant, 1.0e-15, "post-processed block cant");
    }

    // Inside a block the post-processed cants are joined by a smoothstep.
    assert_close(
        follow(&spline, 112.5)?.cant.0,
        -0.065,
        1.0e-15,
        "mid block 4-5",
    );
    assert_close(
        follow(&spline, 106.25)?.cant.0,
        -0.0271875,
        1.0e-15,
        "quarter block 4-5",
    );
    assert_close(
        follow(&spline, 137.5)?.cant.0,
        -0.12,
        1.0e-15,
        "mid block 5-6",
    );
    assert_close(
        follow(&spline, 162.5)?.cant.0,
        -0.0625,
        1.0e-15,
        "mid block 6-7",
    );
    assert_close(
        follow(&spline, 187.5)?.cant.0,
        0.0125,
        1.0e-15,
        "mid block 7-8",
    );
    assert_close(
        follow(&spline, 212.5)?.cant.0,
        0.015,
        1.0e-15,
        "mid block 8-9",
    );
    assert_close(
        follow(&spline, 237.5)?.cant.0,
        0.0,
        1.0e-15,
        "mid block 9-10",
    );

    // And the whole thing agrees with the independent reference.
    let reference = RefTrack::new(&curves, &[], 250.0, 25.0, CantBehavior::Unsigned);
    let probes: Vec<f64> = (0..=500).map(|step| f64::from(step) * 0.5).collect();
    let report = measure_parity(&spline, &reference, &probes)?;
    print_parity("cant postprocess parity", &report);
    assert_parity(&report, "cant postprocess parity");
    Ok(())
}

#[test]
fn last_authored_event_in_a_block_wins_and_state_inherits() -> TestResult {
    // Block 0: curve radius 1000, 400 then 600 -> 600 wins. Pitch 2, 5, 5 -> 5.
    // Block 1: curve radius 500 at 30 -> 500. Pitch inherited as 5.
    // Block 2: pitch 5 then 10 -> 10. Radius/cant inherited from block 1.
    let curves = [
        (0.0_f64, 1000.0_f64, 0.0_f64),
        (10.0, 400.0, 0.0),
        (20.0, 600.0, 0.0),
        (30.0, 500.0, 0.0),
    ];
    let pitches = [
        (0.0_f64, 2.0_f64),
        (5.0, 5.0),
        (15.0, 5.0),
        (60.0, 5.0),
        (70.0, 10.0),
    ];
    let alignment = alignment_with(&curves, &pitches, &[]);
    let spline = alignment.integrate_to(TrackPos(100.0))?;
    let reference = RefTrack::new(&curves, &pitches, 100.0, 25.0, CantBehavior::Unsigned);

    // Last authored curve in block 0 wins from the block start.
    let at_5 = follow(&spline, 5.0)?;
    assert_eq!(at_5.radius, CurveRadius(600.0));
    assert_eq!(at_5.pitch_permille, PitchPermille(5.0));
    let pitch_scale = (1.0 + 0.005_f64 * 0.005).sqrt();
    assert_close(
        at_5.yaw.0,
        5.0 / pitch_scale / 600.0,
        1.0e-12,
        "yaw inside block 0",
    );
    // Block 1 gets the block-1 radius and inherits the block-0 pitch.
    let at_30 = follow(&spline, 30.0)?;
    assert_eq!(at_30.radius, CurveRadius(500.0));
    assert_eq!(at_30.pitch_permille, PitchPermille(5.0));
    assert_close(
        at_30.yaw.0,
        25.0 / pitch_scale / 600.0 + 5.0 / pitch_scale / 500.0,
        1.0e-12,
        "yaw at 30",
    );
    // Block 2 takes the last authored pitch in that block and inherits radius.
    let at_50 = follow(&spline, 50.0)?;
    assert_eq!(at_50.radius, CurveRadius(500.0));
    assert_eq!(at_50.pitch_permille, PitchPermille(10.0));
    let at_60 = follow(&spline, 60.0)?;
    assert_eq!(at_60.pitch_permille, PitchPermille(10.0));
    // Blocks beyond the last command inherit everything.
    let at_80 = follow(&spline, 80.0)?;
    assert_eq!(at_80.radius, CurveRadius(500.0));
    assert_eq!(at_80.pitch_permille, PitchPermille(10.0));
    assert_eq!(at_80.cant, Meters(0.0));

    let probes: Vec<f64> = (0..=400).map(|step| f64::from(step) * 0.25).collect();
    let report = measure_parity(&spline, &reference, &probes)?;
    print_parity("last-wins / inheritance parity", &report);
    assert_parity(&report, "last-wins / inheritance parity");
    Ok(())
}

#[test]
fn custom_block_length_matches_independent_reference() -> TestResult {
    let route = LongRoute::new();
    let alignment = route.alignment();
    let end = 6005.0_f64;

    for &block_length in &[7.0_f64, 10.0, 12.5, 40.0] {
        let options = IntegrationOptions::new(TrackPos(0.0), TrackPos(end), Meters(3.0))
            .with_block_length(Meters(block_length));
        let spline = alignment.integrate(options)?;
        assert_eq!(spline.block_length(), Meters(block_length));
        assert_eq!(spline.mode(), IntegrationMode::OpenBveBlock);
        let reference = route.reference(end, block_length);

        let mut queries: Vec<f64> = Vec::new();
        let mut block = 0u32;
        loop {
            let base = f64::from(block) * block_length;
            if base > end {
                break;
            }
            for offset in [0.0_f64, 0.001, 0.5 * block_length, block_length - 0.001] {
                let x = base + offset;
                if x <= end {
                    queries.push(x);
                }
            }
            block += 1;
        }
        let mut sweep = 0.0_f64;
        while sweep <= end {
            queries.push(sweep);
            sweep += 1.5;
        }

        let report = measure_parity(&spline, &reference, &queries)?;
        print_parity(&format!("block length {block_length} m parity"), &report);
        assert_parity(&report, &format!("block length {block_length} m parity"));

        // The sampling grid includes every custom block boundary.
        let positions: Vec<f64> = spline
            .samples()
            .iter()
            .map(|sample| sample.track_pos.0)
            .collect();
        let mut boundary = block_length;
        while boundary < end {
            assert!(
                positions
                    .iter()
                    .any(|position| (position - boundary).abs() <= 1.0e-9),
                "block length {block_length}: missing boundary {boundary}"
            );
            boundary += block_length;
        }
        for pair in positions.windows(2) {
            let spacing = pair[1] - pair[0];
            assert!(
                spacing > 0.0 && spacing <= 3.0 + 1.0e-12,
                "block length {block_length}: invalid spacing {spacing}"
            );
        }
    }

    // The same command snaps differently for a different block length: at
    // 24.99 a 10 m grid places it in block 2 (starts at 20) while 25 m places
    // it in block 1 (starts at 25).
    let alignment = single_curve_at(24.99, 500.0, 100.0);
    let on_ten = alignment
        .integrate(IntegrationOptions::to(TrackPos(30.0)).with_block_length(Meters(10.0)))?;
    let on_twenty_five = alignment.integrate_to(TrackPos(30.0))?;
    assert_eq!(follow(&on_ten, 24.99)?.radius, CurveRadius(500.0));
    assert_close(
        follow(&on_ten, 30.0)?.yaw.0,
        10.0 / 500.0,
        1.0e-12,
        "10 m grid yaw at 30",
    );
    assert_eq!(follow(&on_twenty_five, 24.99)?.radius, CurveRadius(0.0));
    assert_eq!(follow(&on_twenty_five, 25.0)?.yaw.0, 0.0);
    assert_close(
        follow(&on_twenty_five, 30.0)?.yaw.0,
        5.0 / 500.0,
        1.0e-12,
        "25 m grid yaw at 30",
    );
    Ok(())
}

#[test]
fn mid_block_ranges_anchor_world_and_yaw_at_the_range_start() -> TestResult {
    const END: f64 = 63_500.0;
    let route = LongRoute::new();
    let alignment = route.alignment();
    let reference = route.reference(END, 25.0);

    let start = 63_437.25_f64; // inside block 2537 (starts at 63_425).
    let spline = alignment.integrate(IntegrationOptions::new(
        TrackPos(start),
        TrackPos(END),
        Meters(2.0),
    ))?;
    assert_eq!(spline.start(), TrackPos(start));
    assert_eq!(spline.end(), TrackPos(END));

    let anchor = reference.at(start);
    let anchor_follower = follow(&spline, start)?;
    assert_eq!(anchor_follower.world_position, DVec3::ZERO);
    assert_eq!(anchor_follower.yaw.0, 0.0);
    assert_eq!(anchor_follower.slope, anchor.pitch);
    assert_eq!(anchor_follower.radius, CurveRadius(anchor.radius));
    assert_close(anchor_follower.cant.0, anchor.cant, 1.0e-15, "anchor cant");

    // Local frame: rotate the official world by the anchor tangent, keeping
    // the reference's slope, radius, and cant untouched.
    let horizontal =
        (anchor.direction.x * anchor.direction.x + anchor.direction.z * anchor.direction.z).sqrt();
    let anchor_x = anchor.direction.x / horizontal;
    let anchor_z = anchor.direction.z / horizontal;
    let mut queries: Vec<f64> = vec![
        start,
        start + 0.001,
        63_450.0,
        63_450.001,
        63_462.5,
        63_474.999,
        63_475.0,
        END,
    ];
    let mut sweep = start;
    while sweep <= END {
        queries.push(sweep);
        sweep += 1.0;
    }
    let mut max_position = 0.0_f64;
    let mut max_yaw = 0.0_f64;
    let mut max_direction = 0.0_f64;
    let mut max_pitch = 0.0_f64;
    let mut max_cant = 0.0_f64;
    for &x in &queries {
        let actual = follow(&spline, x)?;
        let expected = reference.at(x);
        let delta = expected.position - anchor.position;
        let local_position = DVec3::new(
            anchor_z * delta.x - anchor_x * delta.z,
            delta.y,
            anchor_x * delta.x + anchor_z * delta.z,
        );
        let local_yaw = expected.yaw - anchor.yaw;
        let local_direction = DVec3::new(
            anchor_z * expected.direction.x - anchor_x * expected.direction.z,
            expected.direction.y,
            anchor_x * expected.direction.x + anchor_z * expected.direction.z,
        );
        max_position = max_position.max((actual.world_position - local_position).length());
        max_yaw = max_yaw.max((actual.yaw.0 - local_yaw).abs());
        max_direction = max_direction.max((actual.direction - local_direction).length());
        max_pitch = max_pitch.max((actual.slope - expected.pitch).abs());
        max_cant = max_cant.max((actual.cant.0 - expected.cant).abs());
        assert_eq!(actual.radius.0, expected.radius);
    }
    eprintln!(
        "mid-block anchored range ({} queries): position={:.3e} m yaw={:.3e} rad direction={:.3e} pitch={:.3e} cant={:.3e} m",
        queries.len(),
        max_position,
        max_yaw,
        max_direction,
        max_pitch,
        max_cant
    );
    assert!(
        max_position <= 1.0e-7,
        "anchored position drift {max_position}"
    );
    assert!(max_yaw <= 1.0e-9, "anchored yaw drift {max_yaw}");
    assert!(
        max_direction <= 1.0e-9,
        "anchored direction drift {max_direction}"
    );
    assert!(max_pitch <= 1.0e-12, "anchored pitch drift {max_pitch}");
    assert!(max_cant <= 1.0e-12, "anchored cant drift {max_cant}");

    // A range starting exactly on a block boundary uses the new block's state.
    let boundary_start = 63_450.0_f64;
    let boundary_spline = alignment.integrate(IntegrationOptions::new(
        TrackPos(boundary_start),
        TrackPos(boundary_start + 50.0),
        Meters(1.0),
    ))?;
    let boundary_reference = reference.at(boundary_start);
    let first = follow(&boundary_spline, boundary_start)?;
    assert_eq!(first.world_position, DVec3::ZERO);
    assert_eq!(first.yaw.0, 0.0);
    assert_eq!(first.slope, boundary_reference.pitch);
    assert_eq!(first.radius, CurveRadius(boundary_reference.radius));
    assert_close(
        first.cant.0,
        boundary_reference.cant,
        1.0e-15,
        "boundary cant",
    );
    assert_close(
        first.direction.y,
        boundary_reference.pitch
            / (1.0 + boundary_reference.pitch * boundary_reference.pitch).sqrt(),
        1.0e-12,
        "boundary direction pitch",
    );
    assert_close(first.direction.x, 0.0, 1.0e-12, "boundary direction x");
    Ok(())
}

#[test]
fn parsed_route_uses_the_block_grid_by_default() -> TestResult {
    let source = concat!(
        "With Track\r\n",
        "0, Track.Curve(600; 80)\r\n",
        "0, Track.Pitch(0)\r\n",
        "50, Track.Pitch(12)\r\n",
        "0, Track.Height(1)\r\n",
        "50, Track.Height(3)\r\n",
    );
    let document = RouteDocument::from_text("block-route.csv", source)?;
    let spline = document
        .index()
        .integrate(IntegrationOptions::to(TrackPos(100.0)))?;
    assert_eq!(spline.mode(), IntegrationMode::OpenBveBlock);
    assert_eq!(spline.block_length(), Meters(25.0));

    let at_25 = follow(&spline, 25.0)?;
    let at_50 = follow(&spline, 50.0)?;
    let at_100 = follow(&spline, 100.0)?;
    assert_eq!(at_25.pitch_permille, PitchPermille(0.0));
    assert_eq!(at_50.pitch_permille, PitchPermille(12.0));
    assert_eq!(at_100.pitch_permille, PitchPermille(12.0));
    assert_eq!(at_25.radius, CurveRadius(600.0));
    assert_close(at_25.cant.0, 0.08, 1.0e-15, "cant at 25");
    assert_close(at_50.yaw.0, 50.0 / 600.0, 1.0e-12, "yaw at 50");
    assert_eq!(at_50.world_position.y, 0.0);
    assert_close(
        at_100.yaw.0,
        50.0 / 600.0 + 50.0 / (600.0 * (1.0 + 0.012_f64 * 0.012).sqrt()),
        1.0e-12,
        "yaw at 100",
    );
    assert_close(
        at_100.world_position.y,
        50.0 * 0.012 / (1.0 + 0.012_f64 * 0.012).sqrt(),
        1.0e-12,
        "rise at 100",
    );
    assert_eq!(at_25.ground_height, Meters(2.0));
    assert_eq!(at_50.ground_height, Meters(3.0));
    assert_eq!(follow(&spline, 75.0)?.ground_height, Meters(3.0));

    let reference = RefTrack::new(
        &[(0.0, 600.0, 80.0)],
        &[(0.0, 0.0), (50.0, 12.0)],
        100.0,
        25.0,
        CantBehavior::Unsigned,
    );
    let probes: Vec<f64> = (0..=400).map(|step| f64::from(step) * 0.25).collect();
    let report = measure_parity(&spline, &reference, &probes)?;
    print_parity("parsed route parity", &report);
    assert_parity(&report, "parsed route parity");
    Ok(())
}

#[test]
fn integration_options_default_to_block_mode_and_pchip_is_opt_in() -> TestResult {
    let base = IntegrationOptions::to(TrackPos(100.0));
    assert_eq!(base.mode, IntegrationMode::OpenBveBlock);
    assert_eq!(base.block_length, Meters(25.0));
    let between = IntegrationOptions::between(TrackPos(0.0), TrackPos(100.0));
    assert_eq!(between.mode, IntegrationMode::OpenBveBlock);
    assert_eq!(between.block_length, Meters(25.0));
    let new = IntegrationOptions::new(TrackPos(0.0), TrackPos(100.0), Meters(2.0));
    assert_eq!(new.mode, IntegrationMode::OpenBveBlock);
    assert_eq!(new.block_length, Meters(25.0));

    let smooth = base.with_mode(IntegrationMode::SmoothPchip);
    assert_eq!(smooth.mode, IntegrationMode::SmoothPchip);
    assert_eq!(smooth.block_length, Meters(25.0));
    assert_eq!(
        smooth.with_mode(IntegrationMode::OpenBveBlock).mode,
        IntegrationMode::OpenBveBlock
    );
    let custom = base.with_block_length(Meters(40.0));
    assert_eq!(custom.block_length, Meters(40.0));
    assert_eq!(custom.mode, IntegrationMode::OpenBveBlock);
    assert_eq!(
        custom.with_mode(IntegrationMode::SmoothPchip).block_length,
        Meters(40.0)
    );

    // The default and PCHIP modes really differ for a pitch transition.
    let alignment = alignment_with(
        &[(0.0, 1000.0, 0.0)],
        &[(0.0, 0.0), (50.0, 10.0), (100.0, 0.0)],
        &[],
    );
    let block_spline = alignment.integrate(base)?;
    let smooth_spline = alignment.integrate(smooth)?;
    assert_eq!(block_spline.mode(), IntegrationMode::OpenBveBlock);
    assert_eq!(smooth_spline.mode(), IntegrationMode::SmoothPchip);

    let block_at_25 = follow(&block_spline, 25.0)?;
    let smooth_at_25 = follow(&smooth_spline, 25.0)?;
    assert_eq!(block_at_25.pitch_permille, PitchPermille(0.0));
    assert!(
        smooth_at_25.slope > 0.0 && smooth_at_25.slope < 0.01,
        "PCHIP should interpolate at 25: {}",
        smooth_at_25.slope
    );

    let block_at_60 = follow(&block_spline, 60.0)?;
    let smooth_at_60 = follow(&smooth_spline, 60.0)?;
    assert_eq!(block_at_60.slope, 0.01);
    assert!(
        smooth_at_60.slope > 0.0 && smooth_at_60.slope < 0.01,
        "PCHIP should interpolate at 60: {}",
        smooth_at_60.slope
    );

    // PCHIP keeps exact-event semantics: at 49.999 it is already descending
    // from the 50 m knot, while block mode still has zero pitch.
    let smooth_at_49_999 = follow(&smooth_spline, 49.999)?;
    let block_at_49_999 = follow(&block_spline, 49.999)?;
    assert!(smooth_at_49_999.slope < 0.01);
    assert_eq!(block_at_49_999.slope, 0.0);

    // Invalid block lengths are rejected regardless of mode.
    for bad in [0.0_f64, -1.0, f64::NAN, f64::INFINITY] {
        let block_result = alignment.integrate(base.with_block_length(Meters(bad)));
        assert!(
            matches!(block_result, Err(CoreError::InvalidSpline { .. })),
            "block length {bad} should be rejected"
        );
        let smooth_result = alignment.integrate(smooth.with_block_length(Meters(bad)));
        assert!(
            matches!(smooth_result, Err(CoreError::InvalidSpline { .. })),
            "block length {bad} should be rejected in PCHIP mode"
        );
    }
    Ok(())
}

/// Sanity check for the constants used by the independent reference: the
/// official half-angle convention turns positive radius to the right.
#[test]
fn reference_rotation_convention_matches_openbve_handedness() -> TestResult {
    let alignment = single_curve_at(0.0, 500.0, 0.0);
    let spline = alignment.integrate_to(TrackPos(100.0))?;
    let reference = RefTrack::new(
        &[(0.0, 500.0, 0.0)],
        &[],
        100.0,
        25.0,
        CantBehavior::Unsigned,
    );
    let follower = follow(&spline, 100.0)?;
    let expected = reference.at(100.0);
    assert!(
        follower.world_position.x > 0.0,
        "positive radius turns right"
    );
    assert_close(
        follower.world_position.x,
        500.0 * (1.0 - (100.0_f64 / 500.0).cos()),
        1.0e-9,
        "arc x",
    );
    assert_close(
        follower.world_position.z,
        500.0 * (100.0_f64 / 500.0).sin(),
        1.0e-9,
        "arc z",
    );
    assert_close(follower.yaw.0, 100.0 / 500.0, 1.0e-12, "arc yaw");
    assert_close(expected.yaw, follower.yaw.0, 1.0e-12, "reference yaw");
    Ok(())
}
