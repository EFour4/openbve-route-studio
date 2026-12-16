//! `f64` camera state, native left-handed view rays, and right-handed render
//! matrices for the openBVE editor viewport.
//!
//! # Coordinate contract
//!
//! Camera positions, targets, and bases stay in openBVE's native left-handed
//! world: `+X` right, `+Y` up, `+Z` forward. Positive yaw turns from `+Z`
//! toward `+X` (clockwise seen from above) and positive pitch climbs toward
//! `+Y`. The pose basis is
//!
//! ```text
//! forward = (sin(yaw) * cos(pitch), sin(pitch), cos(yaw) * cos(pitch))
//! right   = world_up.cross(forward).normalize()  // (cos(yaw), 0, -sin(yaw))
//! up      = forward.cross(right)                 // tilts backward for +pitch
//! ```
//!
//! # Handedness bridge
//!
//! Rendering uses right-handed `wgpu`/`glam` conventions. The conversion is a
//! pure Z reflection at the render boundary; no domain data is ever mirrored:
//!
//! ```text
//! S = diag(1, 1, -1)
//! eye_rh = S * position,  forward_rh = S * forward,  up_rh = S * up
//! view        = look_to_rh(eye_rh, eye_rh + forward_rh, up_rh)
//! projection  = perspective_rh(fov_y, aspect, near, far)  // Y-up, NDC z in [0, 1]
//! view_projection = projection * view
//! clip        = view_projection * (S * native_world_point, 1)
//! ```
//!
//! The reflection keeps native `+X` screen-right and native `+Y` screen-up,
//! so nothing is mirrored. [`CameraPose::view_matrix_rh`] and
//! [`CameraPose::view_projection_rh`] consume **render-space** positions,
//! i.e. native points after `z_render = -z_bve` is applied at upload, just
//! like the `wgpu` vertex stream. Picking and long-range precision use the
//! native `f64` pose directly ([`CameraPose::pixel_ray`],
//! [`CameraPose::world_direction_to_ndc`], and
//! [`CameraPose::world_point_to_pixel`]); the `f32` matrices are for GPU
//! upload only and must not be round-tripped to recover pick rays at 45 km.
//!
//! # `glam` 0.34 note
//!
//! `glam` 0.34 removed the inherent `DMat4::look_to_rh` and
//! `Mat4::perspective_rh` helpers. This module calls their direct
//! replacements, `glam::dcamera::rh::view::look_to_mat4` and
//! `glam::camera::rh::proj::directx::perspective` (right-handed, Y-up,
//! NDC z in `[0, 1]`, the `wgpu` convention).

use std::f64::consts::FRAC_PI_3;

use bve_core::{RailIndex, TrackPos, TrackSpline};
use glam::camera::rh::proj::directx;
use glam::dcamera::rh::view;
use glam::{DVec2, DVec3, Mat4};

use crate::geom::Ray;

/// Default vertical field of view, 60 degrees in radians.
pub const DEFAULT_FOV_Y_RAD: f64 = FRAC_PI_3;
/// Default near clip distance in metres.
pub const DEFAULT_NEAR: f64 = 0.15;
/// Default far clip distance in metres.
pub const DEFAULT_FAR: f64 = 120_000.0;
/// Largest pitch magnitude accepted by the camera helpers, in radians
/// (about 85.9 degrees). It keeps the view basis away from the vertical
/// singularity and matches the free-fly controller limit.
pub const MAX_PITCH_RAD: f64 = 1.5;
/// Smallest orbit distance from the target, in metres.
pub const MIN_ORBIT_DISTANCE: f64 = 0.1;

/// Smallest vertical field of view accepted by lens sanitization.
const MIN_FOV_Y_RAD: f64 = 1.0e-3;
/// Largest vertical field of view accepted by lens sanitization.
const MAX_FOV_Y_RAD: f64 = std::f64::consts::PI - 1.0e-3;
/// Smallest positive near plane accepted by lens sanitization.
const MIN_NEAR: f64 = 1.0e-4;
/// Largest near plane accepted by lens sanitization.
const MAX_NEAR: f64 = 1.0e6;
/// Smallest aspect ratio accepted by projection and picking helpers.
const MIN_ASPECT: f64 = 1.0e-4;
/// Largest aspect ratio accepted by projection and picking helpers.
const MAX_ASPECT: f64 = 1.0e4;
/// Smallest forward vector length treated as a usable direction.
const MIN_FORWARD_LENGTH: f64 = 1.0e-9;
/// Smallest sine of the angle between forward and the up hint that still
/// yields a well-conditioned basis.
const MIN_RIGHT_LENGTH: f64 = 1.0e-8;

/// Cab camera eye height above the rail, in metres.
const CAB_EYE_HEIGHT: f64 = 2.4;
/// Cab camera eye offset forward of the rail, in metres.
const CAB_EYE_FORWARD: f64 = 0.2;
/// Chase camera distance behind the rail, in metres.
const CHASE_BACK: f64 = 27.0;
/// Chase camera height above the rail, in metres.
const CHASE_EYE_HEIGHT: f64 = 9.0;
/// Chase camera target distance ahead of the rail, in metres.
const CHASE_TARGET_AHEAD: f64 = 12.0;
/// Chase camera target height above the rail, in metres.
const CHASE_TARGET_HEIGHT: f64 = 2.0;

/// Which camera controller drives the viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraMode {
    /// The camera follows the track spline at the active track position.
    TrackFollow,
    /// A free-flying camera controlled by yaw, pitch, and movement input.
    FreeFly,
    /// A camera orbiting a target point at a fixed distance.
    Orbit,
}

/// Which track-follow view is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackView {
    /// Driver's-eye view just above the rail.
    Cab,
    /// Third-person chase view behind and above the rail.
    Chase,
}

/// A fully resolved camera pose in native openBVE left-handed `f64` world.
///
/// `forward`, `up`, and `right` form an orthonormal basis; `right` is
/// `up.cross(forward)` and `up` is `forward.cross(right)`. `fov_y`, `near`,
/// and `far` are sanitized to finite, usable values by every constructor and
/// are always in radians/metres respectively.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraPose {
    /// World-space eye position in native openBVE left-handed coordinates.
    pub position: DVec3,
    /// Unit view direction in native left-handed world coordinates.
    pub forward: DVec3,
    /// Unit camera up vector in native left-handed world coordinates.
    pub up: DVec3,
    /// Unit camera right vector in native left-handed world coordinates.
    pub right: DVec3,
    /// Vertical field of view in radians.
    pub fov_y: f64,
    /// Near clip distance in metres.
    pub near: f64,
    /// Far clip distance in metres.
    pub far: f64,
}

impl CameraPose {
    /// Builds a native left-handed pose from a position, yaw, and pitch.
    ///
    /// Positive yaw turns from `+Z` toward `+X`; positive pitch climbs toward
    /// `+Y`. This constructor never fails: non-finite positions become
    /// [`DVec3::ZERO`], non-finite angles fall back to zero, pitch is clamped
    /// to [`MAX_PITCH_RAD`], and invalid lens values are sanitized (see
    /// [`CameraPose::projection_matrix_rh`]).
    #[must_use]
    pub fn from_yaw_pitch(
        position: DVec3,
        yaw_rad: f64,
        pitch_rad: f64,
        fov_y: f64,
        near: f64,
        far: f64,
    ) -> Self {
        let yaw = finite_or(yaw_rad, 0.0);
        let pitch = clamp_pitch(pitch_rad);
        let (sin_yaw, cos_yaw) = yaw.sin_cos();
        let (sin_pitch, cos_pitch) = pitch.sin_cos();
        let forward = DVec3::new(sin_yaw * cos_pitch, sin_pitch, cos_yaw * cos_pitch);
        // `world_up.cross(forward).normalize()` for |pitch| < pi/2; written
        // directly so the basis stays exact at the clamped pitch limits.
        let right = DVec3::new(cos_yaw, 0.0, -sin_yaw);
        let up = forward.cross(right);
        let (fov_y, near, far) = sanitize_lens(fov_y, near, far);
        Self {
            position: if position.is_finite() {
                position
            } else {
                DVec3::ZERO
            },
            forward,
            up,
            right,
            fov_y,
            near,
            far,
        }
    }

    /// Builds an orthonormal native left-handed pose from a forward vector
    /// and an up hint.
    ///
    /// The basis is orthonormalized as `right = up_hint.cross(forward)` and
    /// `up = forward.cross(right)`; this is the same basis that
    /// [`CameraPose::view_matrix_rh`] derives, so the given up hint (for
    /// example cant-rolled track up) is preserved as the camera roll.
    ///
    /// Returns `None` when the position is non-finite, when `forward` or `up`
    /// is non-finite or zero length, or when the up hint is parallel to
    /// `forward`.
    #[must_use]
    pub fn from_basis(
        position: DVec3,
        forward: DVec3,
        up: DVec3,
        fov_y: f64,
        near: f64,
        far: f64,
    ) -> Option<Self> {
        if !position.is_finite() {
            return None;
        }
        let (forward, right, up) = basis_from_forward_up(forward, up)?;
        let (fov_y, near, far) = sanitize_lens(fov_y, near, far);
        Some(Self {
            position,
            forward,
            up,
            right,
            fov_y,
            near,
            far,
        })
    }

    /// Returns whether every pose field is finite.
    #[must_use]
    pub fn is_finite(&self) -> bool {
        self.position.is_finite()
            && self.forward.is_finite()
            && self.up.is_finite()
            && self.right.is_finite()
            && self.fov_y.is_finite()
            && self.near.is_finite()
            && self.far.is_finite()
    }

