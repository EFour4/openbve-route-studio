//! `f64` track spline integration and the [`TrackFollower`] query API.
//!
//! Geometry is expressed in native openBVE left-handed coordinates:
//! `+X` right, `+Y` up, `+Z` forward. Positive curve radius turns right,
//! positive pitch climbs, and positive cant banks toward the inside of a curve.
//!
//! The default [`IntegrationMode::OpenBveBlock`] reproduces the official
//! openBVE CSV/RW block grid: events snap to `floor(track_pos / block_length +
//! 0.001)`, state is inherited across blocks and constant inside a block, and
//! the [TrackFollower] closed forms from `OpenBveApi/Routes/Track.TrackFollower.cs`
//! are evaluated directly from the block start so boundary positions agree
//! exactly with the official parser. [`IntegrationMode::SmoothPchip`] keeps the
//! Milestone 1 shape-preserving cubic Hermite (PCHIP) pitch/cant profiles with
//! sampling breaks at exact event positions. `Track.Height` stays linear in
//! both modes as required by openBVE. Every floating-point world quantity is
//! `f64`; GPU conversion belongs at the renderer boundary, never in this crate.

use glam::{DMat3, DMat4, DVec3};
use serde::{Deserialize, Serialize};

use crate::alignment::{effective_cant, IntegrationMode, IntegrationOptions, TrackAlignment};
use crate::error::{CoreError, Result};
use crate::rails::{RailOffset, SecondaryRailSchedule};
use crate::units::{
    AngleRadians, CurveRadius, Meters, PitchPermille, RailIndex, StructureId, TrackPos,
};

/// One pre-integrated sample of the primary track.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SplineSample {
    /// Along-track distance in metres.
    pub track_pos: TrackPos,
    /// World position in native openBVE coordinates (`f64`).
    pub world_position: DVec3,
    /// Unwrapped heading angle in radians; positive turns right.
    pub yaw: AngleRadians,
    /// Sine of `yaw`, cached for interpolation.
    pub sin_yaw: f64,
    /// Cosine of `yaw`, cached for interpolation.
    pub cos_yaw: f64,
    /// Ascending gradient as rise/run (per-mille divided by 1000).
    pub slope: f64,
    /// Signed radius in metres applying from this sample forward.
    pub radius: CurveRadius,
    /// Effective signed cant in metres.
    pub cant: Meters,
    /// Interpolated `Track.Height` ground-referenced rail height in metres.
    pub ground_height: Meters,
}

/// The complete geometric frame and track attributes at a track position.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackFollower {
    /// Along-track position.
    pub track_position: TrackPos,
    /// World position of Track 0.
    pub world_position: DVec3,
    /// Unit forward direction.
    pub direction: DVec3,
    /// Unit up direction after cant roll.
    pub up: DVec3,
    /// Unit right direction after cant roll.
    pub side: DVec3,
    /// Unwrapped heading in radians.
    pub yaw: AngleRadians,
    /// Gradient in per-mille.
    pub pitch_permille: PitchPermille,
    /// Gradient as rise/run.
    pub slope: f64,
    /// Signed horizontal curvature in 1/metres (zero on straight track).
    pub curvature: f64,
    /// Signed curve radius in metres.
    pub radius: CurveRadius,
    /// Effective signed cant in metres.
    pub cant: Meters,
    /// Roll angle induced by cant.
    pub cant_angle: AngleRadians,
    /// Current `Track.Height` value in metres.
    pub ground_height: Meters,
}

impl TrackFollower {
    /// Transforms a local openBVE vector (`+X` side, `+Y` up, `+Z` forward) into
    /// world coordinates using this follower's position and orientation.
    #[must_use]
    pub fn local_to_world(&self, local: DVec3) -> DVec3 {
        self.world_position + self.side * local.x + self.up * local.y + self.direction * local.z
    }

    /// Returns the world position of a local `(x, y, 0)` offset from this
    /// follower.
    #[must_use]
    pub fn offset_position(&self, x: Meters, y: Meters, z: Meters) -> DVec3 {
        self.local_to_world(DVec3::new(x.0, y.0, z.0))
    }
}

/// Geometry sampled on a rail together with the underlying Track 0 follower.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SecondaryRailFollower {
    /// Secondary rail index.
    pub rail: RailIndex,
    /// Along-track position.
    pub track_position: TrackPos,
    /// Offset and structure sampled on the secondary rail.
    pub offset: RailOffset,
    /// World position of the secondary rail.
    pub world_position: DVec3,
    /// Primary Track 0 follower used as the attachment frame.
    pub primary: TrackFollower,
}

/// A block's native LH centreline and rigid orientation. The chord length
/// generally differs from the nominal route interval, especially on turnouts.
#[derive(Clone, Copy, Debug)]
pub struct RailBlock {
    /// Rail origin at the near joint.
    pub start: DVec3,
    /// Rail origin at the far joint.
    pub end: DVec3,
    /// Unit side, up and forward columns, including cant about the chord.
    pub basis: DMat3,
}

/// Pre-integrated, editable spline for Track 0 and its secondary rail schedule.
#[derive(Clone, Debug)]
pub struct TrackSpline {
    samples: Vec<SplineSample>,
    pitch: Option<CubicProfile>,
    cant: Option<CubicProfile>,
    height: LinearProfile,
    block_grid: Option<BlockGrid>,
    mode: IntegrationMode,
    block_length: Meters,
    gauge: Meters,
    start: TrackPos,
    end: TrackPos,
    step: Meters,
    secondary_rails: SecondaryRailSchedule,
}

impl TrackSpline {
    /// Integrates a primary alignment in `f64`.
    ///
    /// In the default [`IntegrationMode::OpenBveBlock`] mode, commands snap to
    /// official openBVE block indices, block boundaries are inserted as
    /// additional sample breakpoints, and [`TrackSpline::follow`] evaluates the
    /// official within-block closed form directly from the block start. In
    /// [`IntegrationMode::SmoothPchip`] mode the sampling grid starts at
    /// `options.start` with spacing at most `options.step`; curvature, pitch,
    /// cant, and height event positions are inserted as additional breakpoints
    /// so no step crosses a curvature jump. At equal event positions, the last
    /// authored event wins in both modes.
    pub fn integrate(alignment: &TrackAlignment, options: IntegrationOptions) -> Result<Self> {
        Self::integrate_route(alignment, options, &[], AngleRadians(0.))
    }

    pub(crate) fn integrate_route(
        alignment: &TrackAlignment,
        options: IntegrationOptions,
        turns: &[(TrackPos, AngleRadians)],
        initial_yaw: AngleRadians,
    ) -> Result<Self> {
        validate_options(alignment, options)?;
        match options.mode {
            IntegrationMode::OpenBveBlock => {
                Self::integrate_block(alignment, options, turns, initial_yaw)
            }
            IntegrationMode::SmoothPchip => {
                Self::integrate_smooth_pchip(alignment, options, initial_yaw)
            }
        }
    }

