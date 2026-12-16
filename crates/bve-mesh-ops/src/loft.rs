//! Track-spline lofting: extrude a 2D cross-section along a `bve-core` rail
//! interval using the exact curve, cant, and pitch frames.
//!
//! # Geometry contract
//!
//! Everything produced here lives in openBVE's **native left-handed**
//! coordinates (`+X` right, `+Y` up, `+Z` forward). Positions and normals are
//! `f64`; no renderer handedness conversion or `f32` rounding is applied. This
//! makes lofts over long routes (40–60 km) retain sub-millimetre precision.
//!
//! For every ring, the rectangular frame comes from a
//! [`bve_core::TrackFollower`]: `origin` is the follower's `world_position`,
//! `side` is its `side` (`+X` local), `up` is its `up` (`+Y` local), and
//! `direction` is its forward tangent (`+Z` local, already pitched and yawed).
//! A profile point `(x, y)` maps to
//!
//! ```text
//! world = origin + side * x + up * y
//! ```
//!
//! which is exactly [`bve_core::TrackFollower::local_to_world`] for
//! `(x, y, 0)`. For rail index `0` the origin and orientation come from
//! [`bve_core::TrackSpline::follow`]. For a secondary rail the origin is
//! [`bve_core::TrackSpline::secondary_rail_at`]'s `world_position` (which
//! already includes the rail's lateral/vertical offset) while the orientation
//! comes from that result's `primary` follower. Secondary rails therefore
//! inherit the primary track's exact curve, cant/superelevation, and pitch.
//!
//! # Profile convention
//!
//! A profile is a list of local `(x = right, y = up)` coordinates in metres,
//! each with a texture `u` coordinate. Coordinates and `u` must be finite and
//! every profile segment must have non-zero length.
//!
//! * **Closed profiles** must be ordered counter-clockwise (CCW) in local
//!   `(x, y)` when viewed from the front (looking along `-direction`). The
//!   generated tube then faces outward.
//! * **Open profiles** (walls, platform edges, catenary ribbons) run from
//!   bottom to top or otherwise along the "interior-left" side so that the
//!   generated strip faces the **right-hand side** of the profile tangent.
//!   For a wall from `(0, 0)` to `(0, 2)` on straight track that is `+X`.
//!
//! Side normals are computed analytically in the local 2D frame. For a profile
//! segment `(dx, dy)` the right-hand normal is `(dy, -dx)` normalized; at a
//! shared vertex the unit normals of the two adjacent segments are averaged
//! and renormalized (`(previous + next) / |previous + next|`). Open-profile
//! endpoints use their single adjacent segment. For a closed profile the last
//! segment wraps to the first vertex. The local normal `(nx, ny)` becomes the
//! world normal `side * nx + up * ny`, which is unit length because the frame
//! is orthonormal. In the degenerate case of a 180° cusp whose averaged normal
//! vanishes, the outgoing segment's normal is used.
//!
//! # Side faces and winding
//!
//! For each adjacent ring pair `(i, i + 1)` and each profile segment
//! `(j, j + 1)` the generated quad uses vertex order
//!
//! ```text
//! [ring_i j, ring_i j+1, ring_{i+1} j+1, ring_{i+1} j]
//! ```
//!
//! In openBVE's native left-handed coordinates, and with the algebraic
//! (Newell / cross-product) normal convention used by
//! [`bve_formats::SubMesh::face_normal`], this order yields outward normals for
//! CCW closed profiles and right-of-tangent normals for open profiles.
//! `LoftOptions::double_sided` marks every generated face (sides and caps) as
//! double-sided (`AddFace2` / `Face2`).
//!
//! # UVs
//!
//! * Side vertices: `u` is the profile point's authored `u` converted to
//!   `f64`; `v = (track_pos - start) * v_scale`. `v` is zero at the first ring.
//!   The profile `u` values are emitted **as given**; no seam vertex is
//!   inserted and the closing segment of a closed profile interpolates from
//!   the last authored `u` back to the first authored `u`. Author a repeated
//!   `u` at both ends of a closed profile if a texture wrap seam is wanted.
//! * Cap vertices: `u = (x - min_x) / (max_x - min_x)` and
//!   `v = (max_y - y) / (max_y - min_y)`, so the profile's top edge maps to
//!   `v = 0` (openBVE's texture `v` points down) and `v` spans `0..=1` exactly
//!   for both caps. A closed profile with caps must therefore span a non-zero
//!   width and height.
//!
//! # Sampling and frames
//!
//! Rings are placed at `start`, `start + step * k` (`0 < k`, strictly before
//! `end`), `end`, and the state breaks that the spline itself exposes:
//!
//! * [`bve_core::alignment::IntegrationMode::OpenBveBlock`]: every block
//!   boundary, i.e. every multiple of [`bve_core::TrackSpline::block_length`]
//!   strictly inside `(start, end)`. The block grid guarantees curvature,
//!   cant, and pitch do not change inside a ring interval.
//! * [`bve_core::alignment::IntegrationMode::SmoothPchip`]: sample positions
//!   where the **signed curve radius** changes (curvature events). Pitch,
//!   cant, and height are smooth in this mode and deliberately do not insert
//!   extra rings; a requested `step` is what samples them.
//!
//! The union is sorted and de-duplicated. Pre-integrated grid samples from
//! [`bve_core::TrackSpline::samples`] are **not** copied wholesale, so `step`
//! alone controls ring density: integrating a spline at 1 m does not turn a
//! 5 m loft into a 1 m-dense one, and PCHIP grid re-anchoring after a break
//! does not add phase-shifted rings. Because the step grid covers `(start,
//! end)` and inserted breaks can only shorten a gap, consecutive ring gaps are
//! at most `step` (subject only to floating-point resolution).
//!
//! Every sample must resolve a track frame. A position outside the spline's
//! integrated interval, or a secondary rail whose lifetime does not cover the
//! loft interval, produces [`MeshOpError::InvalidData`] naming the rail and
//! track position.
//!
//! # Caps
//!
//! Caps are available only for closed profiles. They use dedicated vertices so
//! cap normals and UVs never disturb the smooth side normals:
//!
//! * Start cap vertices repeat the first ring's positions with normal
//!   `-start_frame.direction`; end cap vertices repeat the last ring's
//!   positions with normal `+end_frame.direction`.
//! * The start cap is fan-triangulated in reversed profile order
//!   (`[n-1, n-2, n-3], [n-1, n-3, n-4], ...`), and the end cap in profile
//!   order (`[0, 1, 2], [0, 2, 3], ...`). For CCW profiles these wind outward.
//! * Cap vertices are appended after all side vertices, start cap first, then
//!   end cap. A cap's `n - 2` triangles are appended after all side faces, in
//!   the same start-then-end order. Cap vertices are only created when the
//!   corresponding `cap_start` / `cap_end` flag is set.
//!
//! The fan assumes the closed profile is convex and simple. This function does
//! **not** validate convexity, self-intersection, or planarity; callers
//! authoring concave profiles must triangulate caps themselves. A start or end
//! cap face uses the same `double_sided` flag as side faces.
//!
//! # Output
//!
//! The result is a single [`bve_formats::SubMesh`] named `options.name`,
//! holding `options.material.clone()` and `BuilderProvenance` with
//! [`bve_formats::MeshSourceFormat::Generated`]. `Mesh::validate` is run before
//! returning, so the mesh can be handed directly to the `.csv` / `.obj` writers
//! in `bve-formats`.