    /// Builds the right-handed view matrix for the `wgpu`/`glam` render
    /// boundary.
    ///
    /// Native left-handed world vectors are reflected through
    /// `S = diag(1, 1, -1)` (`z_render = -z_bve`) before the right-handed
    /// look-to is built in `f64`; only the final matrix is rounded to `f32`.
    /// View space is Y-up with the camera looking down `-Z`, and native `+X`
    /// maps to view `+X`, so nothing is mirrored.
    ///
    /// The returned matrix consumes **render-space** positions: apply the same
    /// `S` reflection (negate Z) to a native world point before transforming
    /// it, exactly as the renderer does when uploading geometry. To project a
    /// native left-handed point without reflection, use
    /// [`CameraPose::world_direction_to_ndc`] or
    /// [`CameraPose::world_point_to_pixel`].
    #[must_use]
    pub fn view_matrix_rh(&self) -> Mat4 {
        let eye_rh = reflect_z(self.position);
        let forward_rh = reflect_z(self.forward);
        let up_rh = reflect_z(self.up);
        view::look_to_mat4(eye_rh, forward_rh, up_rh).as_mat4()
    }

    /// Builds the right-handed perspective projection matrix for `wgpu`.
    ///
    /// Produces Y-up clip space with NDC depth in `[0, 1]` (near maps to 0,
    /// far maps to 1), matching `wgpu` and the former
    /// `Mat4::perspective_rh`. A zero, negative, or non-finite aspect ratio
    /// falls back to 1.0; valid aspects are clamped to `[1e-4, 1e4]`. Invalid
    /// lens values in the pose are sanitized the same way as in the
    /// constructors.
    #[must_use]
    pub fn projection_matrix_rh(&self, aspect: f64) -> Mat4 {
        // `unwrap_or` is the safe fallback here; only `.unwrap()`/`.expect()`
        // are denied by the workspace lints.
        let aspect = valid_aspect(aspect).unwrap_or(1.0);
        let fov_y = sanitize_fov_y(self.fov_y);
        let (near, far) = sanitize_depth_range(self.near, self.far);
        directx::perspective(fov_y as f32, aspect as f32, near as f32, far as f32)
    }

    /// Returns `projection_matrix_rh(aspect) * view_matrix_rh()`.
    ///
    /// Like the view matrix, this consumes render-space positions
    /// (`z_render = -z_bve`), and the resulting clip space is Y-up with depth
    /// in `[0, 1]` (`w = depth` for points in front of the eye).
    #[must_use]
    pub fn view_projection_rh(&self, aspect: f64) -> Mat4 {
        self.projection_matrix_rh(aspect) * self.view_matrix_rh()
    }

    /// Casts a `f64` native left-handed world ray through a pixel.
    ///
    /// `pixel` uses a top-left origin and may be fractional; `viewport` is the
    /// full viewport size in pixels. The ray origin is the camera position and
    /// the direction is
    /// `forward + right * (ndc_x * aspect * tan(fov_y / 2)) + up * (ndc_y * tan(fov_y / 2))`,
    /// normalized, exactly inverting the rendered projection. This stays in
    /// `f64` so picks remain accurate at 45 km route coordinates.
    ///
    /// Returns `None` for a non-finite pixel or viewport, a viewport with a
    /// non-positive width or height, a non-finite position, an unusable pose
    /// basis, or a non-finite direction.
    #[must_use]
    pub fn pixel_ray(&self, pixel: DVec2, viewport: DVec2) -> Option<Ray> {
        if !pixel.is_finite()
            || !viewport.is_finite()
            || viewport.x <= 0.0
            || viewport.y <= 0.0
            || !self.position.is_finite()
        {
            return None;
        }
        let aspect = valid_aspect(viewport.x / viewport.y)?;
        let (forward, right, up) = basis_from_forward_up(self.forward, self.up)?;
        let fov_y = sanitize_fov_y(self.fov_y);
        let tan_half = (fov_y * 0.5).tan();
        if !tan_half.is_finite() || tan_half <= 0.0 {
            return None;
        }
        let ndc_x = pixel.x / viewport.x * 2.0 - 1.0;
        let ndc_y = 1.0 - pixel.y / viewport.y * 2.0;
        let direction = forward + right * (ndc_x * aspect * tan_half) + up * (ndc_y * tan_half);
        Ray::new(self.position, direction)
    }

    /// Projects a native left-handed world-space point along its view ray into
    /// normalized device coordinates.
    ///
    /// NDC is Y-up in `[-1, 1]`; a point at the same NDC as the rendered
    /// projection sits on the same pixel. Returns `None` for non-finite input,
    /// a non-positive/non-finite aspect ratio, a point at or behind the eye,
    /// or an unusable pose basis. Aspect ratios are clamped exactly as in
    /// [`CameraPose::projection_matrix_rh`].
    #[must_use]
    pub fn world_direction_to_ndc(&self, world_point: DVec3, aspect: f64) -> Option<DVec2> {
        if !world_point.is_finite() || !self.position.is_finite() {
            return None;
        }
        let aspect = valid_aspect(aspect)?;
        let (forward, right, up) = basis_from_forward_up(self.forward, self.up)?;
        let fov_y = sanitize_fov_y(self.fov_y);
        let tan_half = (fov_y * 0.5).tan();
        if !tan_half.is_finite() || tan_half <= 0.0 {
            return None;
        }
        let relative = world_point - self.position;
        let depth = relative.dot(forward);
        if !depth.is_finite() || depth <= 0.0 {
            return None;
        }
        let ndc_x = relative.dot(right) / (depth * aspect * tan_half);
        let ndc_y = relative.dot(up) / (depth * tan_half);
        if ndc_x.is_finite() && ndc_y.is_finite() {
            Some(DVec2::new(ndc_x, ndc_y))
        } else {
            None
        }
    }

    /// Projects a native left-handed world-space point to a top-left-origin
    /// pixel coordinate.
    ///
    /// This is the inverse pairing of [`CameraPose::pixel_ray`] for
    /// [`CameraPose::world_point_to_pixel`] -> [`CameraPose::pixel_ray`]
    /// round-trips in `f64`. Returns `None` whenever
    /// [`CameraPose::world_direction_to_ndc`] fails or the viewport is
    /// non-finite/non-positive.
    #[must_use]
    pub fn world_point_to_pixel(&self, world_point: DVec3, viewport: DVec2) -> Option<DVec2> {
        if !viewport.is_finite() || viewport.x <= 0.0 || viewport.y <= 0.0 {
            return None;
        }
        let ndc = self.world_direction_to_ndc(world_point, viewport.x / viewport.y)?;
        let pixel = DVec2::new(
            (ndc.x + 1.0) * 0.5 * viewport.x,
            (1.0 - ndc.y) * 0.5 * viewport.y,
        );
        pixel.is_finite().then_some(pixel)
    }
}

/// Free-fly camera state in native left-handed world coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeFlyState {
    /// World-space eye position.
    pub position: DVec3,
    /// Yaw in radians; positive turns from `+Z` toward `+X`.
    pub yaw: f64,
    /// Pitch in radians; positive climbs toward `+Y`.
    pub pitch: f64,
}

/// Orbit camera state: a target, distance, and look-from yaw/pitch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitState {
    /// Point the camera looks at.
    pub target: DVec3,
    /// Distance from the target in metres; must be positive.
    pub distance: f64,
    /// Yaw of the eye offset around the target in radians.
    pub yaw: f64,
    /// Pitch of the eye offset around the target in radians.
    pub pitch: f64,
}

/// Track-follow camera state: a track position, rail, and view kind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrackCameraState {
    /// Along-track distance in metres.
    pub track_pos: f64,
    /// Rail to follow; [`RailIndex::PRIMARY`] (0) follows Track 0.
    pub rail: RailIndex,
    /// Cab or chase view.
    pub view: TrackView,
}

/// Builds the free-fly pose for `state`.
///
/// The eye is `state.position`; orientation comes from `state.yaw` and
/// `state.pitch` with the standard native left-handed basis. Pitch is clamped
/// to `[-MAX_PITCH_RAD, MAX_PITCH_RAD]`, non-finite angles fall back to zero,
/// and a non-finite position becomes [`DVec3::ZERO`].
#[must_use]
pub fn free_fly_pose(state: &FreeFlyState, fov_y: f64, near: f64, far: f64) -> CameraPose {
    let yaw = finite_or(state.yaw, 0.0);
    let pitch = clamp_pitch(state.pitch);
    let position = if state.position.is_finite() {
        state.position
    } else {
        DVec3::ZERO
    };
    CameraPose::from_yaw_pitch(position, yaw, pitch, fov_y, near, far)
}

/// Builds the orbit pose for `state`: the eye sits `distance` metres from
/// `state.target` at the given yaw/pitch offset, looks at the target, and uses
/// world `+Y` as the up hint.
///
/// Returns `None` when the target is non-finite, or when the distance is
/// non-finite or non-positive. Positive distances below
/// [`MIN_ORBIT_DISTANCE`] are clamped to that minimum; pitch is clamped to
/// `[-MAX_PITCH_RAD, MAX_PITCH_RAD]` and non-finite angles fall back to zero.
#[must_use]
pub fn orbit_pose(state: &OrbitState, fov_y: f64, near: f64, far: f64) -> Option<CameraPose> {
    if !state.target.is_finite() || !state.distance.is_finite() || state.distance <= 0.0 {
        return None;
    }
    let distance = state.distance.max(MIN_ORBIT_DISTANCE);
    let yaw = finite_or(state.yaw, 0.0);
    let pitch = clamp_pitch(state.pitch);
    let offset = yaw_pitch_direction(yaw, pitch) * distance;
    let eye = state.target + offset;
    CameraPose::from_basis(eye, state.target - eye, DVec3::Y, fov_y, near, far)
}