    fn integrate_smooth_pchip(
        alignment: &TrackAlignment,
        options: IntegrationOptions,
        initial_yaw: AngleRadians,
    ) -> Result<Self> {
        // Curves: sort by position and let the last authored event at a
        // duplicate position win. A synthetic zero event anchors non-negative
        // track positions when the first authored event is later than zero.
        let mut raw_curves = Vec::with_capacity(alignment.curves.len());
        for event in &alignment.curves {
            validate_event_pos(event.track_pos.0, "curve")?;
            validate_finite(event.radius.0, "curve radius")?;
            validate_finite(event.cant.0, "curve cant")?;
            raw_curves.push((event.track_pos.0, event.radius.0, event.cant.0));
        }
        raw_curves.sort_by(|left, right| left.0.total_cmp(&right.0));
        raw_curves.dedup_by(|later, earlier| {
            if later.0 == earlier.0 {
                earlier.1 = later.1;
                earlier.2 = later.2;
                true
            } else {
                false
            }
        });
        if raw_curves.is_empty() {
            raw_curves.push((0.0, 0.0, 0.0));
        } else if raw_curves.first().is_some_and(|event| event.0 > 0.0) {
            raw_curves.insert(0, (0.0, 0.0, 0.0));
        }

        let mut curve_x = Vec::with_capacity(raw_curves.len());
        let mut curve_radius = Vec::with_capacity(raw_curves.len());
        let mut cant_pairs = Vec::with_capacity(raw_curves.len());
        for &(position, radius, raw_cant) in &raw_curves {
            curve_x.push(position);
            curve_radius.push(radius);
            let cant = effective_cant(
                CurveRadius(radius),
                crate::units::CantMm(raw_cant),
                alignment.cant_behavior,
            );
            cant_pairs.push((position, cant.0));
        }

        let mut pitch_pairs = Vec::with_capacity(alignment.pitches.len().saturating_add(1));
        for event in &alignment.pitches {
            validate_event_pos(event.track_pos.0, "pitch")?;
            validate_finite(event.permille.0, "pitch")?;
            pitch_pairs.push((event.track_pos.0, event.permille.0 / 1000.0));
        }
        normalize_pairs(&mut pitch_pairs);

        let mut height_pairs = Vec::with_capacity(alignment.heights.len().saturating_add(1));
        for event in &alignment.heights {
            validate_event_pos(event.track_pos.0, "height")?;
            validate_finite(event.height.0, "height")?;
            height_pairs.push((event.track_pos.0, event.height.0));
        }
        normalize_pairs(&mut height_pairs);

        let pitch = CubicProfile::from_pairs(&pitch_pairs)?;
        let cant = CubicProfile::from_pairs(&cant_pairs)?;
        let height = LinearProfile::from_pairs(&height_pairs)?;

        let start = options.start.0;
        let end = options.end.0;
        let step = options.step.0;

        // Breakpoints strictly inside (start, end).
        let mut breaks = Vec::new();
        breaks.extend(curve_x.iter().copied().filter(|x| *x > start && *x < end));
        breaks.extend(
            pitch
                .knots
                .iter()
                .map(|knot| knot.x)
                .filter(|x| *x > start && *x < end),
        );
        breaks.extend(
            cant.knots
                .iter()
                .map(|knot| knot.x)
                .filter(|x| *x > start && *x < end),
        );
        breaks.extend(height.xs.iter().copied().filter(|x| *x > start && *x < end));
        breaks.sort_by(|left, right| left.total_cmp(right));
        breaks.dedup();

        let mut curve_cursor = curve_x
            .partition_point(|x| *x <= start)
            .saturating_sub(1)
            .min(curve_x.len().saturating_sub(1));
        let radius0 = curve_radius.get(curve_cursor).copied().unwrap_or(0.0);

        let mut pitch_cursor = pitch.cursor_for(start);
        let mut cant_cursor = cant.cursor_for(start);
        let mut height_cursor = height.cursor_for(start);
        let mut slope0 = pitch.eval_at_cursor(start, &mut pitch_cursor);
        let mut cant0 = cant.eval_at_cursor(start, &mut cant_cursor);
        let mut height0 = height.eval_at_cursor(start, &mut height_cursor);

        let estimated = ((end - start) / step).ceil();
        let capacity = if estimated.is_finite() && estimated >= 0.0 {
            (estimated.min(10_000_000.0) as usize)
                .saturating_add(breaks.len())
                .saturating_add(1)
        } else {
            breaks.len().saturating_add(1)
        };
        let mut samples = Vec::with_capacity(capacity);

        let mut s = start;
        let mut world = DVec3::ZERO;
        let mut yaw = initial_yaw.0;
        let (mut sin_yaw, mut cos_yaw) = yaw.sin_cos();
        samples.push(SplineSample {
            track_pos: TrackPos(s),
            world_position: world,
            yaw: AngleRadians(yaw),
            sin_yaw,
            cos_yaw,
            slope: slope0,
            radius: CurveRadius(radius0),
            cant: Meters(cant0),
            ground_height: Meters(height0),
        });

        let mut break_index = 0usize;
        while s < end {
            while break_index < breaks.len() && breaks[break_index] <= s {
                break_index = break_index.saturating_add(1);
            }
            let grid_next = s + step;
            let mut next_s = if grid_next.is_finite() && grid_next < end {
                grid_next
            } else {
                end
            };
            if let Some(&break_at) = breaks.get(break_index) {
                if break_at > s && break_at < next_s {
                    next_s = break_at;
                }
            }
            if next_s <= s {
                // Floating-point saturation very close to a huge track
                // position: make a guaranteed leap to the next event or end.
                if let Some(&break_at) = breaks.get(break_index) {
                    if break_at > s {
                        next_s = break_at.min(end);
                    }
                }
                if next_s <= s {
                    next_s = end;
                }
                if next_s <= s {
                    break;
                }
            }

            while curve_cursor.saturating_add(1) < curve_x.len()
                && curve_x[curve_cursor.saturating_add(1)] <= s
            {
                curve_cursor = curve_cursor.saturating_add(1);
            }
            let radius = curve_radius.get(curve_cursor).copied().unwrap_or(0.0);

            let slope1 = pitch.eval_at_cursor(next_s, &mut pitch_cursor);
            let midpoint_slope = 0.5 * (slope0 + slope1);
            integrate_arc_step(
                &mut world,
                &mut yaw,
                &mut sin_yaw,
                &mut cos_yaw,
                radius,
                next_s - s,
                midpoint_slope,
            );

            s = next_s;
            slope0 = slope1;
            cant0 = cant.eval_at_cursor(s, &mut cant_cursor);
            height0 = height.eval_at_cursor(s, &mut height_cursor);

            while curve_cursor.saturating_add(1) < curve_x.len()
                && curve_x[curve_cursor.saturating_add(1)] <= s
            {
                curve_cursor = curve_cursor.saturating_add(1);
            }
            let next_radius = curve_radius.get(curve_cursor).copied().unwrap_or(0.0);

            samples.push(SplineSample {
                track_pos: TrackPos(s),
                world_position: world,
                yaw: AngleRadians(yaw),
                sin_yaw,
                cos_yaw,
                slope: slope1,
                radius: CurveRadius(next_radius),
                cant: Meters(cant0),
                ground_height: Meters(height0),
            });
        }

        Ok(Self {
            samples,
            pitch: Some(pitch),
            cant: Some(cant),
            height,
            block_grid: None,
            mode: options.mode,
            block_length: options.block_length,
            gauge: alignment.gauge,
            start: options.start,
            end: options.end,
            step: options.step,
            secondary_rails: SecondaryRailSchedule::default(),
        })
    }