use bve_core::alignment::IntegrationMode;
use bve_core::{Meters, RailIndex, TrackPos, TrackSpline};
use bve_formats::{BuilderProvenance, Face, Material, Mesh, MeshSourceFormat, SubMesh, Vertex};
use glam::{DVec2, DVec3};

use crate::error::{MeshOpError, Result};
use crate::Vec2;

/// Hard upper bound on the number of rings a single loft may generate.
///
/// This protects against accidental `step` values that would otherwise attempt
/// unbounded allocation (for example a near-zero step over a long route).
const MAX_LOFT_RINGS: usize = 1_000_000;

/// Profile segments shorter than this are treated as zero length.
const MIN_SEGMENT_LENGTH: f64 = 1.0e-12;

/// Averaged adjacent normals shorter than this fall back to one segment.
const MIN_AVERAGED_NORMAL_LENGTH: f64 = 1.0e-12;

/// Configuration for [`loft_track_spline`].
///
/// Build one with [`LoftOptions::new`] and chain the `with_*` methods (or set
/// the public fields directly). See the [module documentation](self) for the
/// profile, winding, UV, and cap conventions.
#[derive(Clone, Debug, PartialEq)]
pub struct LoftOptions {
    /// Rail whose frame carries the cross-section. [`RailIndex::PRIMARY`] (`0`)
    /// is Track 0; higher indices follow secondary rails from `Track.RailStart`.
    pub rail: RailIndex,
    /// First track position sampled, in metres (inclusive).
    pub start: TrackPos,
    /// Last track position sampled, in metres (inclusive). Must be greater than
    /// [`LoftOptions::start`].
    pub end: TrackPos,
    /// Maximum spacing between rings, in metres. Must be finite and positive.
    ///
    /// Block boundaries ([`IntegrationMode::OpenBveBlock`]) or curvature-change
    /// events ([`IntegrationMode::SmoothPchip`]) are inserted in addition, so
    /// actual ring spacing can be smaller than this value. Plain spline grid
    /// samples do not add rings.
    pub step: Meters,
    /// Cross-section vertices as `(local (x = right, y = up), texture u)`.
    ///
    /// Open profiles need at least two points, closed profiles at least three.
    /// See the [module documentation](self) for the winding convention.
    pub profile: Vec<(Vec2, f32)>,
    /// Material assigned to the generated submesh.
    pub material: Material,
    /// Whether the profile is a closed CCW loop rather than an open strip.
    pub closed_profile: bool,
    /// Emit a start cap (closed profiles only). Uses dedicated cap vertices.
    pub cap_start: bool,
    /// Emit an end cap (closed profiles only). Uses dedicated cap vertices.
    pub cap_end: bool,
    /// Whether every generated face is marked double-sided (`AddFace2`).
    pub double_sided: bool,
    /// Scale applied to the along-track UV: `v = (track_pos - start) * v_scale`.
    /// May be zero or negative; it must be finite.
    pub v_scale: f64,
    /// Optional name for the generated submesh / OBJ object.
    pub name: Option<String>,
}