/// Builds the cab or chase pose that follows `state.rail` at
/// `state.track_pos`.
///
/// The rail frame is sampled with [`TrackSpline::secondary_rail_at`], so rail
/// `0` follows Track 0 and secondary rails inherit the primary spline's
/// curvature, pitch, and cant roll. The cab eye sits `2.4 m` above and `0.2 m`
/// ahead of the rail, looking along the primary direction with the primary up
/// vector. The chase eye sits `27 m` behind and `9 m` above the rail, looking
/// at a target `12 m` ahead and `2 m` above the rail, with the primary up hint
/// orthonormalized so cant roll is preserved.
///
/// Returns `None` when the spline cannot sample the rail at the requested
/// position (non-finite or out-of-range `track_pos`, or an unknown/inactive
/// secondary rail) or when the resulting basis is degenerate.
#[must_use]
pub fn track_follow_pose(
    spline: &TrackSpline,
    state: &TrackCameraState,
    fov_y: f64,
    near: f64,
    far: f64,
) -> Option<CameraPose> {
    let rail = spline.secondary_rail_at(state.rail, TrackPos(state.track_pos))?;
    let primary = rail.primary;
    match state.view {
        TrackView::Cab => {
            let eye = rail.world_position
                + primary.up * CAB_EYE_HEIGHT
                + primary.direction * CAB_EYE_FORWARD;
            CameraPose::from_basis(eye, primary.direction, primary.up, fov_y, near, far)
        }
        TrackView::Chase => {
            let eye = rail.world_position - primary.direction * CHASE_BACK
                + primary.up * CHASE_EYE_HEIGHT;
            let target = rail.world_position
                + primary.direction * CHASE_TARGET_AHEAD
                + primary.up * CHASE_TARGET_HEIGHT;
            CameraPose::from_basis(eye, target - eye, primary.up, fov_y, near, far)
        }
    }
}

/// Moves a free-fly camera by `dt` seconds of local-axis input.
///
/// The velocity is `forward * forward_input + right * right_input +
/// world_up * up_input`, using the state's yaw and clamped pitch, and is
/// normalized when longer than one so diagonal input does not exceed
/// `speed_mps * boost * dt`. `forward` is the pitched native left-handed view
/// direction and `right` is the horizontal camera right vector.
///
/// Non-finite dt or speed, dt `<= 0`, and speed `<= 0` are ignored (no
/// movement). Non-finite input axes are treated as zero, a non-finite boost
/// defaults to 1.0, and a negative boost is clamped to zero. Orientation is
/// never modified; pitch is only clamped while computing the movement basis.
pub fn move_free_fly(
    state: &mut FreeFlyState,
    forward_input: f64,
    right_input: f64,
    up_input: f64,
    dt: f64,
    speed_mps: f64,
    boost: f64,
) {
    if !state.position.is_finite() || !dt.is_finite() || dt <= 0.0 {
        return;
    }
    if !speed_mps.is_finite() || speed_mps <= 0.0 {
        return;
    }
    let forward_input = finite_or(forward_input, 0.0);
    let right_input = finite_or(right_input, 0.0);
    let up_input = finite_or(up_input, 0.0);
    let boost = if boost.is_finite() {
        boost.max(0.0)
    } else {
        1.0
    };
    let yaw = finite_or(state.yaw, 0.0);
    let pitch = clamp_pitch(state.pitch);
    let (sin_yaw, cos_yaw) = yaw.sin_cos();
    let (sin_pitch, cos_pitch) = pitch.sin_cos();
    let forward = DVec3::new(sin_yaw * cos_pitch, sin_pitch, cos_yaw * cos_pitch);
    let right = DVec3::new(cos_yaw, 0.0, -sin_yaw);
    let mut velocity = forward * forward_input + right * right_input + DVec3::Y * up_input;
    let speed = velocity.length();
    if !speed.is_finite() {
        return;
    }
    if speed > 1.0 {
        velocity /= speed;
    }
    let distance = speed_mps * boost * dt;
    if !distance.is_finite() {
        return;
    }
    let next = state.position + velocity * distance;
    if next.is_finite() {
        state.position = next;
    }
}

/// Returns `aspect` clamped to the range accepted by the projection helpers,
/// or `None` when it is zero, negative, or non-finite.
pub(crate) fn valid_aspect(aspect: f64) -> Option<f64> {
    if aspect.is_finite() && aspect > 0.0 {
        Some(aspect.clamp(MIN_ASPECT, MAX_ASPECT))
    } else {
        None
    }
}

/// Returns `value` when finite, otherwise `fallback`.
fn finite_or(value: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value
    } else {
        fallback
    }
}

/// Clamps finite pitch to `[-MAX_PITCH_RAD, MAX_PITCH_RAD]`; non-finite pitch
/// becomes level (`0.0`).
fn clamp_pitch(pitch_rad: f64) -> f64 {
    if pitch_rad.is_finite() {
        pitch_rad.clamp(-MAX_PITCH_RAD, MAX_PITCH_RAD)
    } else {
        0.0
    }
}

/// Returns the native left-handed unit view direction for a yaw and a pitch
/// that is already sanitized/clamped.
fn yaw_pitch_direction(yaw_rad: f64, pitch_rad: f64) -> DVec3 {
    let (sin_yaw, cos_yaw) = yaw_rad.sin_cos();
    let (sin_pitch, cos_pitch) = pitch_rad.sin_cos();
    DVec3::new(sin_yaw * cos_pitch, sin_pitch, cos_yaw * cos_pitch)
}

/// Returns `fov_y`, `near`, and `far` sanitized to usable values.
fn sanitize_lens(fov_y: f64, near: f64, far: f64) -> (f64, f64, f64) {
    let (near, far) = sanitize_depth_range(near, far);
    (sanitize_fov_y(fov_y), near, far)
}

/// Clamps a vertical field of view to a usable range, defaulting non-finite
/// or non-positive values to [`DEFAULT_FOV_Y_RAD`].
fn sanitize_fov_y(fov_y: f64) -> f64 {
    if !fov_y.is_finite() || fov_y <= 0.0 {
        DEFAULT_FOV_Y_RAD
    } else {
        fov_y.clamp(MIN_FOV_Y_RAD, MAX_FOV_Y_RAD)
    }
}

/// Sanitizes a near/far pair so `0 < near < far` and both are finite.
fn sanitize_depth_range(near: f64, far: f64) -> (f64, f64) {
    let near = if near.is_finite() && near > 0.0 {
        near.clamp(MIN_NEAR, MAX_NEAR)
    } else {
        DEFAULT_NEAR
    };
    let far = if far.is_finite() && far > near {
        far
    } else if near < DEFAULT_FAR {
        DEFAULT_FAR
    } else {
        near + 1.0
    };
    (near, far)
}

/// Builds an orthonormal native left-handed basis from a forward vector and an
/// up hint: `right = up.cross(forward)`, `up = forward.cross(right)`.
fn basis_from_forward_up(forward: DVec3, up_hint: DVec3) -> Option<(DVec3, DVec3, DVec3)> {
    if !forward.is_finite() || !up_hint.is_finite() {
        return None;
    }
    let forward_length = forward.length();
    if !forward_length.is_finite() || forward_length <= MIN_FORWARD_LENGTH {
        return None;
    }
    let forward = forward / forward_length;
    let up_length = up_hint.length();
    if !up_length.is_finite() || up_length <= MIN_FORWARD_LENGTH {
        return None;
    }
    let up_hint = up_hint / up_length;
    let right = up_hint.cross(forward);
    let right_length = right.length();
    if !right_length.is_finite() || right_length <= MIN_RIGHT_LENGTH {
        return None;
    }
    let right = right / right_length;
    let up = forward.cross(right);
    let up_length = up.length();
    if !up_length.is_finite() || up_length <= 0.5 {
        return None;
    }
    Some((forward, right, up / up_length))
}