    fn integrate_block(
        alignment: &TrackAlignment,
        options: IntegrationOptions,
        turns: &[(TrackPos, AngleRadians)],
        initial_yaw: AngleRadians,
    ) -> Result<Self> {
        validate_block_events(alignment)?;

        let start = options.start.0;
        let end = options.end.0;
        let step = options.step.0;
        let block_length = options.block_length.0;

        // `Track.Height` keeps the Milestone 1 linear interpolation and is
        // independent of the block grid.
        let mut height_pairs = Vec::with_capacity(alignment.heights.len().saturating_add(1));
        for event in &alignment.heights {
            height_pairs.push((event.track_pos.0, event.height.0));
        }
        normalize_pairs(&mut height_pairs);
        let height = LinearProfile::from_pairs(&height_pairs)?;

        let grid = BlockGrid::build(alignment, start, end, block_length, turns, initial_yaw)?;

        // Sample breakpoints: block boundaries (so no step crosses a block
        // transition) plus `Track.Height` knots (which are piecewise linear).
        let mut breaks = Vec::new();
        let last_block = grid.index_at(end);
        for index in grid.index_at(start).saturating_add(1)..=last_block {
            let boundary = index as f64 * block_length;
            if boundary > start && boundary < end {
                breaks.push(boundary);
            }
        }
        breaks.extend(height.xs.iter().copied().filter(|x| *x > start && *x < end));
        breaks.sort_by(|left, right| left.total_cmp(right));
        breaks.dedup();

        let estimated = ((end - start) / step).ceil();
        let capacity = if estimated.is_finite() && estimated >= 0.0 {
            (estimated.min(10_000_000.0) as usize)
                .saturating_add(breaks.len())
                .saturating_add(1)
        } else {
            breaks.len().saturating_add(1)
        };
        let mut samples = Vec::with_capacity(capacity);
        let mut height_cursor = height.cursor_for(start);
        let mut break_index = 0usize;
        let mut block_index = grid.index_at(start);
        let mut s = start;
        loop {
            // Samples are produced in ascending order, so the containing block
            // only ever moves forward; this avoids a division per sample.
            while block_index + 1 < grid.blocks.len()
                && (block_index + 1) as f64 * block_length <= s
            {
                block_index += 1;
            }
            let ground = height.eval_at_cursor(s, &mut height_cursor);
            samples.push(grid.sample_at_index(block_index, s, ground));
            if s >= end {
                break;
            }
            while break_index < breaks.len() && breaks[break_index] <= s {
                break_index = break_index.saturating_add(1);
            }
            let grid_next = s + step;
            let mut next_s = if grid_next.is_finite() && grid_next < end {
                grid_next
            } else {
                end
            };
            if let Some(&break_at) = breaks.get(break_index) {
                if break_at > s && break_at < next_s {
                    next_s = break_at;
                }
            }
            if next_s <= s {
                // Floating-point saturation very close to a huge track
                // position: make a guaranteed leap to the next break or end.
                if let Some(&break_at) = breaks.get(break_index) {
                    if break_at > s {
                        next_s = break_at.min(end);
                    }
                }
                if next_s <= s {
                    next_s = end;
                }
                if next_s <= s {
                    break;
                }
            }
            s = next_s;
        }

        Ok(Self {
            samples,
            pitch: None,
            cant: None,
            height,
            block_grid: Some(grid),
            mode: options.mode,
            block_length: options.block_length,
            gauge: alignment.gauge,
            start: options.start,
            end: options.end,
            step: options.step,
            secondary_rails: SecondaryRailSchedule::default(),
        })
    }

    /// Resolves secondary rail lifetimes on the same grid as the alignment.
    pub fn attach_secondary_rails(&mut self, mut schedule: SecondaryRailSchedule) {
        if let Some(grid) = &self.block_grid {
            schedule.snap_to_blocks(Meters(grid.block_length));
        }
        self.secondary_rails = schedule;
    }

    /// Returns the attached secondary-rail schedule.
    #[must_use]
    pub fn secondary_rails(&self) -> &SecondaryRailSchedule {
        &self.secondary_rails
    }

    /// Returns the pre-integrated samples.
    #[must_use]
    pub fn samples(&self) -> &[SplineSample] {
        &self.samples
    }

    /// Inclusive start of the integrated interval.
    #[must_use]
    pub const fn start(&self) -> TrackPos {
        self.start
    }

    /// Inclusive end of the integrated interval.
    #[must_use]
    pub const fn end(&self) -> TrackPos {
        self.end
    }

    /// Requested maximum base sampling step.
    #[must_use]
    pub const fn step(&self) -> Meters {
        self.step
    }

    /// Integration mode used to build this spline.
    #[must_use]
    pub const fn mode(&self) -> IntegrationMode {
        self.mode
    }

    /// Configured openBVE block length in metres.
    ///
    /// This is the value from [`IntegrationOptions::block_length`]; it only
    /// affects geometry in [`IntegrationMode::OpenBveBlock`] mode.
    #[must_use]
    pub const fn block_length(&self) -> Meters {
        self.block_length
    }

    /// Number of samples, including both endpoints.
    #[must_use]
    pub fn sample_count(&self) -> usize {
        self.samples.len()
    }

    /// Number of sample intervals.
    #[must_use]
    pub fn interval_count(&self) -> usize {
        self.samples.len().saturating_sub(1)
    }

    /// Evaluates the follower at `track_pos`, or returns `None` outside the
    /// integrated interval.
    #[must_use]
    pub fn follow(&self, track_pos: TrackPos) -> Option<TrackFollower> {
        let x = track_pos.0;
        if !x.is_finite() || x < self.start.0 || x > self.end.0 || self.samples.is_empty() {
            return None;
        }
        if let Some(grid) = &self.block_grid {
            // Official TrackFollower semantics: evaluate the closed form from
            // the block start at the requested offset, never from a cached
            // sample. This keeps arbitrary positions and block boundaries
            // exactly aligned with the official parser.
            let sample = grid.sample_at(x, self.height.eval(x));
            return Some(self.follower_from_sample(&sample));
        }
        let pitch = self.pitch.as_ref()?;
        let cant = self.cant.as_ref()?;
        let count = self.samples.len();
        let right = self
            .samples
            .partition_point(|sample| sample.track_pos.0 <= x);
        if right == 0 {
            let first = self.samples.first()?;
            return Some(self.follower_from_sample(first));
        }
        let left = self.samples.get(right.checked_sub(1)?)?;
        if left.track_pos.0 == x || right >= count {
            return Some(self.follower_from_sample(left));
        }

        // Integrate the partial step from the cached sample to x using the
        // same midpoint-slope/ds convention as the full build step.
        let slope_at = pitch.eval(x);
        let midpoint_slope = 0.5 * (left.slope + slope_at);
        let mut world = left.world_position;
        let mut yaw = left.yaw.0;
        let mut sin_yaw = left.sin_yaw;
        let mut cos_yaw = left.cos_yaw;
        integrate_arc_step(
            &mut world,
            &mut yaw,
            &mut sin_yaw,
            &mut cos_yaw,
            left.radius.0,
            x - left.track_pos.0,
            midpoint_slope,
        );
        let partial = SplineSample {
            track_pos,
            world_position: world,
            yaw: AngleRadians(yaw),
            sin_yaw,
            cos_yaw,
            slope: slope_at,
            radius: left.radius,
            cant: Meters(cant.eval(x)),
            ground_height: Meters(self.height.eval(x)),
        };
        Some(self.follower_from_sample(&partial))
    }

    /// Evaluates the follower, clamping positions outside the interval to the
    /// nearest endpoint.
    #[must_use]
    pub fn follow_clamped(&self, track_pos: TrackPos) -> Option<TrackFollower> {
        if !track_pos.0.is_finite() {
            return None;
        }
        let clamped = track_pos.0.clamp(self.start.0, self.end.0);
        self.follow(TrackPos(clamped))
    }