impl LoftOptions {
    /// Creates open-profile loft options with the default sampling step of one
    /// metre, no caps, single-sided faces, `v_scale = 1.0`, and no name.
    ///
    /// Call [`LoftOptions::with_closed_profile`] to loft a closed tube.
    #[must_use]
    pub fn new(
        rail: RailIndex,
        start: TrackPos,
        end: TrackPos,
        profile: Vec<(Vec2, f32)>,
        material: Material,
    ) -> Self {
        Self {
            rail,
            start,
            end,
            step: Meters(1.0),
            profile,
            material,
            closed_profile: false,
            cap_start: false,
            cap_end: false,
            double_sided: false,
            v_scale: 1.0,
            name: None,
        }
    }

    /// Sets the maximum ring spacing in metres.
    #[must_use]
    pub fn with_step(mut self, step: Meters) -> Self {
        self.step = step;
        self
    }

    /// Marks the profile as a closed CCW loop, enabling closed-tube sides and
    /// (with [`LoftOptions::with_caps`]) caps.
    #[must_use]
    pub fn with_closed_profile(mut self) -> Self {
        self.closed_profile = true;
        self
    }

    /// Requests a start and/or end cap. Both flags require a closed profile;
    /// passing `true` for either while `closed_profile` is `false` makes
    /// [`loft_track_spline`] return [`MeshOpError::InvalidData`].
    #[must_use]
    pub fn with_caps(mut self, start: bool, end: bool) -> Self {
        self.cap_start = start;
        self.cap_end = end;
        self
    }

    /// Marks every generated face as double-sided (`AddFace2` / `Face2`).
    #[must_use]
    pub fn with_double_sided(mut self) -> Self {
        self.double_sided = true;
        self
    }

    /// Sets the along-track UV scale (`v = (track_pos - start) * v_scale`).
    #[must_use]
    pub fn with_v_scale(mut self, v_scale: f64) -> Self {
        self.v_scale = v_scale;
        self
    }

    /// Sets the generated submesh / object name.
    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }
}

/// A local orthonormal cross-section frame at one sampled track position.
#[derive(Clone, Copy, Debug)]
struct RingFrame {
    /// World position of the rail origin.
    origin: DVec3,
    /// World direction of local `+X` (right after cant).
    side: DVec3,
    /// World direction of local `+Y` (up after cant and pitch).
    up: DVec3,
    /// World direction of local `+Z` (forward tangent after pitch and yaw).
    direction: DVec3,
}

impl RingFrame {
    /// Maps a local profile point `(x, y)` to native openBVE world coordinates.
    ///
    /// The expression order matches [`bve_core::TrackFollower::local_to_world`]
    /// with `z = 0`, so the result is bit-for-bit the same computation.
    fn point(&self, profile_point: Vec2) -> DVec3 {
        self.origin + self.side * profile_point.x + self.up * profile_point.y
    }