/// Reflects a native left-handed vector into right-handed render space through
/// `S = diag(1, 1, -1)`.
fn reflect_z(vector: DVec3) -> DVec3 {
    DVec3::new(vector.x, vector.y, -vector.z)
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, PI};

    use anyhow::Result;
    use bve_core::{
        CantBehavior, CantMm, CommandOrigin, CstNodeId, CurveEvent, CurveRadius, FileId, Meters,
        PitchEvent, PitchPermille, RailAction, RailCommand, SecondaryRailSchedule, Span,
        StructureId, TrackAlignment,
    };

    use super::*;

    fn require<T>(value: Option<T>, what: &str) -> T {
        match value {
            Some(value) => value,
            None => panic!("expected {what}"),
        }
    }

    fn assert_close(actual: f64, expected: f64, tolerance: f64, what: &str) {
        let difference = (actual - expected).abs();
        assert!(
            difference <= tolerance,
            "{what}: expected {expected}, got {actual} (difference {difference:e})"
        );
    }

    fn assert_vec3_close(actual: DVec3, expected: DVec3, tolerance: f64, what: &str) {
        assert_close(actual.x, expected.x, tolerance, what);
        assert_close(actual.y, expected.y, tolerance, what);
        assert_close(actual.z, expected.z, tolerance, what);
    }

    fn assert_orthonormal(pose: &CameraPose, what: &str) {
        assert_close(pose.forward.length(), 1.0, 1e-12, what);
        assert_close(pose.up.length(), 1.0, 1e-12, what);
        assert_close(pose.right.length(), 1.0, 1e-12, what);
        assert_close(pose.forward.dot(pose.up), 0.0, 1e-12, what);
        assert_close(pose.forward.dot(pose.right), 0.0, 1e-12, what);
        assert_close(pose.up.dot(pose.right), 0.0, 1e-12, what);
    }

    fn lh_forward(yaw: f64, pitch: f64) -> DVec3 {
        DVec3::new(
            yaw.sin() * pitch.cos(),
            pitch.sin(),
            yaw.cos() * pitch.cos(),
        )
    }

    fn rail_command(track_pos: f64, rail: u32, x: f64, y: f64) -> RailCommand {
        RailCommand {
            origin: CommandOrigin {
                node: CstNodeId(1),
                span: Span::new(FileId(0), 0, 0),
            },
            track_pos: TrackPos(track_pos),
            rail: RailIndex(rail),
            x: Meters(x),
            y: Meters(y),
            rail_type: StructureId(0),
            resets_cycle: true,
            action: RailAction::Start,
        }
    }

    #[test]
    fn yaw_pitch_basis_matches_left_handed_convention() {
        // +90 degrees yaw turns from +Z toward +X; right becomes -Z.
        let yawed = CameraPose::from_yaw_pitch(
            DVec3::ZERO,
            FRAC_PI_2,
            0.0,
            DEFAULT_FOV_Y_RAD,
            DEFAULT_NEAR,
            DEFAULT_FAR,
        );
        assert_vec3_close(yawed.forward, DVec3::X, 1e-12, "yaw +90 forward");
        assert_vec3_close(yawed.right, DVec3::NEG_Z, 1e-12, "yaw +90 right");
        assert_vec3_close(yawed.up, DVec3::Y, 1e-12, "yaw +90 up");
        assert_orthonormal(&yawed, "yaw +90 basis");

        // Arbitrary yaw and positive pitch follow the documented formula.
        let yaw = 0.7;
        let pitch = 0.4;
        let pitched = CameraPose::from_yaw_pitch(
            DVec3::new(11.0, -4.0, 7.0),
            yaw,
            pitch,
            DEFAULT_FOV_Y_RAD,
            DEFAULT_NEAR,
            DEFAULT_FAR,
        );
        assert_vec3_close(
            pitched.forward,
            lh_forward(yaw, pitch),
            1e-14,
            "pitch forward",
        );
        assert!(pitched.forward.y > 0.0, "positive pitch must climb (+Y)");
        assert!(pitched.up.y > 0.0, "up must keep an upward component");
        assert!(
            pitched.up.z < 0.0,
            "positive pitch must tilt up backward (-Z)"
        );
        let expected_right = DVec3::new(yaw.cos(), 0.0, -yaw.sin());
        assert_vec3_close(pitched.right, expected_right, 1e-14, "horizontal right");
        assert_vec3_close(
            pitched.right,
            DVec3::Y.cross(pitched.forward).normalize(),
            1e-12,
            "right = world_up x forward",
        );
        assert_vec3_close(
            pitched.up,
            pitched.forward.cross(pitched.right),
            1e-14,
            "up = forward x right",
        );
        assert_orthonormal(&pitched, "pitched basis");
        assert_eq!(pitched.position, DVec3::new(11.0, -4.0, 7.0));
        assert_eq!(pitched.fov_y, DEFAULT_FOV_Y_RAD);
        assert_eq!(pitched.near, DEFAULT_NEAR);
        assert_eq!(pitched.far, DEFAULT_FAR);
    }

    #[test]
    fn view_matrix_maps_forward_to_negative_z_in_right_handed_view() {
        let position = DVec3::new(10.0, 5.0, -3.0);
        let pose = CameraPose::from_yaw_pitch(
            position,
            0.7,
            0.25,
            DEFAULT_FOV_Y_RAD,
            DEFAULT_NEAR,
            DEFAULT_FAR,
        );
        let view = pose.view_matrix_rh();
        // Reflection S = diag(1, 1, -1).
        let forward_rh = reflect_z(pose.forward);
        let right_rh = reflect_z(pose.right);
        let up_rh = reflect_z(pose.up);
        let mapped_forward = view.transform_vector3(forward_rh.as_vec3()).as_dvec3();
        assert_close(mapped_forward.x, 0.0, 1e-5, "forward -> view x");
        assert_close(mapped_forward.y, 0.0, 1e-5, "forward -> view y");
        assert_close(mapped_forward.z, -1.0, 1e-5, "forward -> view -Z");
        let mapped_right = view.transform_vector3(right_rh.as_vec3()).as_dvec3();
        assert_vec3_close(mapped_right, DVec3::X, 1e-5, "right -> view +X");
        let mapped_up = view.transform_vector3(up_rh.as_vec3()).as_dvec3();
        assert_vec3_close(mapped_up, DVec3::Y, 1e-5, "up -> view +Y");
        let mapped_eye = view
            .transform_point3(reflect_z(position).as_vec3())
            .as_dvec3();
        assert_vec3_close(mapped_eye, DVec3::ZERO, 1e-4, "eye -> view origin");

        // A native point 10 m ahead, 2 m right, 1 m up lands at (2, 1, -10).
        let native = position + pose.forward * 10.0 + pose.right * 2.0 + pose.up * 1.0;
        let view_point = view
            .transform_point3(reflect_z(native).as_vec3())
            .as_dvec3();
        assert_vec3_close(
            view_point,
            DVec3::new(2.0, 1.0, -10.0),
            1e-3,
            "relative point in RH view",
        );
    }

    #[test]
    fn lh_to_rh_reflection_keeps_native_right_and_up_without_mirroring() {
        let pose = CameraPose::from_yaw_pitch(
            DVec3::new(100.0, 20.0, -40.0),
            0.6,
            0.2,
            DEFAULT_FOV_Y_RAD,
            DEFAULT_NEAR,
            DEFAULT_FAR,
        );
        let view = pose.view_matrix_rh();
        // Known native point: 10 m ahead, 2 m to native right, 1 m up.
        let native = pose.position + pose.forward * 10.0 + pose.right * 2.0 + pose.up * 1.0;
        // Apply S = diag(1, 1, -1) only to Z, then check the RH view: X and Y
        // must keep their signs, so the image is not mirrored.
        let reflected = DVec3::new(native.x, native.y, -native.z);
        let view_point = view.transform_point3(reflected.as_vec3()).as_dvec3();
        assert_close(view_point.x, 2.0, 1e-3, "native +X stays +X in RH view");
        assert_close(view_point.y, 1.0, 1e-3, "native +Y stays +Y in RH view");
        assert_close(view_point.z, -10.0, 1e-3, "ahead maps to -Z in RH view");

        // The rendered projection therefore puts native right/up at positive
        // NDC x/y rather than flipping them. The RH matrices consume
        // render-space points (S applied, `z_render = -z_bve`), so `reflected`
        // is what the renderer would upload for this native point.
        let aspect = 16.0 / 9.0;
        let clip = pose.view_projection_rh(aspect) * reflected.extend(1.0).as_vec4();
        assert!(clip.w > 0.0, "target must be in front of the camera");
        assert!(clip.x > 0.0, "native right must land on positive NDC x");
        assert!(clip.y > 0.0, "native up must land on positive NDC y");
        let ndc = require(
            pose.world_direction_to_ndc(native, aspect),
            "native target ndc",
        );
        assert!(ndc.x > 0.0 && ndc.y > 0.0, "f64 NDC helper must not mirror");

        // Facing +X (yaw +90), native right is -Z; that point must still be
        // right of centre.
        let yawed = CameraPose::from_yaw_pitch(
            DVec3::ZERO,
            FRAC_PI_2,
            0.0,
            DEFAULT_FOV_Y_RAD,
            DEFAULT_NEAR,
            DEFAULT_FAR,
        );
        let native_right_point = yawed.forward * 10.0 + yawed.right * 2.0;
        let ndc = require(
            yawed.world_direction_to_ndc(native_right_point, aspect),
            "yawed right point ndc",
        );
        assert!(
            ndc.x > 0.0,
            "native right at yaw +90 must project right of centre"
        );
    }

    #[test]
    fn projection_maps_world_points_to_expected_ndc() {
        let eye = DVec3::new(1.0, 2.0, -3.0);
        let fov_y = 1.0;
        let near = 0.5;
        let far = 500.0;
        let aspect = 16.0 / 9.0;
        let pose = CameraPose::from_yaw_pitch(eye, 0.35, -0.1, fov_y, near, far);
        let tan_half = (fov_y * 0.5).tan();
        let vp = pose.view_projection_rh(aspect);
        // `view_projection_rh` consumes native points reflected into render
        // space (`z_render = -z_bve`), exactly as uploaded geometry is.

        // On-axis point at depth 20: centre of the viewport.
        let depth = 20.0;
        let on_axis = eye + pose.forward * depth;
        let clip = vp * reflect_z(on_axis).extend(1.0).as_vec4();
        assert!(clip.w > 0.0);
        assert_close(f64::from(clip.x / clip.w), 0.0, 1e-5, "axis clip ndc x");
        assert_close(f64::from(clip.y / clip.w), 0.0, 1e-5, "axis clip ndc y");
        let expected_z = far * (depth - near) / ((far - near) * depth);
        assert_close(
            f64::from(clip.z / clip.w),
            expected_z,
            1e-5,
            "axis clip ndc z",
        );
        let f64_ndc = require(pose.world_direction_to_ndc(on_axis, aspect), "axis f64 ndc");
        assert_close(f64_ndc.x, 0.0, 1e-12, "axis f64 ndc x");
        assert_close(f64_ndc.y, 0.0, 1e-12, "axis f64 ndc y");

        // Off-axis point: right 3 m, up 1.5 m at the same depth.
        let off_axis = eye + pose.forward * depth + pose.right * 3.0 + pose.up * 1.5;
        let expected_ndc = DVec2::new(3.0 / (depth * aspect * tan_half), 1.5 / (depth * tan_half));
        let clip = vp * reflect_z(off_axis).extend(1.0).as_vec4();
        assert_close(
            f64::from(clip.x / clip.w),
            expected_ndc.x,
            1e-5,
            "off-axis clip ndc x",
        );
        assert_close(
            f64::from(clip.y / clip.w),
            expected_ndc.y,
            1e-5,
            "off-axis clip ndc y",
        );
        let helper_ndc = require(
            pose.world_direction_to_ndc(off_axis, aspect),
            "off-axis f64 ndc",
        );
        assert_close(helper_ndc.x, expected_ndc.x, 1e-12, "off-axis helper x");
        assert_close(helper_ndc.y, expected_ndc.y, 1e-12, "off-axis helper y");

        // Depth mapping: near -> 0, far -> 1, strictly increasing in between.
        let mut previous_z = f64::NEG_INFINITY;
        for distance in [near * 1.02, near * 2.0, 10.0, 100.0, far * 0.98] {
            let point = eye + pose.forward * distance;
            let clip = vp * reflect_z(point).extend(1.0).as_vec4();
            assert!(clip.w > 0.0);
            let z_ndc = f64::from(clip.z / clip.w);
            let expected = far * (distance - near) / ((far - near) * distance);
            assert_close(z_ndc, expected, 2e-4, "depth ndc z");
            assert!(z_ndc > previous_z, "depth must increase with distance");
            assert!((0.0..=1.0).contains(&z_ndc), "depth must stay in [0, 1]");
            previous_z = z_ndc;
        }

        // Points behind the eye have non-positive clip w and the helper
        // refuses to project them.
        let behind = eye - pose.forward * 5.0;
        let clip = vp * reflect_z(behind).extend(1.0).as_vec4();
        assert!(clip.w <= 0.0, "behind point must have non-positive clip w");
        assert!(pose.world_direction_to_ndc(behind, aspect).is_none());
    }

    #[test]
    fn pixel_ray_roundtrips_through_view_projection() {
        let pose = CameraPose::from_yaw_pitch(
            DVec3::new(-2.0, 1.5, 4.0),
            0.4,
            -0.15,
            DEFAULT_FOV_Y_RAD,
            DEFAULT_NEAR,
            DEFAULT_FAR,
        );
        let viewport = DVec2::new(1920.0, 1080.0);
        let aspect = viewport.x / viewport.y;
        let vp = pose.view_projection_rh(aspect);
        let targets = [
            pose.position + pose.forward * 10.0 + pose.right * 2.0 + pose.up * 1.0,
            pose.position + pose.forward * 30.0 - pose.right * 8.0 + pose.up * 3.0,
            pose.position + pose.forward * 5.0 + pose.right * 0.2 - pose.up * 0.8,
        ];
        for target in targets {
            // World point -> clip -> NDC -> top-left pixel, as the renderer does.
            // The native point is reflected through S (`z_render = -z_bve`)
            // before the RH view-projection is applied.
            let clip = vp * reflect_z(target).extend(1.0).as_vec4();
            assert!(clip.w > 0.0);
            let ndc = DVec2::new(f64::from(clip.x / clip.w), f64::from(clip.y / clip.w));
            assert!(
                ndc.x.abs() < 1.0 && ndc.y.abs() < 1.0,
                "target inside view: {ndc:?}"
            );
            let pixel = DVec2::new(
                (ndc.x + 1.0) * 0.5 * viewport.x,
                (1.0 - ndc.y) * 0.5 * viewport.y,
            );
            // Pixel -> native LH f64 ray: it must pass through the target.
            let ray = require(pose.pixel_ray(pixel, viewport), "pixel ray");
            assert_eq!(ray.origin, pose.position);
            let expected_direction = (target - pose.position).normalize();
            assert_vec3_close(
                ray.direction,
                expected_direction,
                2e-4,
                "ray through view_projection pixel",
            );
            assert_close(ray.direction.length(), 1.0, 1e-12, "ray direction unit");
            let miss = (target - ray.origin).cross(ray.direction).length();
            assert!(
                miss < 0.01,
                "ray through f32 pixel misses target by {miss:e} m"
            );

            // The f64 helper path is exact far below a micrometre.
            let exact_pixel = require(pose.world_point_to_pixel(target, viewport), "f64 pixel");
            let exact_ray = require(pose.pixel_ray(exact_pixel, viewport), "f64 pixel ray");
            assert_vec3_close(
                exact_ray.direction,
                expected_direction,
                1e-12,
                "f64 pixel ray direction",
            );
            let exact_miss = (target - exact_ray.origin)
                .cross(exact_ray.direction)
                .length();
            assert!(
                exact_miss < 1e-9,
                "f64 pixel ray misses by {exact_miss:e} m"
            );
        }
    }

    #[test]
    fn pixel_ray_maps_pixels_to_expected_ndc_and_rejects_invalid_inputs() {
        let pose =
            CameraPose::from_yaw_pitch(DVec3::new(4.0, -2.0, 9.0), 0.3, 0.1, 1.0, 0.2, 1000.0);
        let viewport = DVec2::new(800.0, 600.0);
        let aspect = viewport.x / viewport.y;
        let tan_half = (pose.fov_y * 0.5).tan();

        // Centre pixel looks straight down the view direction.
        let centre = require(
            pose.pixel_ray(DVec2::new(400.0, 300.0), viewport),
            "centre ray",
        );
        assert_vec3_close(centre.direction, pose.forward, 1e-12, "centre pixel ray");

        // Top-left pixel is NDC (-1, +1); bottom-right is (+1, -1).
        let top_left = require(pose.pixel_ray(DVec2::ZERO, viewport), "top-left ray");
        let expected_top_left =
            (pose.forward - pose.right * (aspect * tan_half) + pose.up * tan_half).normalize();
        assert_vec3_close(
            top_left.direction,
            expected_top_left,
            1e-12,
            "top-left pixel ray",
        );
        let bottom_right = require(pose.pixel_ray(viewport, viewport), "bottom-right ray");
        let expected_bottom_right =
            (pose.forward + pose.right * (aspect * tan_half) - pose.up * tan_half).normalize();
        assert_vec3_close(
            bottom_right.direction,
            expected_bottom_right,
            1e-12,
            "bottom-right pixel ray",
        );

        // Fractional pixels use the full fractional coordinate (no truncation).
        let fractional = DVec2::new(123.25, 456.75);
        let ndc = DVec2::new(
            fractional.x / viewport.x * 2.0 - 1.0,
            1.0 - fractional.y / viewport.y * 2.0,
        );
        let expected = (pose.forward
            + pose.right * (ndc.x * aspect * tan_half)
            + pose.up * (ndc.y * tan_half))
            .normalize();
        let ray = require(pose.pixel_ray(fractional, viewport), "fractional pixel ray");
        assert_vec3_close(ray.direction, expected, 1e-12, "fractional pixel ray");

        // Top-left origin: a pixel below centre looks downward in camera space.
        let below = require(
            pose.pixel_ray(DVec2::new(400.0, 450.0), viewport),
            "below-centre ray",
        );
        assert!(
            below.direction.dot(pose.up) < 0.0,
            "pixel below centre looks down"
        );

        // Invalid viewports, pixels, and aspects are rejected without panicking.
        for bad_viewport in [
            DVec2::ZERO,
            DVec2::new(0.0, 600.0),
            DVec2::new(800.0, 0.0),
            DVec2::new(-800.0, 600.0),
            DVec2::new(f64::NAN, 600.0),
            DVec2::new(800.0, f64::INFINITY),
        ] {
            assert!(
                pose.pixel_ray(DVec2::new(10.0, 10.0), bad_viewport)
                    .is_none(),
                "viewport {bad_viewport:?}"
            );
        }
        for bad_pixel in [
            DVec2::new(f64::NAN, 10.0),
            DVec2::new(10.0, f64::INFINITY),
            DVec2::new(f64::NEG_INFINITY, 0.0),
        ] {
            assert!(
                pose.pixel_ray(bad_pixel, viewport).is_none(),
                "pixel {bad_pixel:?}"
            );
        }
        let on_axis = pose.position + pose.forward * 10.0;
        for bad_aspect in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(
                pose.world_direction_to_ndc(on_axis, bad_aspect).is_none(),
                "aspect {bad_aspect}"
            );
        }

        // Non-finite poses and zero-length bases yield None instead of NaN.
        let bad_position = CameraPose {
            position: DVec3::new(f64::NAN, 0.0, 0.0),
            ..pose
        };
        assert!(bad_position
            .pixel_ray(DVec2::new(10.0, 10.0), viewport)
            .is_none());
        let bad_forward = CameraPose {
            forward: DVec3::ZERO,
            ..pose
        };
        assert!(bad_forward
            .pixel_ray(DVec2::new(10.0, 10.0), viewport)
            .is_none());
        assert!(bad_forward
            .world_direction_to_ndc(on_axis, aspect)
            .is_none());
    }

    #[test]
    fn pixel_ray_roundtrip_at_45_km_is_sub_micrometre() {
        let target = DVec3::new(-3589.0, -21.0, 32606.0);
        let eye = target + DVec3::new(-2.5, 1.8, -80.0);
        let to_target = target - eye;
        let yaw = to_target.x.atan2(to_target.z);
        let pitch = to_target.y.atan2(to_target.x.hypot(to_target.z));
        let pose = CameraPose::from_yaw_pitch(
            eye,
            yaw,
            pitch,
            DEFAULT_FOV_Y_RAD,
            DEFAULT_NEAR,
            DEFAULT_FAR,
        );
        let viewport = DVec2::new(2560.0, 1440.0);
        let aspect = viewport.x / viewport.y;

        // The 45 km target sits at the centre pixel when the camera aims at it.
        let ndc = require(
            pose.world_direction_to_ndc(target, aspect),
            "45 km target ndc",
        );
        assert!(
            ndc.x.abs() < 1e-9 && ndc.y.abs() < 1e-9,
            "centred 45 km target should project to ndc (0, 0), got {ndc:?}"
        );
        let centre_pixel = require(
            pose.world_point_to_pixel(target, viewport),
            "45 km target pixel",
        );
        assert_close(
            centre_pixel.x,
            viewport.x * 0.5,
            1e-6,
            "45 km centre pixel x",
        );
        assert_close(
            centre_pixel.y,
            viewport.y * 0.5,
            1e-6,
            "45 km centre pixel y",
        );
        let centre_ray = require(pose.pixel_ray(centre_pixel, viewport), "45 km centre ray");
        let centre_miss = (target - centre_ray.origin)
            .cross(centre_ray.direction)
            .length();
        assert!(
            centre_miss < 1e-6,
            "45 km centre ray misses by {centre_miss:e} m"
        );

        // A fractional off-centre pixel must still hit the same 45 km target
        // to sub-micrometre accuracy.
        let offset_target = target + pose.right * 3.0 + pose.up * 1.25;
        let pixel = require(
            pose.world_point_to_pixel(offset_target, viewport),
            "45 km offset pixel",
        );
        assert!(
            pixel.x > viewport.x * 0.5 && pixel.y < viewport.y * 0.5,
            "offset target should be right of and above centre: {pixel:?}"
        );
        assert!(pixel.x.fract() != 0.0, "expected a fractional pixel sample");
        let ray = require(pose.pixel_ray(pixel, viewport), "45 km offset ray");
        assert_eq!(ray.origin, eye);
        let miss = (offset_target - ray.origin).cross(ray.direction).length();
        assert!(
            miss < 1e-6,
            "45 km pixel ray misses its target by {miss:e} m"
        );
        let expected_direction = (offset_target - eye).normalize();
        assert!(ray.direction.dot(expected_direction) > 1.0 - 1e-12);

        // The same target seen from the world origin, over 32 km away: the
        // f64 ray through its pixel still stays within a micrometre.
        let origin_yaw = target.x.atan2(target.z);
        let origin_pitch = target.y.atan2(target.x.hypot(target.z));
        let origin_pose = CameraPose::from_yaw_pitch(
            DVec3::ZERO,
            origin_yaw,
            origin_pitch,
            DEFAULT_FOV_Y_RAD,
            DEFAULT_NEAR,
            DEFAULT_FAR,
        );
        assert!(
            target.length() > 32_000.0,
            "target is over 32 km from the origin"
        );
        let origin_pixel = require(
            origin_pose.world_point_to_pixel(target, viewport),
            "origin 45 km target pixel",
        );
        let origin_ray = require(
            origin_pose.pixel_ray(origin_pixel, viewport),
            "origin 45 km ray",
        );
        let origin_miss = (target - origin_ray.origin)
            .cross(origin_ray.direction)
            .length();
        assert!(
            origin_miss < 1e-6,
            "45 km ray from the world origin misses by {origin_miss:e} m"
        );
    }

    #[test]
    fn free_fly_pose_builds_orientation_and_clamps_pitch() {
        let state = FreeFlyState {
            position: DVec3::new(10.0, 20.0, 30.0),
            yaw: FRAC_PI_2,
            pitch: 0.3,
        };
        let pose = free_fly_pose(&state, DEFAULT_FOV_Y_RAD, DEFAULT_NEAR, DEFAULT_FAR);
        assert_eq!(pose.position, state.position);
        assert_eq!(pose.fov_y, DEFAULT_FOV_Y_RAD);
        assert_eq!(pose.near, DEFAULT_NEAR);
        assert_eq!(pose.far, DEFAULT_FAR);
        assert_vec3_close(
            pose.forward,
            lh_forward(state.yaw, state.pitch),
            1e-14,
            "free-fly forward",
        );
        assert!(
            pose.forward.x > 0.0 && pose.forward.y > 0.0,
            "yaw +90 and positive pitch points +X and climbs"
        );
        assert_vec3_close(
            pose.right,
            DVec3::new(0.0, 0.0, -1.0),
            1e-14,
            "free-fly right at yaw +90",
        );
        assert!(pose.up.z < 0.0, "free-fly positive pitch tilts up backward");
        assert_orthonormal(&pose, "free-fly basis");

        // Pitch is clamped to +/- MAX_PITCH_RAD for large, NaN, and infinite input.
        let high = free_fly_pose(
            &FreeFlyState {
                pitch: 10.0,
                ..state
            },
            DEFAULT_FOV_Y_RAD,
            DEFAULT_NEAR,
            DEFAULT_FAR,
        );
        assert_close(
            high.forward.y,
            MAX_PITCH_RAD.sin(),
            1e-12,
            "clamped high pitch",
        );
        assert!(high.up.z < 0.0);
        assert_orthonormal(&high, "high-pitch basis");
        let low = free_fly_pose(
            &FreeFlyState {
                pitch: -10.0,
                ..state
            },
            DEFAULT_FOV_Y_RAD,
            DEFAULT_NEAR,
            DEFAULT_FAR,
        );
        assert_close(
            low.forward.y,
            -MAX_PITCH_RAD.sin(),
            1e-12,
            "clamped low pitch",
        );

        // Non-finite state is sanitized into a usable pose.
        let nan = free_fly_pose(
            &FreeFlyState {
                position: DVec3::new(f64::NAN, 1.0, 2.0),
                yaw: f64::NAN,
                pitch: f64::NAN,
            },
            DEFAULT_FOV_Y_RAD,
            DEFAULT_NEAR,
            DEFAULT_FAR,
        );
        assert_eq!(nan.position, DVec3::ZERO);
        assert_vec3_close(
            nan.forward,
            DVec3::Z,
            1e-14,
            "non-finite angles fall back to +Z",
        );
        assert_orthonormal(&nan, "sanitized free-fly basis");

        // Invalid lens values are sanitized into a usable projection.
        let sanitized = free_fly_pose(&state, f64::NAN, -1.0, 0.0);
        assert!(
            sanitized.fov_y > 0.0 && sanitized.fov_y < PI,
            "fov sanitized"
        );
        assert!(
            sanitized.near > 0.0 && sanitized.far > sanitized.near,
            "depth range sanitized"
        );
        assert!(sanitized.projection_matrix_rh(1.5).is_finite());
        assert!(sanitized.projection_matrix_rh(0.0).is_finite());
        assert!(sanitized.projection_matrix_rh(f64::NAN).is_finite());
    }

    #[test]
    fn orbit_pose_looks_at_target_with_world_up() {
        let target = DVec3::new(100.0, 20.0, 300.0);
        let distance = 50.0;
        let yaw = 0.8;
        let pitch = 0.35;
        let state = OrbitState {
            target,
            distance,
            yaw,
            pitch,
        };
        let pose = require(
            orbit_pose(&state, DEFAULT_FOV_Y_RAD, DEFAULT_NEAR, DEFAULT_FAR),
            "orbit pose",
        );
        let offset = lh_forward(yaw, pitch) * distance;
        assert_vec3_close(pose.position, target + offset, 1e-12, "orbit eye");
        assert_vec3_close(
            pose.forward,
            -lh_forward(yaw, pitch),
            1e-12,
            "orbit looks at target",
        );
        assert!(pose.forward.dot((target - pose.position).normalize()) > 1.0 - 1e-12);
        assert_vec3_close(
            pose.right,
            DVec3::Y.cross(pose.forward).normalize(),
            1e-12,
            "orbit right from world up",
        );
        assert!(pose.up.y > 0.0, "orbit up stays upright");
        assert_orthonormal(&pose, "orbit basis");

        // yaw = 0, pitch = 0 places the eye on +Z of the target, looking back.
        let front = require(
            orbit_pose(
                &OrbitState {
                    target,
                    distance: 10.0,
                    yaw: 0.0,
                    pitch: 0.0,
                },
                DEFAULT_FOV_Y_RAD,
                DEFAULT_NEAR,
                DEFAULT_FAR,
            ),
            "front orbit",
        );
        assert_vec3_close(
            front.position,
            target + DVec3::new(0.0, 0.0, 10.0),
            1e-12,
            "front orbit eye",
        );
        assert_vec3_close(front.forward, DVec3::NEG_Z, 1e-12, "front orbit forward");
        assert_vec3_close(front.up, DVec3::Y, 1e-12, "front orbit up");
        assert_vec3_close(front.right, DVec3::NEG_X, 1e-12, "front orbit right");
    }

    #[test]
    fn orbit_pose_rejects_invalid_state_and_clamps_limits() {
        let target = DVec3::new(10.0, 0.0, 20.0);
        for distance in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let state = OrbitState {
                target,
                distance,
                yaw: 0.0,
                pitch: 0.0,
            };
            assert!(
                orbit_pose(&state, DEFAULT_FOV_Y_RAD, DEFAULT_NEAR, DEFAULT_FAR).is_none(),
                "distance {distance} must be rejected"
            );
        }
        for bad_target in [
            DVec3::new(f64::NAN, 0.0, 0.0),
            DVec3::new(0.0, f64::INFINITY, 0.0),
            DVec3::new(0.0, 0.0, f64::NEG_INFINITY),
        ] {
            let state = OrbitState {
                target: bad_target,
                distance: 10.0,
                yaw: 0.0,
                pitch: 0.0,
            };
            assert!(
                orbit_pose(&state, DEFAULT_FOV_Y_RAD, DEFAULT_NEAR, DEFAULT_FAR).is_none(),
                "target {bad_target:?} must be rejected"
            );
        }

        // A tiny positive distance is clamped to MIN_ORBIT_DISTANCE.
        let tiny = require(
            orbit_pose(
                &OrbitState {
                    target,
                    distance: 0.001,
                    yaw: 0.0,
                    pitch: 0.0,
                },
                DEFAULT_FOV_Y_RAD,
                DEFAULT_NEAR,
                DEFAULT_FAR,
            ),
            "tiny orbit",
        );
        assert_close(
            (tiny.position - target).length(),
            MIN_ORBIT_DISTANCE,
            1e-12,
            "minimum orbit distance",
        );

        // Pitch clamps to +/- MAX_PITCH_RAD and non-finite angles fall back to 0.
        let high = require(
            orbit_pose(
                &OrbitState {
                    target,
                    distance: 10.0,
                    yaw: 0.0,
                    pitch: 10.0,
                },
                DEFAULT_FOV_Y_RAD,
                DEFAULT_NEAR,
                DEFAULT_FAR,
            ),
            "high orbit",
        );
        assert_close(
            high.position.y - target.y,
            10.0 * MAX_PITCH_RAD.sin(),
            1e-12,
            "clamped orbit pitch",
        );
        assert!(high.forward.y < 0.0, "high orbit looks down at its target");
        assert_orthonormal(&high, "high orbit basis");
        let nan = require(
            orbit_pose(
                &OrbitState {
                    target,
                    distance: 10.0,
                    yaw: f64::NAN,
                    pitch: f64::NAN,
                },
                DEFAULT_FOV_Y_RAD,
                DEFAULT_NEAR,
                DEFAULT_FAR,
            ),
            "nan orbit",
        );
        assert_vec3_close(
            nan.position,
            target + DVec3::new(0.0, 0.0, 10.0),
            1e-12,
            "non-finite orbit angles fall back to zero",
        );
        assert_vec3_close(
            nan.forward,
            DVec3::NEG_Z,
            1e-12,
            "non-finite orbit yaw falls back to zero",
        );
    }

    #[test]
    fn track_follow_cab_and_chase_on_straight_track() -> Result<()> {
        let spline = TrackAlignment::new().integrate_to(TrackPos(100.0))?;
        let follower = require(spline.follow(TrackPos(40.0)), "straight follower");
        let state = TrackCameraState {
            track_pos: 40.0,
            rail: RailIndex::PRIMARY,
            view: TrackView::Cab,
        };
        let cab = require(
            track_follow_pose(
                &spline,
                &state,
                DEFAULT_FOV_Y_RAD,
                DEFAULT_NEAR,
                DEFAULT_FAR,
            ),
            "straight cab pose",
        );
        let expected_eye = follower.world_position + follower.up * 2.4 + follower.direction * 0.2;
        assert_vec3_close(cab.position, expected_eye, 1e-12, "cab eye above rail");
        assert_vec3_close(cab.forward, follower.direction, 1e-12, "cab forward");
        assert_vec3_close(cab.up, follower.up, 1e-12, "cab up");
        assert_vec3_close(cab.right, follower.side, 1e-12, "cab right");
        assert_vec3_close(
            cab.position,
            DVec3::new(0.0, 2.4, 40.2),
            1e-12,
            "straight cab position",
        );
        assert_eq!(cab.fov_y, DEFAULT_FOV_Y_RAD);
        assert_eq!(cab.near, DEFAULT_NEAR);
        assert_eq!(cab.far, DEFAULT_FAR);
        assert_orthonormal(&cab, "straight cab basis");

        let chase_state = TrackCameraState {
            view: TrackView::Chase,
            ..state
        };
        let chase = require(
            track_follow_pose(
                &spline,
                &chase_state,
                DEFAULT_FOV_Y_RAD,
                DEFAULT_NEAR,
                DEFAULT_FAR,
            ),
            "straight chase pose",
        );
        let chase_eye = follower.world_position - follower.direction * 27.0 + follower.up * 9.0;
        let chase_target = follower.world_position + follower.direction * 12.0 + follower.up * 2.0;
        assert_vec3_close(chase.position, chase_eye, 1e-12, "chase eye behind rail");
        assert_vec3_close(
            chase.position,
            DVec3::new(0.0, 9.0, 13.0),
            1e-12,
            "straight chase position",
        );
        assert_vec3_close(
            chase.forward,
            (chase_target - chase_eye).normalize(),
            1e-12,
            "chase looks at target ahead of rail",
        );
        assert_vec3_close(
            chase.right,
            follower.side,
            1e-12,
            "chase right follows track side",
        );
        let expected_chase_up = (follower.up * 39.0 + follower.direction * 7.0).normalize();
        assert_vec3_close(
            chase.up,
            expected_chase_up,
            1e-12,
            "chase up orthonormalized primary up",
        );
        assert_close(
            chase.up.dot(follower.up),
            39.0 / 1570.0_f64.sqrt(),
            1e-12,
            "chase up cant retention",
        );
        assert_orthonormal(&chase, "straight chase basis");
        Ok(())
    }

    #[test]
    fn track_follow_curve_and_cant_follow_the_rotated_track_frame() -> Result<()> {
        let alignment = TrackAlignment {
            curves: vec![CurveEvent {
                track_pos: TrackPos(0.0),
                radius: CurveRadius(500.0),
                cant: CantMm(100.0),
            }],
            cant_behavior: CantBehavior::Unsigned,
            ..TrackAlignment::default()
        };
        let spline = alignment.integrate_to(TrackPos(100.0))?;
        let state = TrackCameraState {
            track_pos: 60.0,
            rail: RailIndex::PRIMARY,
            view: TrackView::Cab,
        };
        let follower = require(spline.follow(TrackPos(60.0)), "curve follower");
        assert_close(
            follower.yaw.0,
            60.0 / 500.0,
            1e-12,
            "follower yaw on 500 m right curve",
        );
        assert!(
            follower.up.x > 0.0,
            "positive cant must roll up toward the inside (right) of a right curve"
        );

        // Cab pose: eye, forward, up, and right all come from the canted frame.
        let cab = require(
            track_follow_pose(
                &spline,
                &state,
                DEFAULT_FOV_Y_RAD,
                DEFAULT_NEAR,
                DEFAULT_FAR,
            ),
            "curve cab pose",
        );
        let cab_eye = follower.world_position + follower.up * 2.4 + follower.direction * 0.2;
        assert_vec3_close(
            cab.position,
            cab_eye,
            1e-12,
            "cab eye follows curved, canted rail",
        );
        assert_vec3_close(
            cab.forward,
            follower.direction,
            1e-12,
            "cab forward follows curve",
        );
        assert_vec3_close(cab.up, follower.up, 1e-12, "cab up keeps cant roll");
        assert_vec3_close(cab.right, follower.side, 1e-12, "cab right keeps cant roll");
        assert!(cab.up.x > 0.0, "cab up rolls toward the curve inside");
        assert!(cab.right.y < 0.0, "cab right tilts with the cant");
        assert_orthonormal(&cab, "curve cab basis");

        // Chase pose: cant-rolled side stays right; up is the primary up hint
        // orthonormalized against the look direction.
        let chase_state = TrackCameraState {
            view: TrackView::Chase,
            ..state
        };
        let chase = require(
            track_follow_pose(
                &spline,
                &chase_state,
                DEFAULT_FOV_Y_RAD,
                DEFAULT_NEAR,
                DEFAULT_FAR,
            ),
            "curve chase pose",
        );
        let chase_eye = follower.world_position - follower.direction * 27.0 + follower.up * 9.0;
        let chase_target = follower.world_position + follower.direction * 12.0 + follower.up * 2.0;
        assert_vec3_close(
            chase.position,
            chase_eye,
            1e-12,
            "chase eye on canted curve",
        );
        assert_vec3_close(
            chase.forward,
            (chase_target - chase_eye).normalize(),
            1e-12,
            "chase looks at target on canted curve",
        );
        assert_vec3_close(
            chase.right,
            follower.side,
            1e-12,
            "chase right keeps track side and cant",
        );
        let expected_chase_up = (follower.up * 39.0 + follower.direction * 7.0).normalize();
        assert_vec3_close(
            chase.up,
            expected_chase_up,
            1e-12,
            "chase up keeps cant roll",
        );
        assert!(chase.up.x > 0.0, "chase up rolls toward the curve inside");
        assert_close(
            chase.up.dot(follower.up),
            39.0 / 1570.0_f64.sqrt(),
            1e-12,
            "chase up is orthonormalized primary up",
        );
        assert_orthonormal(&chase, "curve chase basis");

        // Two positions along the curve: the camera turns with the arc.
        let cab_start = require(
            track_follow_pose(
                &spline,
                &TrackCameraState {
                    track_pos: 20.0,
                    ..state
                },
                DEFAULT_FOV_Y_RAD,
                DEFAULT_NEAR,
                DEFAULT_FAR,
            ),
            "cab at 20 m",
        );
        let cab_end = require(
            track_follow_pose(
                &spline,
                &TrackCameraState {
                    track_pos: 80.0,
                    ..state
                },
                DEFAULT_FOV_Y_RAD,
                DEFAULT_NEAR,
                DEFAULT_FAR,
            ),
            "cab at 80 m",
        );
        assert!(
            cab_start.forward.x > 0.0 && cab_end.forward.x > cab_start.forward.x,
            "forward turns toward +X along a right-hand curve"
        );
        let f20 = require(spline.follow(TrackPos(20.0)), "follower 20 m");
        let f80 = require(spline.follow(TrackPos(80.0)), "follower 80 m");
        assert_vec3_close(
            cab_start.position,
            f20.world_position + f20.up * 2.4 + f20.direction * 0.2,
            1e-12,
            "cab 20 m eye",
        );
        assert_vec3_close(
            cab_end.position,
            f80.world_position + f80.up * 2.4 + f80.direction * 0.2,
            1e-12,
            "cab 80 m eye",
        );
        assert!(
            cab_end.position.z - cab_start.position.z < 60.0,
            "curve shortens the along-Z progress relative to arc length"
        );
        Ok(())
    }

    #[test]
    fn track_follow_handles_pitch_and_secondary_rails() -> Result<()> {
        let alignment = TrackAlignment {
            pitches: vec![PitchEvent {
                track_pos: TrackPos(0.0),
                permille: PitchPermille(25.0),
            }],
            ..TrackAlignment::default()
        };
        let mut spline = alignment.integrate_to(TrackPos(100.0))?;
        let schedule = SecondaryRailSchedule::from_commands(&[rail_command(0.0, 1, 2.5, 0.0)]);
        spline.attach_secondary_rails(schedule);

        let primary = require(spline.follow(TrackPos(30.0)), "primary follower");
        assert!(
            primary.direction.y > 0.0,
            "25 permille pitch must climb (+Y)"
        );
        assert!(primary.up.z < 0.0, "climbing track up tilts backward (-Z)");

        // Rail 1 sits 2.5 m to the right in the primary frame.
        let secondary = require(
            spline.secondary_rail_at(RailIndex(1), TrackPos(30.0)),
            "secondary rail at 30 m",
        );
        assert_vec3_close(
            secondary.world_position,
            primary.world_position + primary.side * 2.5,
            1e-9,
            "secondary rail world offset",
        );

        let state = TrackCameraState {
            track_pos: 30.0,
            rail: RailIndex(1),
            view: TrackView::Cab,
        };
        let cab = require(
            track_follow_pose(
                &spline,
                &state,
                DEFAULT_FOV_Y_RAD,
                DEFAULT_NEAR,
                DEFAULT_FAR,
            ),
            "secondary cab pose",
        );
        let base = secondary.world_position;
        let expected_eye = base + primary.up * 2.4 + primary.direction * 0.2;
        assert_vec3_close(cab.position, expected_eye, 1e-12, "secondary cab eye");
        assert!(
            cab.position.y > base.y,
            "cab eye is above the rail on a grade"
        );
        assert_vec3_close(
            cab.forward,
            primary.direction,
            1e-12,
            "secondary cab forward follows pitch",
        );
        assert_vec3_close(
            cab.up,
            primary.up,
            1e-12,
            "secondary cab up follows pitch/cant",
        );
        assert_vec3_close(
            cab.right,
            primary.side,
            1e-12,
            "secondary cab right follows track side",
        );
        assert!(cab.up.z < 0.0, "cab up tilts backward on a climb");
        assert_orthonormal(&cab, "secondary cab basis");

        // Chase on the secondary rail is based on the secondary rail position.
        let chase_state = TrackCameraState {
            view: TrackView::Chase,
            ..state
        };
        let chase = require(
            track_follow_pose(
                &spline,
                &chase_state,
                DEFAULT_FOV_Y_RAD,
                DEFAULT_NEAR,
                DEFAULT_FAR,
            ),
            "secondary chase pose",
        );
        let chase_eye = base - primary.direction * 27.0 + primary.up * 9.0;
        let chase_target = base + primary.direction * 12.0 + primary.up * 2.0;
        assert_vec3_close(chase.position, chase_eye, 1e-12, "secondary chase eye");
        assert_vec3_close(
            chase.forward,
            (chase_target - chase_eye).normalize(),
            1e-12,
            "secondary chase forward",
        );
        assert_vec3_close(chase.right, primary.side, 1e-12, "secondary chase right");
        let expected_chase_up = (primary.up * 39.0 + primary.direction * 7.0).normalize();
        assert_vec3_close(chase.up, expected_chase_up, 1e-12, "secondary chase up");
        assert_orthonormal(&chase, "secondary chase basis");

        // Rail 0 always uses the primary track position.
        let primary_cab = require(
            track_follow_pose(
                &spline,
                &TrackCameraState {
                    rail: RailIndex::PRIMARY,
                    ..state
                },
                DEFAULT_FOV_Y_RAD,
                DEFAULT_NEAR,
                DEFAULT_FAR,
            ),
            "primary cab pose",
        );
        let expected_primary_eye =
            primary.world_position + primary.up * 2.4 + primary.direction * 0.2;
        assert_vec3_close(
            primary_cab.position,
            expected_primary_eye,
            1e-12,
            "primary cab eye",
        );
        Ok(())
    }

    #[test]
    fn track_follow_rejects_invalid_positions_and_missing_rails() -> Result<()> {
        let spline = TrackAlignment::new().integrate_to(TrackPos(100.0))?;
        let state = TrackCameraState {
            track_pos: 50.0,
            rail: RailIndex::PRIMARY,
            view: TrackView::Cab,
        };
        for track_pos in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.001, 100.001] {
            assert!(
                track_follow_pose(
                    &spline,
                    &TrackCameraState { track_pos, ..state },
                    DEFAULT_FOV_Y_RAD,
                    DEFAULT_NEAR,
                    DEFAULT_FAR,
                )
                .is_none(),
                "track_pos {track_pos} must fail gracefully"
            );
        }
        // Endpoints are inclusive, and missing secondary rails return None.
        for track_pos in [0.0, 100.0] {
            assert!(
                track_follow_pose(
                    &spline,
                    &TrackCameraState { track_pos, ..state },
                    DEFAULT_FOV_Y_RAD,
                    DEFAULT_NEAR,
                    DEFAULT_FAR,
                )
                .is_some(),
                "track_pos {track_pos} is on the spline"
            );
        }
        let missing_rail = TrackCameraState {
            rail: RailIndex(9),
            ..state
        };
        assert!(
            track_follow_pose(
                &spline,
                &missing_rail,
                DEFAULT_FOV_Y_RAD,
                DEFAULT_NEAR,
                DEFAULT_FAR
            )
            .is_none(),
            "unscheduled secondary rail must return None"
        );

        // Invalid lens values still yield a usable pose at valid positions.
        let pose = require(
            track_follow_pose(&spline, &state, f64::NAN, f64::NAN, f64::NAN),
            "sanitized track pose",
        );
        assert!(pose.fov_y > 0.0 && pose.fov_y < PI);
        assert!(pose.near > 0.0 && pose.far > pose.near);
        Ok(())
    }

    #[test]
    fn move_free_fly_moves_in_local_frame_and_normalizes_diagonals() {
        let start = DVec3::new(10.0, 20.0, 30.0);
        let mut state = FreeFlyState {
            position: start,
            yaw: 0.0,
            pitch: 0.0,
        };

        // Forward, right, and up at yaw 0 / pitch 0.
        move_free_fly(&mut state, 1.0, 0.0, 0.0, 1.0, 10.0, 1.0);
        assert_vec3_close(
            state.position,
            start + DVec3::new(0.0, 0.0, 10.0),
            1e-12,
            "forward move",
        );
        state.position = start;
        move_free_fly(&mut state, 0.0, 1.0, 0.0, 0.5, 8.0, 1.0);
        assert_vec3_close(
            state.position,
            start + DVec3::new(4.0, 0.0, 0.0),
            1e-12,
            "right move",
        );
        state.position = start;
        move_free_fly(&mut state, 0.0, 0.0, 1.0, 0.25, 4.0, 2.0);
        assert_vec3_close(
            state.position,
            start + DVec3::new(0.0, 2.0, 0.0),
            1e-12,
            "up move with boost",
        );

        // Yaw +90 turns forward into +X and right into -Z.
        state.yaw = FRAC_PI_2;
        state.position = start;
        move_free_fly(&mut state, 1.0, 0.0, 0.0, 1.0, 5.0, 1.0);
        assert_vec3_close(
            state.position,
            start + DVec3::new(5.0, 0.0, 0.0),
            1e-12,
            "yawed forward move",
        );
        state.position = start;
        move_free_fly(&mut state, 0.0, 1.0, 0.0, 1.0, 5.0, 1.0);
        assert_vec3_close(
            state.position,
            start + DVec3::new(0.0, 0.0, -5.0),
            1e-12,
            "yawed right move",
        );

        // Diagonal input is normalized so it never exceeds the requested speed.
        state.yaw = 0.0;
        state.position = start;
        move_free_fly(&mut state, 1.0, 1.0, 0.0, 1.0, 10.0, 1.0);
        let diagonal = state.position - start;
        assert_close(diagonal.length(), 10.0, 1e-12, "diagonal speed");
        assert_vec3_close(
            diagonal,
            DVec3::new(10.0 / 2.0_f64.sqrt(), 0.0, 10.0 / 2.0_f64.sqrt()),
            1e-12,
            "diagonal direction",
        );

        // Forward + up is also normalized, and positive pitch climbs.
        state.position = start;
        move_free_fly(&mut state, 1.0, 0.0, 1.0, 1.0, 10.0, 1.0);
        assert_close(
            (state.position - start).length(),
            10.0,
            1e-12,
            "forward+up diagonal speed",
        );
        state.pitch = 0.5;
        state.position = start;
        move_free_fly(&mut state, 1.0, 0.0, 0.0, 1.0, 10.0, 1.0);
        let climbed = state.position - start;
        assert_close(climbed.x, 0.0, 1e-12, "pitched move x");
        assert_close(
            climbed.y,
            10.0 * 0.5_f64.sin(),
            1e-12,
            "pitched move climbs",
        );
        assert_close(
            climbed.z,
            10.0 * 0.5_f64.cos(),
            1e-12,
            "pitched move forward",
        );

        // Movement basis clamps pitch exactly like the camera pose.
        state.pitch = 10.0;
        state.position = start;
        move_free_fly(&mut state, 1.0, 0.0, 0.0, 1.0, 10.0, 1.0);
        assert_close(
            (state.position - start).y,
            10.0 * MAX_PITCH_RAD.sin(),
            1e-12,
            "movement pitch clamp",
        );
        // Orientation fields are not modified by movement.
        assert_eq!(state.yaw, 0.0);
        assert_eq!(state.pitch, 10.0);
    }

    #[test]
    fn move_free_fly_ignores_invalid_timing_speed_and_axes() {
        let start = DVec3::new(1.0, 2.0, 3.0);
        let original = FreeFlyState {
            position: start,
            yaw: 0.2,
            pitch: 0.1,
        };
        let ignored: [(f64, f64, f64); 7] = [
            (f64::NAN, 10.0, 1.0),
            (f64::INFINITY, 10.0, 1.0),
            (f64::NEG_INFINITY, 10.0, 1.0),
            (-1.0, 10.0, 1.0),
            (0.0, 10.0, 1.0),
            (1.0, f64::NAN, 1.0),
            (1.0, f64::INFINITY, 1.0),
        ];
        for (dt, speed, boost) in ignored {
            let mut state = original;
            move_free_fly(&mut state, 1.0, 1.0, 1.0, dt, speed, boost);
            assert_eq!(
                state.position, start,
                "dt={dt}, speed={speed} must not move"
            );
        }
        let mut stopped = original;
        move_free_fly(&mut stopped, 1.0, 0.0, 0.0, 1.0, -5.0, 1.0);
        assert_eq!(stopped.position, start, "negative speed must not move");

        // Non-finite axes count as zero; finite axes still work.
        let mut axes = original;
        move_free_fly(
            &mut axes,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            1.0,
            10.0,
            1.0,
        );
        assert_eq!(axes.position, start, "non-finite axes must not move");
        let mut forward_only = original;
        move_free_fly(
            &mut forward_only,
            1.0,
            f64::NAN,
            f64::INFINITY,
            1.0,
            10.0,
            1.0,
        );
        assert_vec3_close(
            forward_only.position - start,
            lh_forward(original.yaw, original.pitch) * 10.0,
            1e-12,
            "finite axis survives non-finite neighbours",
        );

        // A non-finite boost defaults to 1.0; a negative boost clamps to zero.
        let mut defaulted_boost = original;
        move_free_fly(&mut defaulted_boost, 1.0, 0.0, 0.0, 1.0, 10.0, f64::NAN);
        assert_vec3_close(
            defaulted_boost.position - start,
            lh_forward(original.yaw, original.pitch) * 10.0,
            1e-12,
            "non-finite boost defaults to 1",
        );
        let mut negative_boost = original;
        move_free_fly(&mut negative_boost, 1.0, 0.0, 0.0, 1.0, 10.0, -2.0);
        assert_eq!(
            negative_boost.position, start,
            "negative boost must not move"
        );
        let mut zero_speed_boost = original;
        move_free_fly(&mut zero_speed_boost, 1.0, 0.0, 0.0, 1.0, 10.0, 0.0);
        assert_eq!(zero_speed_boost.position, start, "zero boost must not move");

        // A non-finite starting position is left untouched rather than poisoned.
        let mut nan_position = FreeFlyState {
            position: DVec3::new(f64::NAN, 0.0, 0.0),
            ..original
        };
        move_free_fly(&mut nan_position, 1.0, 0.0, 0.0, 1.0, 10.0, 1.0);
        assert!(nan_position.position.x.is_nan());
    }
}