    /// Samples a secondary rail at `track_pos`. Rail index 0 returns the
    /// primary rail with a zero offset.
    #[must_use]
    pub fn secondary_rail_at(
        &self,
        rail: RailIndex,
        track_pos: TrackPos,
    ) -> Option<SecondaryRailFollower> {
        let primary = self.follow(track_pos)?;
        let offset = self.rail_offset(rail, track_pos)?;
        let world_position = match &self.block_grid {
            Some(grid) => grid.offset_position(&primary, offset),
            None => primary.local_to_world(DVec3::new(offset.x.0, offset.y.0, 0.0)),
        };
        Some(SecondaryRailFollower {
            rail,
            track_position: track_pos,
            offset,
            world_position,
            primary,
        })
    }

    /// Geometry for a repeating asset on the block containing `track_pos`.
    /// Uses exact joint positions instead of the instantaneous follower tangent.
    /// Returns None outside the block integration mode or rail lifetime.
    #[must_use]
    pub fn rail_block(&self, rail: RailIndex, track_pos: TrackPos) -> Option<RailBlock> {
        let grid = self.block_grid.as_ref()?;
        if !track_pos.0.is_finite() || track_pos < self.start || track_pos > self.end {
            return None;
        }
        let index = grid.index_at(track_pos.0);
        let near = TrackPos(index as f64 * grid.block_length);
        let far = TrackPos((index + 1) as f64 * grid.block_length);
        // The grid carries one lookahead joint even for a partial final block.
        let a = self.follower_from_sample(&grid.sample_at_index(index, near.0, 0.0));
        let b = self.follower_from_sample(&grid.sample_at_index(index + 1, far.0, 0.0));
        let (start, end) = if rail.is_primary() {
            (a.world_position, b.world_position)
        } else {
            let x = self.secondary_rails.offset_at(rail, near)?;
            let y = self.secondary_rails.offset_in_span(rail, near, far)?;
            (grid.offset_position(&a, x), grid.offset_position(&b, y))
        };
        let forward = (end - start).try_normalize()?;
        let right = DVec3::Y.cross(forward).try_normalize()?;
        let vertical = forward.cross(right);
        let (sin, cos) = a.cant_angle.0.sin_cos();
        let side = right * cos - vertical * sin;
        let up = vertical * cos + right * sin;
        Some(RailBlock {
            start,
            end,
            basis: DMat3::from_cols(side, up, forward),
        })
    }

    /// Signed rail spacing at the two block joints, using the incoming
    /// lifetime at the far end even if that index is immediately reused.
    #[must_use]
    pub fn block_spacing(
        &self,
        first: RailIndex,
        second: RailIndex,
        pos: TrackPos,
    ) -> Option<[Meters; 2]> {
        let grid = self.block_grid.as_ref()?;
        if !pos.0.is_finite() || pos < self.start || pos > self.end {
            return None;
        }
        let index = grid.index_at(pos.0);
        let start = TrackPos(index as f64 * grid.block_length);
        let spacing = |joint| {
            let offset = |rail: RailIndex| {
                if rail.is_primary() {
                    Some(0.)
                } else {
                    Some(self.secondary_rails.offset_in_span(rail, start, joint)?.x.0)
                }
            };
            Some(Meters(offset(second)? - offset(first)?))
        };
        Some([
            spacing(start)?,
            spacing(TrackPos((index + 1) as f64 * grid.block_length))?,
        ])
    }

    /// Rigid LH frame for rail-aligned point objects. In block mode
    /// OpenBVE advances by the authored distance along the unit block axis.
    /// Track cant belongs to the follower. A pose may add its own roll.
    #[must_use]
    pub fn attachment_frame(&self, rail: RailIndex, track_pos: TrackPos) -> Option<DMat4> {
        let (basis, origin) = if let Some(grid) = &self.block_grid {
            let block = self.rail_block(rail, track_pos)?;
            let index = grid.index_at(track_pos.0);
            let dz = track_pos.0 - index as f64 * grid.block_length;
            let mut forward = block.basis.z_axis;
            let side = DVec3::Y.cross(forward).try_normalize()?;
            if rail.is_primary() {
                // TrackTransformation uses atan(grade), even when the
                // horizontal chord is slightly shorter than the circular arc.
                forward = (side.cross(DVec3::Y) + DVec3::Y * grid.blocks[index].pitch).normalize();
            }
            (
                DMat3::from_cols(side, forward.cross(side), forward),
                block.start + forward * dz,
            )
        } else {
            let sample = self.secondary_rail_at(rail, track_pos)?;
            let primary = sample.primary;
            (
                DMat3::from_cols(primary.side, primary.up, primary.direction),
                sample.world_position,
            )
        };
        let mut world = DMat4::from_mat3(basis);
        world.w_axis = origin.extend(1.0);
        Some(world)
    }

    /// Applies a lateral and vertical attachment in the selected rail's frame.
    #[must_use]
    pub fn attached_position(
        &self,
        rail: RailIndex,
        track_pos: TrackPos,
        x: Meters,
        y: Meters,
    ) -> Option<DVec3> {
        if self.block_grid.is_some() {
            return Some(
                self.attachment_frame(rail, track_pos)?
                    .transform_point3(DVec3::new(x.0, y.0, 0.0)),
            );
        }
        let primary = self.follow(track_pos)?;
        let offset = self.rail_offset(rail, track_pos)?;
        Some(primary.local_to_world(DVec3::new(offset.x.0 + x.0, offset.y.0 + y.0, 0.0)))
    }

    fn rail_offset(&self, rail: RailIndex, track_pos: TrackPos) -> Option<RailOffset> {
        if rail.is_primary() {
            Some(RailOffset {
                x: Meters::ZERO,
                y: Meters(0.0),
                rail_type: StructureId(0),
            })
        } else {
            self.secondary_rails.offset_at(rail, track_pos)
        }
    }

    fn follower_from_sample(&self, sample: &SplineSample) -> TrackFollower {
        let slope = sample.slope;
        let pitch_cosine = 1.0 / (1.0 + slope * slope).sqrt();
        let direction = DVec3::new(
            sample.sin_yaw * pitch_cosine,
            slope * pitch_cosine,
            sample.cos_yaw * pitch_cosine,
        );
        let horizontal_right = DVec3::new(sample.cos_yaw, 0.0, -sample.sin_yaw);
        let untilted_up = direction.cross(horizontal_right);
        let roll = (sample.cant.0 / self.gauge.0).atan();
        let (sin_roll, cos_roll) = roll.sin_cos();
        let up = untilted_up * cos_roll + horizontal_right * sin_roll;
        let side = horizontal_right * cos_roll - untilted_up * sin_roll;
        TrackFollower {
            track_position: sample.track_pos,
            world_position: sample.world_position,
            direction,
            up,
            side,
            yaw: sample.yaw,
            pitch_permille: PitchPermille(slope * 1000.0),
            slope,
            curvature: if sample.radius.0 == 0.0 {
                0.0
            } else {
                1.0 / sample.radius.0
            },
            radius: sample.radius,
            cant: sample.cant,
            cant_angle: AngleRadians(roll),
            ground_height: sample.ground_height,
        }
    }
}

/// Official openBVE block state before the cant post-processing pass.
#[derive(Clone, Copy, Debug, Default)]
struct BlockState {
    turn: f64,
    pitch: f64,
    radius: f64,
    cant: f64,
}