    /// Maps a unit local 2D normal to a unit world normal.
    fn normal(&self, local_normal: Vec2) -> DVec3 {
        self.side * local_normal.x + self.up * local_normal.y
    }
}

/// Validated profile data reused by vertex and cap generation.
struct ProfileGeometry {
    /// Number of profile points.
    point_count: usize,
    /// Number of profile segments (`n` for closed, `n - 1` for open).
    segment_count: usize,
    /// Smooth unit 2D normal at each profile point.
    normals: Vec<Vec2>,
    /// Minimum local `x` across the profile.
    min_x: f64,
    /// Maximum local `x` across the profile.
    max_x: f64,
    /// Minimum local `y` across the profile.
    min_y: f64,
    /// Maximum local `y` across the profile.
    max_y: f64,
}

/// Validates the options and derives the analytic local profile normals.
fn validate_profile(options: &LoftOptions) -> Result<ProfileGeometry> {
    let point_count = options.profile.len();
    if point_count == 0 {
        return Err(MeshOpError::invalid_data(
            "loft profile is empty; at least 2 points are required",
        ));
    }
    if options.closed_profile {
        if point_count < 3 {
            return Err(MeshOpError::invalid_data(format!(
                "closed loft profile needs at least 3 points, got {point_count}"
            )));
        }
    } else if point_count < 2 {
        return Err(MeshOpError::invalid_data(format!(
            "open loft profile needs at least 2 points, got {point_count}"
        )));
    }
    if !options.closed_profile && (options.cap_start || options.cap_end) {
        return Err(MeshOpError::invalid_data(
            "loft caps require a closed profile; non-closed profiles cannot be capped",
        ));
    }

    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for (index, (point, u)) in options.profile.iter().enumerate() {
        if !point.is_finite() {
            return Err(MeshOpError::invalid_data(format!(
                "loft profile point {index} has non-finite coordinates ({}, {})",
                point.x, point.y
            )));
        }
        if !u.is_finite() {
            return Err(MeshOpError::invalid_data(format!(
                "loft profile point {index} has a non-finite u coordinate ({u})"
            )));
        }
        min_x = min_x.min(point.x);
        max_x = max_x.max(point.x);
        min_y = min_y.min(point.y);
        max_y = max_y.max(point.y);
    }

    if (options.cap_start || options.cap_end) && (max_x <= min_x || max_y <= min_y) {
        return Err(MeshOpError::invalid_data(format!(
            "closed loft profile must span a non-zero width and height to generate caps \
             (x {min_x}..{max_x}, y {min_y}..{max_y})"
        )));
    }

    let segment_count = if options.closed_profile {
        point_count
    } else {
        point_count - 1
    };
    let mut segment_normals = Vec::with_capacity(segment_count);
    for segment in 0..segment_count {
        let next_index = (segment + 1) % point_count;
        let start_point = options.profile[segment].0;
        let end_point = options.profile[next_index].0;
        let delta = end_point - start_point;
        let length = delta.length();
        if !length.is_finite() {
            return Err(MeshOpError::invalid_data(format!(
                "loft profile segment {segment} -> {next_index} has a non-finite length"
            )));
        }
        if length < MIN_SEGMENT_LENGTH {
            return Err(MeshOpError::invalid_data(format!(
                "loft profile segment {segment} -> {next_index} has zero length \
                 (shorter than {MIN_SEGMENT_LENGTH} m)"
            )));
        }
        // Right-hand side of the tangent: outward for a CCW closed loop and
        // right-of-tangent for an open strip in openBVE's left-handed frame.
        segment_normals.push(Vec2::new(delta.y, -delta.x) / length);
    }

    let mut normals = Vec::with_capacity(point_count);
    for index in 0..point_count {
        let normal = if options.closed_profile {
            let previous = segment_normals[(index + point_count - 1) % point_count];
            let next = segment_normals[index];
            averaged_normal(previous, next)
        } else if index == 0 {
            segment_normals[0]
        } else if index + 1 == point_count {
            segment_normals[point_count - 2]
        } else {
            averaged_normal(segment_normals[index - 1], segment_normals[index])
        };
        normals.push(normal);
    }

    Ok(ProfileGeometry {
        point_count,
        segment_count,
        normals,
        min_x,
        max_x,
        min_y,
        max_y,
    })
}

/// Averages two unit 2D normals and renormalizes the result.
///
/// A vanishing sum (a 180° cusp) falls back to the outgoing segment normal so
/// the vertex still has a unit normal instead of `NaN`.
fn averaged_normal(previous: Vec2, next: Vec2) -> Vec2 {
    let sum = previous + next;
    let length = sum.length();
    if length.is_finite() && length > MIN_AVERAGED_NORMAL_LENGTH {
        sum / length
    } else {
        next
    }
}