/// Start frame of one official track element (block), in official world
/// coordinates. The horizontal direction is stored as sine/cosine of the
/// unwrapped yaw together with the block's precomputed pitch cosine.
#[derive(Clone, Copy, Debug)]
struct BlockStart {
    position: DVec3,
    sin_yaw: f64,
    cos_yaw: f64,
    yaw: f64,
    pitch: f64,
    cos_pitch: f64,
    radius: f64,
    cant: f64,
}

/// A follower evaluated in official world coordinates, before optional
/// mid-route anchoring.
#[derive(Clone, Copy, Debug)]
struct RawFollower {
    position: DVec3,
    sin_yaw: f64,
    cos_yaw: f64,
    yaw: f64,
    pitch: f64,
    radius: f64,
    cant: f64,
}

/// Official openBVE block grid captured at integration time.
///
/// The block-start frames are computed once with the `ApplyRouteData` loop.
/// Followers are then evaluated with the `TrackFollower.UpdateAbsolute` closed
/// form from the containing block's start, exactly as the official engine does.
#[derive(Clone, Debug)]
struct BlockGrid {
    block_length: f64,
    blocks: Vec<BlockStart>,
    anchor_position: DVec3,
    anchor_sin_yaw: f64,
    anchor_cos_yaw: f64,
    anchor_yaw: f64,
}

impl BlockGrid {
    // ApplyRouteData measures RailStart.X along the horizontal chord side
    // and RailStart.Y along world up. Banking the offset itself would lift a
    // distant parallel rail by metres. Interpolate unwrapped chord headings
    // between joints while retaining the exact primary arc inside the block.
    fn offset_position(&self, primary: &TrackFollower, offset: RailOffset) -> DVec3 {
        if offset.x.0 == 0.0 && offset.y.0 == 0.0 {
            return primary.world_position;
        }
        let i = self.index_at(primary.track_position.0);
        let heading = |b: &BlockStart| {
            let step = block_step(b.radius, b.pitch, b.cos_pitch, self.block_length);
            b.yaw - self.anchor_yaw + 0.5 * step.yaw_delta
        };
        let yaw = heading(&self.blocks[i]);
        let next = self.blocks.get(i + 1).map_or(yaw, heading);
        let t = (primary.track_position.0 - i as f64 * self.block_length) / self.block_length;
        let (sin, cos) = (yaw + t * (next - yaw)).sin_cos();
        primary.world_position + DVec3::new(cos * offset.x.0, offset.y.0, -sin * offset.x.0)
    }

    fn build(
        alignment: &TrackAlignment,
        start: f64,
        end: f64,
        block_length: f64,
        turns: &[(TrackPos, AngleRadians)],
        initial_yaw: AngleRadians,
    ) -> Result<Self> {
        let end_ratio = (end / block_length).floor();
        if !end_ratio.is_finite() || end_ratio < 0.0 || end_ratio > 2_000_000.0 {
            return Err(invalid_spline(
                "block length is too small for the integrated range",
            ));
        }
        // One block past the range end is kept: the official cant Hermite
        // interpolation reads the next block's cant value.
        let block_count = end_ratio as usize + 2;

        // Assign authored events to block indices. Official commands are
        // parsed in file order; routing the event lists by block (in authored
        // order inside each block) reproduces "last authored field in the
        // block wins" and keeps unsorted direct API input deterministic.
        let mut curves_by_block: Vec<Vec<(f64, f64)>> = vec![Vec::new(); block_count];
        for event in &alignment.curves {
            if let Some(index) = command_block_index(event.track_pos.0, block_length) {
                if index < block_count {
                    let cant = effective_cant(event.radius, event.cant, alignment.cant_behavior);
                    curves_by_block[index].push((event.radius.0, cant.0));
                }
            }
        }
        let mut pitches_by_block: Vec<Vec<f64>> = vec![Vec::new(); block_count];
        for event in &alignment.pitches {
            if let Some(index) = command_block_index(event.track_pos.0, block_length) {
                if index < block_count {
                    pitches_by_block[index].push(event.permille.0 / 1000.0);
                }
            }
        }

        // Blocks inherit the previous block's state; the last authored event
        // of each field inside a block wins.
        let mut states = vec![BlockState::default(); block_count];
        let mut current = BlockState::default();
        for (index, state) in states.iter_mut().enumerate() {
            for &(radius, cant) in &curves_by_block[index] {
                current.radius = radius;
                current.cant = cant;
            }
            for &pitch in &pitches_by_block[index] {
                current.pitch = pitch;
            }
            *state = current;
        }

        // A turn is a single heading change, not an inherited curvature.
        for &(at, angle) in turns {
            if let Some(block) =
                command_block_index(at.0, block_length).and_then(|i| states.get_mut(i))
            {
                block.turn = angle.0;
            }
        }

        // Official "convert block-based cant into point-based cant" pass,
        // walked backwards over the block array. `states[j - 1]` is still the
        // unprocessed value when `states[j]` is updated, exactly as in C#.
        for index in (1..block_count).rev() {
            let previous = states[index - 1].cant;
            let current = states[index].cant;
            if current == 0.0 {
                states[index].cant = previous;
            } else if previous != 0.0 {
                if previous.signum() == current.signum() {
                    if previous.abs() > current.abs() {
                        states[index].cant = previous;
                    }
                } else {
                    states[index].cant = 0.5 * (current + previous);
                }
            }
        }

        // Walk the block grid with the ApplyRouteData boundary update. The
        // half-angle `a` is applied to the horizontal direction before the
        // chord offset and again afterwards, so block boundaries land exactly
        // on the official arc endpoints.
        let mut blocks = Vec::with_capacity(block_count);
        let mut position = DVec3::ZERO;
        let mut yaw = initial_yaw.0;
        let (mut sin_yaw, mut cos_yaw) = yaw.sin_cos();
        for (index, state) in states.iter().enumerate() {
            if state.turn != 0.0 {
                yaw += state.turn;
                (sin_yaw, cos_yaw) = yaw.sin_cos();
            }
            let cos_pitch = 1.0 / (1.0 + state.pitch * state.pitch).sqrt();
            blocks.push(BlockStart {
                position,
                sin_yaw,
                cos_yaw,
                yaw,
                pitch: state.pitch,
                cos_pitch,
                radius: state.radius,
                cant: state.cant,
            });
            if index + 1 < block_count {
                let step = boundary_step(state.radius, state.pitch, cos_pitch, block_length);
                let mid_sin = sin_yaw * step.cos_a + cos_yaw * step.sin_a;
                let mid_cos = cos_yaw * step.cos_a - sin_yaw * step.sin_a;
                position.x += mid_sin * step.chord;
                position.z += mid_cos * step.chord;
                position.y += step.rise;
                if state.radius != 0.0 {
                    sin_yaw = mid_sin * step.cos_a + mid_cos * step.sin_a;
                    cos_yaw = mid_cos * step.cos_a - mid_sin * step.sin_a;
                    yaw += step.yaw_delta;
                }
            }
        }

        let mut grid = Self {
            block_length,
            blocks,
            anchor_position: DVec3::ZERO,
            anchor_sin_yaw: 0.0,
            anchor_cos_yaw: 1.0,
            anchor_yaw: 0.0,
        };
        // Ranges starting mid-block anchor local world/yaw at the range start,
        // just like the Milestone 1 integrator, while keeping the official
        // block state/cant at that position.
        // Keep the authored heading (and a first-block Track.Turn) when
        // integrating the whole route. Anchoring yaw at zero would cancel it.
        if start > 0.0 {
            let anchor = grid.raw_at(start);
            grid.anchor_position = anchor.position;
            grid.anchor_sin_yaw = anchor.sin_yaw;
            grid.anchor_cos_yaw = anchor.cos_yaw;
            grid.anchor_yaw = anchor.yaw;
        }
        Ok(grid)
    }

    fn index_at(&self, position: f64) -> usize {
        grid_index_at(
            position,
            self.block_length,
            self.blocks.len().saturating_sub(1),
        )
    }

    /// Official `TrackFollower.UpdateAbsolute` evaluation in world coordinates.
    fn raw_at(&self, position: f64) -> RawFollower {
        self.raw_at_index(self.index_at(position), position)
    }

    /// `raw_at` with the containing block index already resolved.
    fn raw_at_index(&self, index: usize, position: f64) -> RawFollower {
        let Some(block) = self.blocks.get(index) else {
            return RawFollower {
                position: DVec3::ZERO,
                sin_yaw: 0.0,
                cos_yaw: 1.0,
                yaw: 0.0,
                pitch: 0.0,
                radius: 0.0,
                cant: 0.0,
            };
        };
        let block_start = index as f64 * self.block_length;
        let db = position - block_start;
        let pitch = block.pitch;
        let radius = block.radius;
        let mut out = RawFollower {
            position: block.position,
            sin_yaw: block.sin_yaw,
            cos_yaw: block.cos_yaw,
            yaw: block.yaw,
            pitch,
            radius,
            cant: block.cant,
        };
        if db == 0.0 {
            return out;
        }

        let step = block_step(radius, pitch, block.cos_pitch, db);
        if radius != 0.0 {
            // Curved block: chord from the block start, evaluated with the
            // block's constant pitch. `block_step` supplies the half-angle
            // rotation and the chord 2|r|sin(b/2) of the official closed form.
            let mid_sin = block.sin_yaw * step.cos_a + block.cos_yaw * step.sin_a;
            let mid_cos = block.cos_yaw * step.cos_a - block.sin_yaw * step.sin_a;
            out.position = DVec3::new(
                block.position.x + step.chord * mid_sin,
                block.position.y + step.rise,
                block.position.z + step.chord * mid_cos,
            );
            out.sin_yaw = mid_sin * step.cos_a + mid_cos * step.sin_a;
            out.cos_yaw = mid_cos * step.cos_a - mid_sin * step.sin_a;
            out.yaw = block.yaw + step.yaw_delta;
        } else {
            // Straight (possibly pitched) block: constant world direction.
            out.position = DVec3::new(
                block.position.x + block.sin_yaw * step.chord,
                block.position.y + step.rise,
                block.position.z + block.cos_yaw * step.chord,
            );
        }

        // Official cant Hermite interpolation with zero tangents; exact block
        // positions keep the block's own cant value.
        if let Some(next) = self.blocks.get(index + 1) {
            let width = (index + 1) as f64 * self.block_length - block_start;
            let t = (db / width).clamp(0.0, 1.0);
            let t2 = t * t;
            let t3 = t2 * t;
            out.cant =
                (2.0 * t3 - 3.0 * t2 + 1.0) * block.cant + (-2.0 * t3 + 3.0 * t2) * next.cant;
        }
        out
    }

    /// Builds a sample in the anchored local frame of the integrated range.
    fn sample_at(&self, position: f64, ground_height: f64) -> SplineSample {
        self.sample_at_index(self.index_at(position), position, ground_height)
    }

    /// `sample_at` with the containing block index already resolved.
    fn sample_at_index(&self, index: usize, position: f64, ground_height: f64) -> SplineSample {
        let raw = self.raw_at_index(index, position);
        let relative = raw.position - self.anchor_position;
        let anchor_sin = self.anchor_sin_yaw;
        let anchor_cos = self.anchor_cos_yaw;
        // Rotate the horizontal plane so the range start points along +Z with
        // +X to the right, matching the Milestone 1 range convention.
        let world_position = DVec3::new(
            anchor_cos * relative.x - anchor_sin * relative.z,
            relative.y,
            anchor_sin * relative.x + anchor_cos * relative.z,
        );
        let yaw = raw.yaw - self.anchor_yaw;
        let sin_yaw = anchor_cos * raw.sin_yaw - anchor_sin * raw.cos_yaw;
        let cos_yaw = anchor_sin * raw.sin_yaw + anchor_cos * raw.cos_yaw;
        SplineSample {
            track_pos: TrackPos(position),
            world_position,
            yaw: AngleRadians(yaw),
            sin_yaw,
            cos_yaw,
            slope: raw.pitch,
            radius: CurveRadius(raw.radius),
            cant: Meters(raw.cant),
            ground_height: Meters(ground_height),
        }
    }
}

/// Official parser block index for a command: `floor(track_pos / L + 0.001)`.
fn command_block_index(position: f64, block_length: f64) -> Option<usize> {
    let index = (position / block_length + 0.001).floor();
    if !index.is_finite() || index < 0.0 || index >= usize::MAX as f64 {
        None
    } else {
        Some(index as usize)
    }
}

/// Largest block index `k` with `k * block_length <= position`.
///
/// Comparison against `k * block_length` (not division) mirrors the official
/// `newTrackPosition >= Element.StartingTrackPosition` check, so positions at
/// exact block boundaries select the new block even when `position / L` rounds
/// slightly below an integer.
fn grid_index_at(position: f64, block_length: f64, max_index: usize) -> usize {
    let ratio = (position / block_length).floor();
    let mut index = if !ratio.is_finite() || ratio <= 0.0 {
        0
    } else if ratio >= max_index as f64 {
        max_index
    } else {
        ratio as usize
    };
    while index < max_index && ((index + 1) as f64) * block_length <= position {
        index = index.saturating_add(1);
    }
    while index > 0 && (index as f64) * block_length > position {
        index = index.saturating_sub(1);
    }
    index
}

/// One official block step, reduced to the half-angle rotation `a`, the chord
/// `c`, the rise `h`, and the unwrapped yaw change (official `2 * a`).
#[derive(Clone, Copy, Debug, Default)]
struct BlockStep {
    sin_a: f64,
    cos_a: f64,
    chord: f64,
    rise: f64,
    yaw_delta: f64,
}

/// Evaluates the official chord / rise / half-angle rotation for a distance
/// `distance` inside a block with constant signed `radius` and `pitch`.
///
/// `cos_pitch` is `1 / sqrt(1 + pitch * pitch)`. The half-angle identity
/// `sqrt(2 r^2 (1 - cos b)) = 2 |r| sin(b / 2)` avoids a `cos` plus a `sqrt`
/// per sample while reproducing the same closed form as `ApplyRouteData` and
/// `TrackFollower.UpdateAbsolute`.
#[inline]
fn block_step(radius: f64, pitch: f64, cos_pitch: f64, distance: f64) -> BlockStep {
    if radius == 0.0 {
        let chord = distance * cos_pitch;
        return BlockStep {
            sin_a: 0.0,
            cos_a: 1.0,
            chord,
            rise: chord * pitch,
            yaw_delta: 0.0,
        };
    }
    let s = distance * cos_pitch;
    let b = s / radius.abs();
    let (sin_half, cos_half) = (0.5 * b).sin_cos();
    let sign = radius.signum();
    BlockStep {
        sin_a: sign * sin_half,
        cos_a: cos_half,
        chord: 2.0 * radius.abs() * sin_half.abs(),
        rise: s * pitch,
        yaw_delta: sign * b,
    }
}