/// Builds the ascending, de-duplicated ring positions for the loft interval.
///
/// Positions are `start`, every `start + step * k` strictly before `end`, `end`,
/// and the state breaks of the spline's integration mode:
///
/// * [`IntegrationMode::OpenBveBlock`]: multiples of the spline's block length
///   strictly inside `(start, end)`;
/// * [`IntegrationMode::SmoothPchip`]: sample positions at which the signed
///   curve radius changes (curvature events).
///
/// Pre-integrated grid samples are not copied, so the loft step alone controls
/// ring density. Inserted breaks only shorten gaps, so every gap stays at most
/// `step` (up to floating-point rounding).
fn ring_positions(spline: &TrackSpline, start: f64, end: f64, step: f64) -> Result<Vec<f64>> {
    let estimated_steps = ((end - start) / step).ceil();
    if !estimated_steps.is_finite() || estimated_steps > MAX_LOFT_RINGS as f64 {
        return Err(MeshOpError::invalid_data(format!(
            "loft step {step} m over {start}..{end} m would exceed the limit of \
             {MAX_LOFT_RINGS} rings"
        )));
    }
    let grid_steps = if estimated_steps <= 0.0 {
        0
    } else {
        estimated_steps as usize
    };

    let mut positions = Vec::with_capacity(grid_steps.saturating_add(2));
    positions.push(start);
    for step_index in 1..=grid_steps {
        let position = start + step * step_index as f64;
        if !position.is_finite() || position <= start {
            // Floating-point saturation: this grid point did not advance. A
            // later one might, so keep scanning until the end is reached.
            continue;
        }
        if position >= end {
            break;
        }
        positions.push(position);
    }
    positions.push(end);

    match spline.mode() {
        IntegrationMode::OpenBveBlock => {
            push_block_boundaries(spline.block_length().0, start, end, &mut positions)?;
        }
        IntegrationMode::SmoothPchip => {
            for pair in spline.samples().windows(2) {
                if let [previous, current] = pair {
                    if previous.radius.0 != current.radius.0 {
                        let position = current.track_pos.0;
                        if position > start && position < end {
                            positions.push(position);
                        }
                    }
                }
            }
        }
    }

    positions.sort_by(f64::total_cmp);
    positions.dedup();

    // The grid guarantees gaps no larger than `step`; inserted block or
    // curvature breaks can only shrink them. Guard the invariant so a future
    // sampling change cannot silently create stretched quads.
    for pair in positions.windows(2) {
        if let [left, right] = pair {
            let gap = right - left;
            let tolerance = step * 1.0e-9 + f64::EPSILON * right.abs().max(1.0) * 8.0;
            if gap > step + tolerance {
                return Err(MeshOpError::invalid_data(format!(
                    "loft sampling produced a {gap} m gap between {left} and {right} m, \
                     which exceeds the requested step of {step} m"
                )));
            }
        }
    }

    Ok(positions)
}

/// Appends every multiple of `block_length` strictly inside `(start, end)`.
///
/// The block grid used by [`IntegrationMode::OpenBveBlock`] is anchored at
/// track position zero, so block boundaries are exactly `k * block_length` for
/// integer `k` (zero and negative multiples included, though track positions
/// are normally non-negative).
fn push_block_boundaries(
    block_length: f64,
    start: f64,
    end: f64,
    positions: &mut Vec<f64>,
) -> Result<()> {
    if !block_length.is_finite() || block_length <= 0.0 {
        // `TrackSpline::integrate` validates this; ignoring a non-positive
        // length keeps the helper total without hiding bad splines.
        return Ok(());
    }
    let first_index = (start / block_length).floor() + 1.0;
    let end_index = (end / block_length).ceil();
    let count = end_index - first_index;
    if !count.is_finite() || count <= 0.0 {
        return Ok(());
    }
    if count > MAX_LOFT_RINGS as f64 {
        return Err(MeshOpError::invalid_data(format!(
            "loft interval {start}..{end} m spans more than {MAX_LOFT_RINGS} blocks \
             of {block_length} m"
        )));
    }
    for offset in 0..count as usize {
        let boundary = (first_index + offset as f64) * block_length;
        if boundary > start && boundary < end {
            positions.push(boundary);
        }
    }
    Ok(())
}

/// Resolves the cross-section frame for one track position on the chosen rail.
fn frame_at(spline: &TrackSpline, rail: RailIndex, position: f64) -> Result<RingFrame> {
    let track_pos = TrackPos(position);
    if rail.is_primary() {
        let follower = spline.follow(track_pos).ok_or_else(|| {
            MeshOpError::invalid_data(format!(
                "track spline has no frame at track position {position} m for primary rail 0 \
                 (integrated range is {}..{} m)",
                spline.start().0,
                spline.end().0
            ))
        })?;
        Ok(RingFrame {
            origin: follower.world_position,
            side: follower.side,
            up: follower.up,
            direction: follower.direction,
        })
    } else {
        let secondary = spline.secondary_rail_at(rail, track_pos).ok_or_else(|| {
            MeshOpError::invalid_data(format!(
                "secondary rail {rail} is undefined at track position {position} m \
                     (rail lifetime or spline range {}..{} m does not cover the loft interval)",
                spline.start().0,
                spline.end().0
            ))
        })?;
        Ok(RingFrame {
            origin: secondary.world_position,
            side: secondary.primary.side,
            up: secondary.primary.up,
            direction: secondary.primary.direction,
        })
    }
}

/// Converts a vertex count into a `u32` face index or returns an actionable
/// error when the loft is too large for the mesh model.
fn mesh_index(value: usize) -> Result<u32> {
    u32::try_from(value).map_err(|_| {
        MeshOpError::invalid_data(format!(
            "loft vertex index {value} does not fit in a u32 face index"
        ))
    })
}

/// Tracks the next free vertex index while building the submesh.
struct IndexCursor {
    next: usize,
}

impl IndexCursor {
    /// Reserves `count` consecutive indices and returns the first one.
    fn take(&mut self, count: usize) -> Result<u32> {
        let first = mesh_index(self.next)?;
        self.next = self.next.checked_add(count).ok_or_else(|| {
            MeshOpError::invalid_data("loft vertex count overflowed addressable memory")
        })?;
        mesh_index(self.next)?;
        Ok(first)
    }
}