/// `ApplyRouteData` block-boundary step.
///
/// Block-boundary positions use the official
/// `sqrt(2 r^2 (1 - cos b))` chord expression verbatim, so the accumulated
/// world positions reproduce the official parser's rounding; within a block
/// the algebraically equivalent [`block_step`] avoids the cancellation that
/// `1 - cos b` suffers for the small angles of a single block.
#[inline]
fn boundary_step(radius: f64, pitch: f64, cos_pitch: f64, distance: f64) -> BlockStep {
    if radius == 0.0 {
        let chord = distance * cos_pitch;
        return BlockStep {
            sin_a: 0.0,
            cos_a: 1.0,
            chord,
            rise: chord * pitch,
            yaw_delta: 0.0,
        };
    }
    let s = distance * cos_pitch;
    let b = s / radius.abs();
    let a = 0.5 * radius.signum() * b;
    let (sin_a, cos_a) = a.sin_cos();
    let chord = (2.0 * radius * radius * (1.0 - b.cos())).max(0.0).sqrt();
    BlockStep {
        sin_a,
        cos_a,
        chord,
        rise: s * pitch,
        yaw_delta: 2.0 * a,
    }
}

fn validate_options(alignment: &TrackAlignment, options: IntegrationOptions) -> Result<()> {
    let start = options.start.0;
    let end = options.end.0;
    let step = options.step.0;
    if !start.is_finite() || !end.is_finite() || !step.is_finite() {
        return Err(invalid_spline("start, end, and step must be finite"));
    }
    if start < 0.0 {
        return Err(invalid_spline("start track position must be non-negative"));
    }
    if end < start {
        return Err(invalid_spline("end track position must be >= start"));
    }
    if step <= 0.0 {
        return Err(invalid_spline("sampling step must be greater than zero"));
    }
    if !options.block_length.0.is_finite() || options.block_length.0 <= 0.0 {
        return Err(invalid_spline(
            "block length must be finite and greater than zero",
        ));
    }
    if !alignment.gauge.0.is_finite() || alignment.gauge.0 <= 0.0 {
        return Err(invalid_spline(
            "rail gauge must be finite and greater than zero",
        ));
    }
    Ok(())
}

fn validate_event_pos(value: f64, label: &str) -> Result<()> {
    if !value.is_finite() || value < 0.0 {
        return Err(invalid_spline(format!(
            "{label} track position must be finite and non-negative"
        )));
    }
    Ok(())
}

fn validate_finite(value: f64, label: &str) -> Result<()> {
    if !value.is_finite() {
        return Err(invalid_spline(format!("{label} must be finite")));
    }
    Ok(())
}

fn validate_block_events(alignment: &TrackAlignment) -> Result<()> {
    for event in &alignment.curves {
        validate_event_pos(event.track_pos.0, "curve")?;
        validate_finite(event.radius.0, "curve radius")?;
        validate_finite(event.cant.0, "curve cant")?;
    }
    for event in &alignment.pitches {
        validate_event_pos(event.track_pos.0, "pitch")?;
        validate_finite(event.permille.0, "pitch")?;
    }
    for event in &alignment.heights {
        validate_event_pos(event.track_pos.0, "height")?;
        validate_finite(event.height.0, "height")?;
    }
    Ok(())
}

fn invalid_spline(message: impl Into<String>) -> CoreError {
    CoreError::InvalidSpline {
        message: message.into(),
    }
}

/// Adds a normalized default `(0, default)` knot if needed and lets the last
/// event at an equal position win.
fn normalize_pairs(pairs: &mut Vec<(f64, f64)>) {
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
        pairs.push((0.0, 0.0));
    } else if pairs.first().is_some_and(|pair| pair.0 > 0.0) {
        pairs.insert(0, (0.0, 0.0));
    }
}