/// Lofts a 2D cross-section along `bve_core` track frames.
///
/// The profile is extruded between `options.start` and `options.end` on
/// `options.rail`, producing one [`bve_formats::SubMesh`] in native openBVE
/// left-handed coordinates. All positions and normals are `f64`; `f64` frames
/// are evaluated at every ring, so long-route geometry keeps millimetre
/// precision until the GPU boundary.
///
/// # Errors
///
/// Returns [`MeshOpError::InvalidData`] when:
///
/// * `start`/`end` are non-finite or `end <= start`;
/// * `step` is non-finite or not positive, or the interval would need more than
///   one million rings;
/// * the profile is empty, too short for its open/closed mode, contains a
///   non-finite coordinate or `u`, has a zero-length segment, or requests caps
///   while open;
/// * `v_scale` is non-finite;
/// * a closed profile with caps has zero width or height;
/// * a sampled position has no track frame (outside the spline interval) or the
///   requested secondary rail is undefined there;
/// * the generated mesh fails [`bve_formats::Mesh::validate`].
///
/// # Conventions
///
/// See the [module documentation](self) for the frame mapping, profile winding,
/// smooth-normal formula, quad vertex order, cap layout, and UV formulas.
///
/// # Example
///
/// ```ignore
/// use bve_core::{Meters, RailIndex, TrackAlignment, TrackPos};
/// use bve_formats::Material;
/// use bve_mesh_ops::loft::{LoftOptions, loft_track_spline};
/// use glam::DVec2;
///
/// let spline = TrackAlignment::new().integrate_to(TrackPos(10.0))?;
/// let options = LoftOptions::new(
///     RailIndex::PRIMARY,
///     TrackPos(0.0),
///     TrackPos(10.0),
///     vec![(DVec2::new(0.0, 0.0), 0.0), (DVec2::new(0.0, 2.0), 1.0)],
///     Material::default(),
/// )
/// .with_step(Meters(1.0));
/// let mesh = loft_track_spline(&spline, &options)?;
/// assert_eq!(mesh.vertex_count(), 22);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn loft_track_spline(spline: &TrackSpline, options: &LoftOptions) -> Result<Mesh> {
    let start = options.start.0;
    let end = options.end.0;
    let step = options.step.0;

    if !start.is_finite() {
        return Err(MeshOpError::invalid_data(format!(
            "loft start must be finite, got {start}"
        )));
    }
    if !end.is_finite() {
        return Err(MeshOpError::invalid_data(format!(
            "loft end must be finite, got {end}"
        )));
    }
    if end <= start {
        return Err(MeshOpError::invalid_data(format!(
            "loft end must be greater than start (start {start} m, end {end} m)"
        )));
    }
    if !step.is_finite() || step <= 0.0 {
        return Err(MeshOpError::invalid_data(format!(
            "loft step must be finite and greater than zero, got {step} m"
        )));
    }
    if !options.v_scale.is_finite() {
        return Err(MeshOpError::invalid_data(format!(
            "loft v_scale must be finite, got {}",
            options.v_scale
        )));
    }

    let profile = validate_profile(options)?;
    let point_count = profile.point_count;
    let segment_count = profile.segment_count;

    let positions = ring_positions(spline, start, end, step)?;
    let ring_count = positions.len();
    if ring_count < 2 {
        return Err(MeshOpError::invalid_data(format!(
            "loft sampling produced {ring_count} ring(s); at least two are required"
        )));
    }

    let mut frames = Vec::with_capacity(ring_count);
    for &position in &positions {
        frames.push(frame_at(spline, options.rail, position)?);
    }

    let cap_count = usize::from(options.cap_start) + usize::from(options.cap_end);
    let side_vertex_count = ring_count.checked_mul(point_count).ok_or_else(|| {
        MeshOpError::invalid_data("loft vertex count overflowed addressable memory")
    })?;
    let cap_vertex_count = cap_count.checked_mul(point_count).ok_or_else(|| {
        MeshOpError::invalid_data("loft cap vertex count overflowed addressable memory")
    })?;
    let total_vertex_count = side_vertex_count
        .checked_add(cap_vertex_count)
        .ok_or_else(|| {
            MeshOpError::invalid_data("loft vertex count overflowed addressable memory")
        })?;
    if total_vertex_count > u32::MAX as usize {
        return Err(MeshOpError::invalid_data(format!(
            "loft would generate {total_vertex_count} vertices, which exceeds the u32 face-index limit"
        )));
    }

    let side_face_count = (ring_count - 1).checked_mul(segment_count).ok_or_else(|| {
        MeshOpError::invalid_data("loft face count overflowed addressable memory")
    })?;
    let cap_face_count = cap_count
        .checked_mul(point_count.saturating_sub(2))
        .ok_or_else(|| {
            MeshOpError::invalid_data("loft cap face count overflowed addressable memory")
        })?;
    let total_face_count = side_face_count.checked_add(cap_face_count).ok_or_else(|| {
        MeshOpError::invalid_data("loft face count overflowed addressable memory")
    })?;

    let double_sided = options.double_sided;
    let v_scale = options.v_scale;

    let mut vertices = Vec::with_capacity(total_vertex_count);
    let mut faces = Vec::with_capacity(total_face_count);

    // Side vertices: one full cross-section per ring, in ring order followed by
    // profile order. Their smooth normals come from the analytic profile
    // normals rotated into each ring's frame.
    for (ring_index, &position) in positions.iter().enumerate() {
        let frame = &frames[ring_index];
        let v = (position - start) * v_scale;
        for (profile_index, &(local_point, u)) in options.profile.iter().enumerate() {
            let world_point = frame.point(local_point);
            let local_normal = profile.normals[profile_index];
            let world_normal = frame.normal(local_normal);
            let length = world_normal.length();
            if !world_normal.is_finite() || length <= 0.5 {
                return Err(MeshOpError::invalid_data(format!(
                    "failed to build a unit side normal at track position {position} m \
                     (profile point {profile_index})"
                )));
            }
            vertices.push(Vertex::with_attributes(
                world_point,
                world_normal / length,
                DVec2::new(f64::from(u), v),
            ));
        }
    }

    // Side faces: quads in `[ring_i j, ring_i j+1, ring_{i+1} j+1, ring_{i+1} j]`
    // order. For a closed profile the last segment wraps from n-1 back to 0.
    for ring_index in 0..ring_count - 1 {
        for profile_index in 0..segment_count {
            let next_profile_index = if profile_index + 1 == point_count {
                0
            } else {
                profile_index + 1
            };
            let a = mesh_index(ring_index * point_count + profile_index)?;
            let b = mesh_index(ring_index * point_count + next_profile_index)?;
            let c = mesh_index((ring_index + 1) * point_count + next_profile_index)?;
            let d = mesh_index((ring_index + 1) * point_count + profile_index)?;
            faces.push(Face {
                indices: vec![a, b, c, d],
                double_sided,
            });
        }
    }

    let mut cursor = IndexCursor {
        next: side_vertex_count,
    };
    let start_cap_base = if options.cap_start {
        Some(cursor.take(point_count)?)
    } else {
        None
    };
    let end_cap_base = if options.cap_end {
        Some(cursor.take(point_count)?)
    } else {
        None
    };

    let width = profile.max_x - profile.min_x;
    let height = profile.max_y - profile.min_y;

    if let Some(base) = start_cap_base {
        let frame = frames.first().ok_or_else(|| {
            MeshOpError::invalid_data("loft has no start frame for the start cap")
        })?;
        for &(local_point, _) in &options.profile {
            let u = (local_point.x - profile.min_x) / width;
            let v = (profile.max_y - local_point.y) / height;
            vertices.push(Vertex::with_attributes(
                frame.point(local_point),
                -frame.direction,
                DVec2::new(u, v),
            ));
        }
        // Reversed profile order fanned from its first vertex (profile point
        // n-1): [n-1, n-2, n-3], [n-1, n-3, n-4], ..., [n-1, 1, 0].
        let base_index = usize::try_from(base)
            .map_err(|_| MeshOpError::invalid_data("start cap base index does not fit in usize"))?;
        for fan in 1..point_count - 1 {
            faces.push(Face {
                indices: vec![
                    mesh_index(base_index + (point_count - 1))?,
                    mesh_index(base_index + (point_count - 1 - fan))?,
                    mesh_index(base_index + (point_count - 2 - fan))?,
                ],
                double_sided,
            });
        }
    }

    if let Some(base) = end_cap_base {
        let frame = frames
            .last()
            .ok_or_else(|| MeshOpError::invalid_data("loft has no end frame for the end cap"))?;
        for &(local_point, _) in &options.profile {
            let u = (local_point.x - profile.min_x) / width;
            let v = (profile.max_y - local_point.y) / height;
            vertices.push(Vertex::with_attributes(
                frame.point(local_point),
                frame.direction,
                DVec2::new(u, v),
            ));
        }
        // Profile order fanned from vertex 0: [0, 1, 2], [0, 2, 3], ...
        let base_index = usize::try_from(base)
            .map_err(|_| MeshOpError::invalid_data("end cap base index does not fit in usize"))?;
        for fan in 1..point_count - 1 {
            faces.push(Face {
                indices: vec![
                    mesh_index(base_index)?,
                    mesh_index(base_index + fan)?,
                    mesh_index(base_index + fan + 1)?,
                ],
                double_sided,
            });
        }
    }

    let mut submesh = SubMesh::new(options.name.clone());
    submesh.vertices = vertices;
    submesh.faces = faces;
    submesh.material = options.material.clone();
    submesh.provenance = BuilderProvenance {
        builder_index: 0,
        material_index: 0,
        source_format: MeshSourceFormat::Generated,
        source_path: None,
        first_line: 0,
        last_line: 0,
    };

    let mesh = Mesh::from_submeshes(vec![submesh]);
    mesh.validate().map_err(|message| {
        MeshOpError::invalid_data(format!("generated loft mesh failed validation: {message}"))
    })?;
    Ok(mesh)
}