#[inline]
fn integrate_arc_step(
    world: &mut DVec3,
    yaw: &mut f64,
    sin_yaw: &mut f64,
    cos_yaw: &mut f64,
    radius: f64,
    ds: f64,
    midpoint_slope: f64,
) {
    let horizontal = ds / (1.0 + midpoint_slope * midpoint_slope).sqrt();
    if radius == 0.0 {
        world.x += horizontal * *sin_yaw;
        world.z += horizontal * *cos_yaw;
    } else {
        let theta = horizontal / radius;
        let half = 0.5 * theta;
        let (sin_half, cos_half) = half.sin_cos();
        // Chord direction at the midpoint of the arc, computed by rotating the
        // starting heading by theta/2 without another pair of trig calls.
        let mid_x = *sin_yaw * cos_half + *cos_yaw * sin_half;
        let mid_z = *cos_yaw * cos_half - *sin_yaw * sin_half;
        let chord = 2.0 * sin_half * radius;
        world.x += chord * mid_x;
        world.z += chord * mid_z;
        // Double-angle update of sin/cos(yaw + theta).
        let sin_theta = 2.0 * sin_half * cos_half;
        let cos_theta = cos_half * cos_half - sin_half * sin_half;
        let new_sin = *sin_yaw * cos_theta + *cos_yaw * sin_theta;
        let new_cos = *cos_yaw * cos_theta - *sin_yaw * sin_theta;
        *sin_yaw = new_sin;
        *cos_yaw = new_cos;
        *yaw += theta;
    }
    world.y += midpoint_slope * horizontal;
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CubicKnot {
    x: f64,
    value: f64,
    tangent: f64,
}

/// Shape-preserving piecewise cubic Hermite profile (PCHIP). Tangents are
/// finite-difference harmonic means in monotone runs and zero at extrema,
/// preventing overshoot between cant or gradient control points.
#[derive(Clone, Debug, PartialEq)]
struct CubicProfile {
    knots: Vec<CubicKnot>,
}

impl CubicProfile {
    fn from_pairs(pairs: &[(f64, f64)]) -> Result<Self> {
        let count = pairs.len();
        if count == 0 {
            return Err(invalid_spline("cubic profile requires at least one knot"));
        }
        let mut knots = Vec::with_capacity(count);
        if count == 1 {
            knots.push(CubicKnot {
                x: pairs[0].0,
                value: pairs[0].1,
                tangent: 0.0,
            });
            return Ok(Self { knots });
        }

        let mut widths = Vec::with_capacity(count - 1);
        let mut slopes = Vec::with_capacity(count - 1);
        for pair in pairs.windows(2) {
            let width = pair[1].0 - pair[0].0;
            if !width.is_finite() || width <= 0.0 {
                return Err(invalid_spline(
                    "cubic profile positions must be strictly increasing",
                ));
            }
            widths.push(width);
            slopes.push((pair[1].1 - pair[0].1) / width);
        }

        let mut tangents = vec![0.0; count];
        if count == 2 {
            tangents[0] = slopes[0];
            tangents[1] = slopes[0];
        } else {
            for index in 1..count - 1 {
                let left = slopes[index - 1];
                let right = slopes[index];
                let tangent = if left * right <= 0.0 {
                    0.0
                } else {
                    let w1 = 2.0 * widths[index] + widths[index - 1];
                    let w2 = widths[index] + 2.0 * widths[index - 1];
                    (w1 + w2) / (w1 / left + w2 / right)
                };
                tangents[index] = tangent;
            }
            tangents[0] = pchip_endpoint(widths[0], widths[1], slopes[0], slopes[1]);
            tangents[count - 1] = pchip_endpoint(
                widths[count - 2],
                widths[count - 3],
                slopes[count - 2],
                slopes[count - 3],
            );
        }

        for (index, &(x, value)) in pairs.iter().enumerate() {
            let tangent = tangents[index];
            if !x.is_finite() || !value.is_finite() || !tangent.is_finite() {
                return Err(invalid_spline("cubic profile contains a non-finite value"));
            }
            knots.push(CubicKnot { x, value, tangent });
        }
        Ok(Self { knots })
    }

    fn cursor_for(&self, x: f64) -> usize {
        self.knots
            .partition_point(|knot| knot.x <= x)
            .saturating_sub(1)
            .min(self.knots.len().saturating_sub(1))
    }

    fn eval(&self, x: f64) -> f64 {
        let index = self.cursor_for(x);
        eval_cubic_slice(&self.knots, index, x)
    }

    fn eval_at_cursor(&self, x: f64, cursor: &mut usize) -> f64 {
        let last = self.knots.len().saturating_sub(1);
        while *cursor < last && x >= self.knots.get(*cursor + 1).map_or(f64::INFINITY, |k| k.x) {
            *cursor += 1;
        }
        eval_cubic_slice(&self.knots, *cursor, x)
    }
}

fn pchip_endpoint(h0: f64, h1: f64, d0: f64, d1: f64) -> f64 {
    let mut tangent = ((2.0 * h0 + h1) * d0 - h0 * d1) / (h0 + h1);
    if tangent.signum() != d0.signum() {
        tangent = 0.0;
    } else if d0.signum() != d1.signum() && tangent.abs() > 3.0 * d0.abs() {
        tangent = 3.0 * d0;
    }
    tangent
}

fn eval_cubic_slice(knots: &[CubicKnot], index: usize, x: f64) -> f64 {
    let Some(left) = knots.get(index) else {
        return 0.0;
    };
    let Some(right) = knots.get(index.saturating_add(1)) else {
        return left.value;
    };
    if x <= left.x {
        return left.value;
    }
    if x >= right.x {
        return right.value;
    }
    let width = right.x - left.x;
    if !width.is_finite() || width <= 0.0 {
        return right.value;
    }
    let t = ((x - left.x) / width).clamp(0.0, 1.0);
    let t2 = t * t;
    let t3 = t2 * t;
    (2.0 * t3 - 3.0 * t2 + 1.0) * left.value
        + (t3 - 2.0 * t2 + t) * width * left.tangent
        + (-2.0 * t3 + 3.0 * t2) * right.value
        + (t3 - t2) * width * right.tangent
}

#[derive(Clone, Debug, PartialEq)]
struct LinearProfile {
    xs: Vec<f64>,
    values: Vec<f64>,
}

impl LinearProfile {
    fn from_pairs(pairs: &[(f64, f64)]) -> Result<Self> {
        if pairs.is_empty() {
            return Err(invalid_spline("linear profile requires at least one knot"));
        }
        let mut xs = Vec::with_capacity(pairs.len());
        let mut values = Vec::with_capacity(pairs.len());
        let mut previous = f64::NEG_INFINITY;
        for &(x, value) in pairs {
            if !x.is_finite() || x <= previous || !value.is_finite() {
                return Err(invalid_spline(
                    "linear profile positions must be strictly increasing and finite",
                ));
            }
            xs.push(x);
            values.push(value);
            previous = x;
        }
        Ok(Self { xs, values })
    }

    fn cursor_for(&self, x: f64) -> usize {
        self.xs
            .partition_point(|knot| *knot <= x)
            .saturating_sub(1)
            .min(self.xs.len().saturating_sub(1))
    }

    fn eval(&self, x: f64) -> f64 {
        let index = self.cursor_for(x);
        eval_linear_slice(&self.xs, &self.values, index, x)
    }

    fn eval_at_cursor(&self, x: f64, cursor: &mut usize) -> f64 {
        let last = self.xs.len().saturating_sub(1);
        while *cursor < last && x >= self.xs.get(*cursor + 1).copied().unwrap_or(f64::INFINITY) {
            *cursor += 1;
        }
        eval_linear_slice(&self.xs, &self.values, *cursor, x)
    }
}

fn eval_linear_slice(xs: &[f64], values: &[f64], index: usize, x: f64) -> f64 {
    let Some(&left_x) = xs.get(index) else {
        return 0.0;
    };
    let Some(&left_value) = values.get(index) else {
        return 0.0;
    };
    let Some(&right_x) = xs.get(index.saturating_add(1)) else {
        return left_value;
    };
    let Some(&right_value) = values.get(index.saturating_add(1)) else {
        return left_value;
    };
    if x <= left_x || right_x <= left_x {
        return left_value;
    }
    if x >= right_x {
        return right_value;
    }
    let t = (x - left_x) / (right_x - left_x);
    left_value + (right_value - left_value) * t
}

#[cfg(test)]
mod internal_tests {
    use super::*;

    fn profile(pairs: &[(f64, f64)]) -> Result<CubicProfile> {
        let mut pairs = pairs.to_vec();
        normalize_pairs(&mut pairs);
        CubicProfile::from_pairs(&pairs)
    }

    fn assert_close(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn pchip_preserves_knots_and_does_not_overshoot() -> Result<()> {
        let cubic = profile(&[(0.0, 0.0), (100.0, 50.0), (200.0, 50.0)])?;
        assert_close(cubic.eval(0.0), 0.0, 0.0);
        assert_close(cubic.eval(100.0), 50.0, 1.0e-12);
        assert_close(cubic.eval(200.0), 50.0, 1.0e-12);
        for step in 0..=200 {
            let value = cubic.eval(f64::from(step));
            assert!(
                (-1.0e-12..=50.0 + 1.0e-12).contains(&value),
                "{value} overshot at {step}"
            );
        }
        let midpoint = cubic.eval(50.0);
        assert!(midpoint > 0.0 && midpoint < 50.0);
        assert_close(cubic.eval(150.0), 50.0, 1.0e-12);
        Ok(())
    }

    #[test]
    fn pchip_flat_profile_is_constant() -> Result<()> {
        let mut pairs = vec![(0.0, 3.0), (25.0, 3.0), (50.0, 3.0)];
        normalize_pairs(&mut pairs);
        let cubic = CubicProfile::from_pairs(&pairs)?;
        assert_close(cubic.eval(7.5), 3.0, 1.0e-12);
        assert_close(cubic.eval(80.0), 3.0, 1.0e-12);
        Ok(())
    }

    #[test]
    fn sorted_pairs_last_wins_and_default_anchor() {
        let mut pairs = vec![(50.0, 2.0), (25.0, 1.0), (25.0, 9.0)];
        normalize_pairs(&mut pairs);
        assert_eq!(pairs, vec![(0.0, 0.0), (25.0, 9.0), (50.0, 2.0)]);
    }

    #[test]
    fn linear_profile_interpolates_and_clamps() -> Result<()> {
        let linear = LinearProfile::from_pairs(&[(0.0, 1.0), (100.0, 5.0), (125.0, 5.0)])?;
        assert_close(linear.eval(50.0), 3.0, 1.0e-12);
        assert_close(linear.eval(112.5), 5.0, 1.0e-12);
        assert_close(linear.eval(-3.0), 1.0, 0.0);
        Ok(())
    }

    #[test]
    fn tie_ordering_helper_is_deterministic() {
        let mut values = [2.0_f64, 1.0, 3.0];
        values.sort_by(|a, b| a.total_cmp(b).then(std::cmp::Ordering::Equal));
        assert_eq!(values, [1.0, 2.0, 3.0]);
    }
}