/// Slice world geometry into point-attachment local meshes ready for native FreeObj placement.
pub fn loft_blocks(
    spline: &TrackSpline,
    options: &LoftOptions,
    length: Meters,
) -> Result<Vec<(TrackPos, Mesh)>> {
    if !length.0.is_finite()
        || length.0 <= 0.
        || options.end.0 <= options.start.0
        || (options.end.0 - options.start.0) / length.0 > 10000.
    {
        return Err(crate::MeshOpError::invalid_data("invalid slice interval"));
    }
    let mut start = options.start;
    let mut output = vec![];
    while start.0 < options.end.0 {
        let mut slice = options.clone();
        slice.start = start;
        slice.end = TrackPos((start.0 + length.0).min(options.end.0));
        if slice.end.0 <= start.0 {
            return Err(crate::MeshOpError::invalid_data("non-advancing slice"));
        }
        let inverse = spline
            .attachment_frame(slice.rail, start)
            .ok_or_else(|| crate::MeshOpError::invalid_data("inactive track"))?
            .inverse();
        let mut mesh = loft_track_spline(spline, &slice)?;
        for sub in &mut mesh.submeshes {
            for v in &mut sub.vertices {
                v.position = inverse.transform_point3(v.position);
                v.normal = inverse.transform_vector3(v.normal);
            }
        }
        output.push((start, mesh));
        start = slice.end;
    }
    Ok(output)
}
