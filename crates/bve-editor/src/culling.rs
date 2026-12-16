//! `f64` view-frustum extraction and draw-distance culling in native openBVE
//! left-handed world space.
//!
//! The [`Frustum`] is extracted directly from a [`CameraPose`] in `f64` using
//! the same basis, FOV, near/far, and aspect sanitization as the rendered
//! projection. Planes are stored as `(normal, offset)` with unit normals and
//! the convention that a point is inside when `normal.dot(point) + offset >= 0`.
//! Testing in `f64` keeps culling reliable at 45 km route coordinates, where
//! the `f32` render matrices are only just millimetre-accurate.
//!
//! The plane order is `[near, far, left, right, top, bottom]`. A box is tested
//! against all six half-spaces using the box vertex farthest along each plane
//! normal; touching a plane counts as inside. This is the standard
//! conservative p-vertex test: it never rejects a box that actually intersects
//! the frustum, though a box can be kept when it merely straddles the outside
//! of two planes near a frustum corner.
//!
//! Draw distance is measured from the camera to the closest point of the AABB
//! ([`Aabb::distance_to_point`]) and is inclusive at the limit. A box that
//! contains or touches the camera (distance zero) is always kept, even when
//! the draw limit is zero/negative or frustum culling is enabled.

use glam::{DVec3, DVec4};

use crate::camera::{valid_aspect, CameraPose};
use crate::geom::Aabb;

/// Index of the near plane in [`Frustum::planes`].
const NEAR_PLANE: usize = 0;
/// Index of the far plane in [`Frustum::planes`].
const FAR_PLANE: usize = 1;
/// Index of the left plane in [`Frustum::planes`].
const LEFT_PLANE: usize = 2;
/// Index of the right plane in [`Frustum::planes`].
const RIGHT_PLANE: usize = 3;
/// Index of the top plane in [`Frustum::planes`].
const TOP_PLANE: usize = 4;
/// Index of the bottom plane in [`Frustum::planes`].
const BOTTOM_PLANE: usize = 5;

/// Six world-space frustum half-spaces in native openBVE left-handed
/// coordinates.
///
/// The plane order is `[near, far, left, right, top, bottom]`. Each plane is
/// stored as `(nx, ny, nz, d)` with a unit normal and inside is
/// `n.dot(point) + d >= 0`. For a zero, negative, or non-finite aspect ratio
/// the four side planes are left as zero planes, which every point satisfies,
/// so only the near and far planes constrain the frustum.
#[derive(Clone, Copy, Debug)]
pub struct Frustum {
    planes: [DVec4; 6],
}

impl Frustum {
    /// Creates a frustum that accepts every finite point and every valid AABB.
    ///
    /// This is the conservative fallback used when a pose cannot define a
    /// usable view volume.
    #[must_use]
    pub fn all_passing() -> Self {
        Self {
            planes: [DVec4::ZERO; 6],
        }
    }

    /// Extracts the six native left-handed world planes from `pose` and
    /// `aspect`.
    ///
    /// The pose is first orthonormalized and its lens values sanitized exactly
    /// as the camera constructors and [`CameraPose::projection_matrix_rh`] do,
    /// so the frustum matches the rendered projection. A zero, negative, or
    /// non-finite aspect disables the side planes and keeps only near/far. A
    /// pose whose basis or position is unusable yields
    /// [`Frustum::all_passing`] rather than panicking.
    #[must_use]
    pub fn from_camera(pose: &CameraPose, aspect: f64) -> Self {
        // Rebuild through the same sanitization/orthonormalization path as
        // CameraPose so malformed poses cannot produce NaN planes.
        let Some(clean) = CameraPose::from_basis(
            pose.position,
            pose.forward,
            pose.up,
            pose.fov_y,
            pose.near,
            pose.far,
        ) else {
            return Self::all_passing();
        };
        let eye = clean.position;
        let forward = clean.forward;
        let right = clean.right;
        let up = clean.up;
        let near = clean.near;
        let far = clean.far;
        let tan_half = (clean.fov_y * 0.5).tan();
        if !tan_half.is_finite() || tan_half <= 0.0 {
            return Self::all_passing();
        }
        let forward_dot_eye = forward.dot(eye);

        let mut planes = [DVec4::ZERO; 6];
        // near: (p - eye) . forward - near >= 0
        planes[NEAR_PLANE] = normalized_plane(forward, -forward_dot_eye - near);
        // far: far - (p - eye) . forward >= 0
        planes[FAR_PLANE] = normalized_plane(-forward, forward_dot_eye + far);

        if let Some(aspect) = valid_aspect(aspect) {
            let half_width = aspect * tan_half;
            let right_dot_eye = right.dot(eye);
            let up_dot_eye = up.dot(eye);
            // left: (p - eye) . right + half_width * depth >= 0
            planes[LEFT_PLANE] = normalized_plane(
                right + forward * half_width,
                -right_dot_eye - forward_dot_eye * half_width,
            );
            // right: half_width * depth - (p - eye) . right >= 0
            planes[RIGHT_PLANE] = normalized_plane(
                forward * half_width - right,
                right_dot_eye - forward_dot_eye * half_width,
            );
            // top: tan_half * depth - (p - eye) . up >= 0
            planes[TOP_PLANE] = normalized_plane(
                forward * tan_half - up,
                up_dot_eye - forward_dot_eye * tan_half,
            );
            // bottom: tan_half * depth + (p - eye) . up >= 0
            planes[BOTTOM_PLANE] = normalized_plane(
                up + forward * tan_half,
                -up_dot_eye - forward_dot_eye * tan_half,
            );
        }
        Self { planes }
    }

    /// Returns the six world planes in `[near, far, left, right, top, bottom]`
    /// order as `(nx, ny, nz, offset)` with inside `n.dot(p) + offset >= 0`.
    #[must_use]
    pub fn planes(&self) -> &[DVec4; 6] {
        &self.planes
    }

    /// Returns whether `aabb` touches or overlaps the frustum.
    ///
    /// Empty, inverted, or non-finite boxes are never intersecting. For each
    /// plane the box vertex farthest along the plane normal is tested (the
    /// conservative p-vertex test); touching a plane counts as inside.
    #[must_use]
    pub fn intersects_aabb(&self, aabb: &Aabb) -> bool {
        if aabb.is_empty() {
            return false;
        }
        let min = aabb.min;
        let max = aabb.max;
        for plane in &self.planes {
            let normal = plane.truncate();
            let positive = DVec3::new(
                if normal.x >= 0.0 { max.x } else { min.x },
                if normal.y >= 0.0 { max.y } else { min.y },
                if normal.z >= 0.0 { max.z } else { min.z },
            );
            if normal.dot(positive) + plane.w < 0.0 {
                return false;
            }
        }
        true
    }

    /// Returns whether `point` lies inside all six half-spaces (boundaries
    /// included). Non-finite points are never inside.
    #[must_use]
    pub fn contains_point(&self, point: DVec3) -> bool {
        if !point.is_finite() {
            return false;
        }
        self.planes
            .iter()
            .all(|plane| plane.truncate().dot(point) + plane.w >= 0.0)
    }
}

/// Turns a plane `(normal, offset)` into a unit-normal [`DVec4`], or a zero
/// plane when the normal is degenerate so the half-space accepts everything.
fn normalized_plane(normal: DVec3, offset: f64) -> DVec4 {
    let length = normal.length();
    if length.is_finite() && length > 0.0 {
        DVec4::new(
            normal.x / length,
            normal.y / length,
            normal.z / length,
            offset / length,
        )
    } else {
        DVec4::ZERO
    }
}

/// Draw-distance and frustum switches for culling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CullSettings {
    /// Maximum allowed distance in metres from the camera to the closest point
    /// of an AABB. The limit is inclusive.
    pub draw_distance_m: f64,
    /// Whether to apply [`Frustum`] culling in addition to draw distance.
    pub frustum_cull: bool,
}

impl Default for CullSettings {
    fn default() -> Self {
        Self {
            draw_distance_m: 3000.0,
            frustum_cull: true,
        }
    }
}

/// Result counters for one [`cull_aabbs`] pass.
///
/// `total == visible + frustum_rejected + distance_rejected + empty_rejected`
/// and `visible` equals the number of indices written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CullStats {
    /// Number of input bounds tested.
    pub total: usize,
    /// Number of bounds kept as visible.
    pub visible: usize,
    /// Bounds rejected by the frustum test (when enabled).
    pub frustum_rejected: usize,
    /// Bounds whose closest point is beyond the draw distance.
    pub distance_rejected: usize,
    /// Empty, inverted, or non-finite bounds.
    pub empty_rejected: usize,
}

/// Returns whether `aabb` survives draw-distance and frustum culling.
///
/// Empty, inverted, or non-finite boxes are never visible. A box that contains
/// or touches the camera (`distance == 0`) is always kept, even when
/// `frustum_cull` is enabled or the draw limit is zero/negative. Every other
/// box must have its closest point within `settings.draw_distance_m`
/// (inclusive) and, when `settings.frustum_cull` is set, intersect `frustum`.
#[must_use]
pub fn is_aabb_visible(
    aabb: &Aabb,
    pose: &CameraPose,
    frustum: &Frustum,
    settings: &CullSettings,
) -> bool {
    if aabb.is_empty() {
        return false;
    }
    let distance = aabb.distance_to_point(pose.position);
    if distance <= 0.0 {
        return true;
    }
    if distance > settings.draw_distance_m {
        return false;
    }
    !settings.frustum_cull || frustum.intersects_aabb(aabb)
}

/// Culls `bounds` and writes the indices of visible boxes into
/// `visible_indices`.
///
/// The output vector is cleared first and filled in input order. Rejection
/// precedence is: empty/invalid box, then camera-touching boxes kept, then
/// draw distance, then frustum (when enabled). `CullStats::total` is
/// `bounds.len()` and `stats.visible == visible_indices.len()`.
pub fn cull_aabbs(
    bounds: &[Aabb],
    pose: &CameraPose,
    frustum: &Frustum,
    settings: &CullSettings,
    visible_indices: &mut Vec<usize>,
) -> CullStats {
    visible_indices.clear();
    let mut stats = CullStats {
        total: bounds.len(),
        ..CullStats::default()
    };
    for (index, aabb) in bounds.iter().enumerate() {
        if aabb.is_empty() {
            stats.empty_rejected += 1;
            continue;
        }
        let distance = aabb.distance_to_point(pose.position);
        if distance <= 0.0 {
            // Always keep camera-containing / camera-touching boxes.
            stats.visible += 1;
            visible_indices.push(index);
            continue;
        }
        if distance > settings.draw_distance_m {
            stats.distance_rejected += 1;
            continue;
        }
        if settings.frustum_cull && !frustum.intersects_aabb(aabb) {
            stats.frustum_rejected += 1;
            continue;
        }
        stats.visible += 1;
        visible_indices.push(index);
    }
    stats
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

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

    fn unit_pose(eye: DVec3, yaw: f64, pitch: f64) -> CameraPose {
        CameraPose::from_yaw_pitch(
            eye,
            yaw,
            pitch,
            crate::camera::DEFAULT_FOV_Y_RAD,
            crate::camera::DEFAULT_NEAR,
            crate::camera::DEFAULT_FAR,
        )
    }

    fn box_at(center: DVec3, half: f64) -> Aabb {
        Aabb::from_center_half(center, DVec3::splat(half))
    }

    /// Reflects a native left-handed world point into render space
    /// (`z_render = -z_bve`) for the RH view-projection matrices.
    fn render_space(point: DVec3) -> DVec3 {
        DVec3::new(point.x, point.y, -point.z)
    }

    fn settings(draw_distance_m: f64, frustum_cull: bool) -> CullSettings {
        CullSettings {
            draw_distance_m,
            frustum_cull,
        }
    }

    /// Clip-space inside margins for the six clip planes in world-plane order
    /// (`near`, `far`, `left`, `right`, `top`, `bottom`). Positive margins are
    /// inside; a corner behind the eye (`w <= 0`) fails only the near plane.
    fn clip_plane_margins(clip: glam::Vec4) -> [f64; 6] {
        let w = f64::from(clip.w);
        if w.is_nan() || w <= 0.0 {
            return [
                f64::NEG_INFINITY,
                f64::INFINITY,
                f64::INFINITY,
                f64::INFINITY,
                f64::INFINITY,
                f64::INFINITY,
            ];
        }
        let x = f64::from(clip.x);
        let y = f64::from(clip.y);
        let z = f64::from(clip.z);
        [
            z / w,
            (w - z) / w,
            (w + x) / w,
            (w - x) / w,
            (w + y) / w,
            (w - y) / w,
        ]
    }

    fn min_margin(margins: &[f64; 6]) -> f64 {
        margins.iter().copied().fold(f64::INFINITY, f64::min)
    }

    /// Returns whether a single clip plane clearly separates the whole box from
    /// the clip volume (all eight corners outside that same plane by more than
    /// `tolerance` in normalized units).
    fn clip_plane_separates_box(
        view_projection: &glam::Mat4,
        corners: &[DVec3; 8],
        tolerance: f64,
    ) -> bool {
        let mut plane_max = [f64::NEG_INFINITY; 6];
        for corner in corners {
            let clip = *view_projection * render_space(*corner).extend(1.0).as_vec4();
            let margins = clip_plane_margins(clip);
            for (index, margin) in margins.iter().enumerate() {
                plane_max[index] = plane_max[index].max(*margin);
            }
        }
        plane_max.iter().any(|max| *max < -tolerance)
    }

    /// Small deterministic SplitMix64 generator for the property-style test.
    struct Rng {
        state: u64,
    }

    impl Rng {
        fn new(seed: u64) -> Self {
            Self { state: seed }
        }

        fn next_u64(&mut self) -> u64 {
            self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn unit(&mut self) -> f64 {
            (self.next_u64() >> 11) as f64 / (1_u64 << 53) as f64
        }

        fn range(&mut self, low: f64, high: f64) -> f64 {
            low + (high - low) * self.unit()
        }
    }

    #[test]
    fn default_cull_settings_match_spec() {
        let defaults = CullSettings::default();
        assert_eq!(defaults.draw_distance_m, 3000.0);
        assert!(defaults.frustum_cull);
        let stats = CullStats::default();
        assert_eq!(stats.total, 0);
        assert_eq!(stats.visible, 0);
        assert_eq!(stats.frustum_rejected, 0);
        assert_eq!(stats.distance_rejected, 0);
        assert_eq!(stats.empty_rejected, 0);
    }

    #[test]
    fn frustum_classifies_boxes_in_front_behind_left_right_above_below() {
        let pose = unit_pose(DVec3::ZERO, 0.0, 0.0);
        let frustum = Frustum::from_camera(&pose, 16.0 / 9.0);
        assert_eq!(frustum.planes().len(), 6);

        let front = box_at(DVec3::new(0.0, 0.0, 10.0), 0.5);
        assert!(frustum.contains_point(front.center()), "front centre point");
        for corner in front.corners() {
            assert!(
                frustum.contains_point(corner),
                "front box corner {corner:?}"
            );
        }
        assert!(frustum.intersects_aabb(&front), "front box");

        let behind = box_at(DVec3::new(0.0, 0.0, -10.0), 0.5);
        assert!(!frustum.contains_point(behind.center()), "behind point");
        assert!(!frustum.intersects_aabb(&behind), "behind box");

        // At depth 10 m the half-width is ~10.26 m and half-height ~5.77 m.
        let left = box_at(DVec3::new(-20.0, 0.0, 10.0), 0.5);
        let right = box_at(DVec3::new(20.0, 0.0, 10.0), 0.5);
        let above = box_at(DVec3::new(0.0, 20.0, 10.0), 0.5);
        let below = box_at(DVec3::new(0.0, -20.0, 10.0), 0.5);
        for (bounds, what) in [
            (left, "left box"),
            (right, "right box"),
            (above, "above box"),
            (below, "below box"),
        ] {
            assert!(!frustum.contains_point(bounds.center()), "{what} centre");
            assert!(!frustum.intersects_aabb(&bounds), "{what}");
        }

        // Inside the perspective view at the same depth: all corners are kept.
        let inside = box_at(DVec3::new(8.0, 4.0, 10.0), 0.5);
        assert!(frustum.intersects_aabb(&inside), "inside-corner box");
        for corner in inside.corners() {
            assert!(
                frustum.contains_point(corner),
                "inside-corner box corner {corner:?}"
            );
        }
    }

    #[test]
    fn frustum_honours_near_and_far_planes() {
        let pose = CameraPose::from_yaw_pitch(
            DVec3::ZERO,
            0.0,
            0.0,
            crate::camera::DEFAULT_FOV_Y_RAD,
            1.0,
            100.0,
        );
        let frustum = Frustum::from_camera(&pose, 1.5);

        assert!(frustum.intersects_aabb(&box_at(DVec3::new(0.0, 0.0, 10.0), 0.5)));

        // Entirely before the near plane versus straddling it.
        let before_near =
            Aabb::from_corners(DVec3::new(-1.0, -1.0, -5.0), DVec3::new(1.0, 1.0, 0.5));
        assert!(
            !frustum.intersects_aabb(&before_near),
            "box entirely before near plane"
        );
        let straddling_near =
            Aabb::from_corners(DVec3::new(-1.0, -1.0, 0.5), DVec3::new(1.0, 1.0, 2.0));
        assert!(
            frustum.intersects_aabb(&straddling_near),
            "box straddling near plane"
        );

        // Entirely beyond the far plane versus touching it.
        let beyond_far =
            Aabb::from_corners(DVec3::new(-1.0, -1.0, 100.001), DVec3::new(1.0, 1.0, 102.0));
        assert!(
            !frustum.intersects_aabb(&beyond_far),
            "box entirely beyond far plane"
        );
        let touching_far =
            Aabb::from_corners(DVec3::new(-1.0, -1.0, 98.0), DVec3::new(1.0, 1.0, 100.0));
        assert!(
            frustum.intersects_aabb(&touching_far),
            "box touching far plane"
        );

        assert!(
            !frustum.contains_point(DVec3::new(0.0, 0.0, 0.999)),
            "before near"
        );
        assert!(
            frustum.contains_point(DVec3::new(0.0, 0.0, 1.001)),
            "after near"
        );
        assert!(
            frustum.contains_point(DVec3::new(0.0, 0.0, 99.999)),
            "before far"
        );
        assert!(
            !frustum.contains_point(DVec3::new(0.0, 0.0, 100.001)),
            "after far"
        );
    }

    #[test]
    fn perspective_frustum_widens_with_distance_for_off_axis_objects() {
        let pose = unit_pose(DVec3::ZERO, 0.0, 0.0);
        let aspect = 16.0 / 9.0;
        let frustum = Frustum::from_camera(&pose, aspect);
        let tan_half = (crate::camera::DEFAULT_FOV_Y_RAD * 0.5).tan();

        // 20 m off-axis at 50 m is inside the perspective frustum (half-width
        // ~51.3 m) even though an orthographic side bound would reject it.
        let far_off_axis = box_at(DVec3::new(20.0, 0.0, 50.0), 0.5);
        assert!(
            frustum.intersects_aabb(&far_off_axis),
            "off-axis box at 50 m should be visible"
        );
        assert!(frustum.contains_point(far_off_axis.center()));
        let ndc = require(
            pose.world_direction_to_ndc(far_off_axis.center(), aspect),
            "far off-axis ndc",
        );
        assert!(
            ndc.x > 0.0 && ndc.x < 1.0,
            "far off-axis object projects inside NDC x: {ndc:?}"
        );

        // The same lateral offset at 10 m is outside (half-width ~10.3 m).
        let near_off_axis = box_at(DVec3::new(20.0, 0.0, 10.0), 0.5);
        assert!(
            !frustum.intersects_aabb(&near_off_axis),
            "off-axis box at 10 m should be outside"
        );
        assert!(
            pose.world_direction_to_ndc(near_off_axis.center(), aspect)
                .is_none_or(|ndc| ndc.x > 1.0),
            "near off-axis object projects beyond NDC x"
        );

        // Vertical perspective: y = 8 m at depth 20 is inside (half-height
        // ~11.5 m) but y = 8 m at depth 10 is outside (half-height ~5.8 m).
        assert!(frustum.intersects_aabb(&box_at(DVec3::new(0.0, 8.0, 20.0), 0.5)));
        assert!(!frustum.intersects_aabb(&box_at(DVec3::new(0.0, 8.0, 10.0), 0.5)));

        // Exact side boundary at depth 50 m: just inside kept, just outside
        // rejected, and the f32 clip-space projection agrees.
        let limit = 50.0 * tan_half * aspect;
        let inside_point = DVec3::new(limit * 0.999, 0.0, 50.0);
        let outside_point = DVec3::new(limit * 1.001, 0.0, 50.0);
        assert!(frustum.contains_point(inside_point));
        assert!(!frustum.contains_point(outside_point));
        // `view_projection_rh` consumes render-space points (native Z negated).
        let vp = pose.view_projection_rh(aspect);
        let inside_clip = vp * render_space(inside_point).extend(1.0).as_vec4();
        let outside_clip = vp * render_space(outside_point).extend(1.0).as_vec4();
        assert!(f64::from(inside_clip.x / inside_clip.w) < 1.0);
        assert!(f64::from(outside_clip.x / outside_clip.w) > 1.0);
    }

    #[test]
    fn frustum_planes_are_normalized_and_match_projection_boundaries() {
        let pose = CameraPose::from_yaw_pitch(
            DVec3::new(3.0, -2.0, 5.0),
            0.6,
            0.2,
            crate::camera::DEFAULT_FOV_Y_RAD,
            0.5,
            200.0,
        );
        let aspect = 16.0 / 9.0;
        let frustum = Frustum::from_camera(&pose, aspect);
        for (index, plane) in frustum.planes().iter().enumerate() {
            assert_close(
                plane.truncate().length(),
                1.0,
                1e-12,
                "frustum plane normal length",
            );
            assert!(plane.w.is_finite(), "plane {index} offset must be finite");
        }

        let tan_half = (pose.fov_y * 0.5).tan();
        let depth = 10.0;
        let half_width = depth * tan_half * aspect;
        let half_height = depth * tan_half;
        let cases = [
            (pose.right * (half_width * 0.999), true, "right inside"),
            (pose.right * (half_width * 1.001), false, "right outside"),
            (pose.right * (-half_width * 0.999), true, "left inside"),
            (pose.right * (-half_width * 1.001), false, "left outside"),
            (pose.up * (half_height * 0.999), true, "top inside"),
            (pose.up * (half_height * 1.001), false, "top outside"),
            (pose.up * (-half_height * 0.999), true, "bottom inside"),
            (pose.up * (-half_height * 1.001), false, "bottom outside"),
        ];
        let vp = pose.view_projection_rh(aspect);
        for (offset, expected, what) in cases {
            let point = pose.position + pose.forward * depth + offset;
            assert_eq!(frustum.contains_point(point), expected, "f64 {what}");
            let clip = vp * render_space(point).extend(1.0).as_vec4();
            let inside_clip = clip.w > 0.0
                && f64::from(clip.x).abs() <= f64::from(clip.w)
                && f64::from(clip.y).abs() <= f64::from(clip.w)
                && clip.z >= 0.0
                && clip.z <= clip.w;
            assert_eq!(inside_clip, expected, "f32 clip-space {what}");
        }

        // Near/far boundaries in the pose's own frame.
        assert!(frustum.contains_point(pose.position + pose.forward * 0.501));
        assert!(!frustum.contains_point(pose.position + pose.forward * 0.499));
        assert!(frustum.contains_point(pose.position + pose.forward * 199.999));
        assert!(!frustum.contains_point(pose.position + pose.forward * 200.001));
    }

    #[test]
    fn frustum_matches_clip_space_projection_on_random_boxes_and_poses() {
        let mut rng = Rng::new(0x0B5E_2026);
        let mut clearly_inside_points = 0_usize;
        let mut clearly_outside_points = 0_usize;
        let mut clearly_inside_corners = 0_usize;
        let mut boxes_visibly_overlapping = 0_usize;
        let mut boxes_clearly_outside = 0_usize;
        let mut boxes_kept = 0_usize;
        let mut boxes_rejected = 0_usize;

        for _ in 0..40 {
            let eye = DVec3::new(
                rng.range(-25.0, 25.0),
                rng.range(-8.0, 8.0),
                rng.range(-25.0, 25.0),
            );
            let yaw = rng.range(-PI, PI);
            let pitch = rng.range(-1.2, 1.2);
            let fov_y = match rng.next_u64() % 3 {
                0 => 0.6,
                1 => crate::camera::DEFAULT_FOV_Y_RAD,
                _ => 1.3,
            };
            let aspect = match rng.next_u64() % 4 {
                0 => 0.5,
                1 => 1.0,
                2 => 16.0 / 9.0,
                _ => 2.5,
            };
            let pose = CameraPose::from_yaw_pitch(eye, yaw, pitch, fov_y, 0.1, 250.0);
            let frustum = Frustum::from_camera(&pose, aspect);
            let vp = pose.view_projection_rh(aspect);

            // Random points: f64 plane membership must equal clip-volume
            // membership away from the boundaries.
            for _ in 0..20 {
                let point = DVec3::new(
                    rng.range(-40.0, 40.0),
                    rng.range(-20.0, 20.0),
                    rng.range(-40.0, 40.0),
                );
                let clip = vp * render_space(point).extend(1.0).as_vec4();
                let margin = min_margin(&clip_plane_margins(clip));
                let contains = frustum.contains_point(point);
                if margin > 2.0e-3 {
                    clearly_inside_points += 1;
                    assert!(contains, "clip-inside point {point:?} rejected by planes");
                } else if margin < -2.0e-3 {
                    clearly_outside_points += 1;
                    assert!(!contains, "clip-outside point {point:?} accepted by planes");
                }
            }

            // Random boxes: use corners and an interior lattice as witness
            // points for clip-space overlap, then compare with the plane test.
            for _ in 0..12 {
                let center = DVec3::new(
                    rng.range(-35.0, 35.0),
                    rng.range(-15.0, 15.0),
                    rng.range(-35.0, 35.0),
                );
                let half = DVec3::new(
                    rng.range(0.1, 2.5),
                    rng.range(0.1, 2.5),
                    rng.range(0.1, 2.5),
                );
                let bounds = Aabb::from_center_half(center, half);
                let intersects = frustum.intersects_aabb(&bounds);
                let corners = bounds.corners();

                let mut clip_has_inside_witness = false;
                for corner in corners {
                    let clip = vp * render_space(corner).extend(1.0).as_vec4();
                    if min_margin(&clip_plane_margins(clip)) > 2.0e-3 {
                        clip_has_inside_witness = true;
                        clearly_inside_corners += 1;
                        assert!(
                            frustum.contains_point(corner),
                            "clip-inside corner {corner:?} rejected by planes"
                        );
                    }
                }
                for ix in 0..4 {
                    for iy in 0..4 {
                        for iz in 0..4 {
                            let t = DVec3::new(
                                f64::from(ix) / 3.0,
                                f64::from(iy) / 3.0,
                                f64::from(iz) / 3.0,
                            );
                            let point = bounds.min + bounds.size() * t;
                            let clip = vp * render_space(point).extend(1.0).as_vec4();
                            if min_margin(&clip_plane_margins(clip)) > 2.0e-3 {
                                clip_has_inside_witness = true;
                            }
                        }
                    }
                }
                if clip_has_inside_witness {
                    boxes_visibly_overlapping += 1;
                    assert!(
                        intersects,
                        "box with clip-inside witnesses was rejected by planes: {bounds:?}"
                    );
                }
                if clip_plane_separates_box(&vp, &corners, 2.0e-3) {
                    boxes_clearly_outside += 1;
                    assert!(
                        !intersects,
                        "box separated from clip volume by one plane was kept: {bounds:?}"
                    );
                }
                if intersects {
                    boxes_kept += 1;
                } else {
                    boxes_rejected += 1;
                }
            }
        }

        assert!(clearly_inside_points > 0, "random coverage: inside points");
        assert!(
            clearly_outside_points > 0,
            "random coverage: outside points"
        );
        assert!(
            clearly_inside_corners > 0,
            "random coverage: inside corners"
        );
        assert!(
            boxes_visibly_overlapping > 0,
            "random coverage: overlapping boxes"
        );
        assert!(
            boxes_clearly_outside > 0,
            "random coverage: separated boxes"
        );
        assert!(boxes_kept > 0, "random coverage: kept boxes");
        assert!(boxes_rejected > 0, "random coverage: rejected boxes");
    }

    #[test]
    fn frustum_handles_invalid_aspect_conservatively() {
        let pose = CameraPose::from_yaw_pitch(
            DVec3::ZERO,
            0.0,
            0.0,
            crate::camera::DEFAULT_FOV_Y_RAD,
            1.0,
            100.0,
        );
        for bad_aspect in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let frustum = Frustum::from_camera(&pose, bad_aspect);
            assert_eq!(frustum.planes().len(), 6);
            // Side planes are disabled: extreme off-axis in-front points pass.
            assert!(
                frustum.contains_point(DVec3::new(10_000.0, 10_000.0, 50.0)),
                "off-axis point with aspect {bad_aspect}"
            );
            assert!(frustum.intersects_aabb(&box_at(DVec3::new(10_000.0, 10_000.0, 50.0), 1.0)));
            // Near/far planes still reject.
            assert!(
                !frustum.contains_point(DVec3::new(0.0, 0.0, 0.5)),
                "near for aspect {bad_aspect}"
            );
            assert!(
                !frustum.contains_point(DVec3::new(0.0, 0.0, 101.0)),
                "far for aspect {bad_aspect}"
            );
            assert!(!frustum.intersects_aabb(&box_at(DVec3::new(0.0, 0.0, -10.0), 1.0)));
            assert!(!frustum.intersects_aabb(&box_at(DVec3::new(0.0, 0.0, 200.0), 1.0)));
        }

        // Positive extreme aspects clamp to the projection's usable range.
        let narrow = Frustum::from_camera(&pose, 1.0e-9);
        assert!(narrow.contains_point(DVec3::new(0.0, 0.0, 50.0)));
        let wide = Frustum::from_camera(&pose, 1.0e12);
        assert!(wide.contains_point(DVec3::new(0.0, 0.0, 50.0)));
        assert!(wide
            .planes()
            .iter()
            .all(|plane| plane.truncate().length().is_finite()));

        // The projection helpers also stay finite for invalid aspects.
        for bad_aspect in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(pose.projection_matrix_rh(bad_aspect).is_finite());
            assert!(pose.view_projection_rh(bad_aspect).is_finite());
        }
    }

    #[test]
    fn malformed_pose_yields_conservative_frustum() {
        let no_forward = CameraPose {
            position: DVec3::ZERO,
            forward: DVec3::ZERO,
            up: DVec3::Y,
            right: DVec3::X,
            fov_y: crate::camera::DEFAULT_FOV_Y_RAD,
            near: crate::camera::DEFAULT_NEAR,
            far: crate::camera::DEFAULT_FAR,
        };
        let all_passing = Frustum::from_camera(&no_forward, 1.5);
        assert!(all_passing
            .planes()
            .iter()
            .all(|plane| *plane == DVec4::ZERO));
        assert!(all_passing.contains_point(DVec3::new(1.0, 2.0, 3.0)));
        assert!(all_passing.intersects_aabb(&box_at(DVec3::ZERO, 1.0)));

        // Parallel up hint, NaN position, zero position vector: no panic and no
        // false rejection (conservative fallback).
        let parallel_up = CameraPose {
            forward: DVec3::Y,
            up: DVec3::Y,
            ..no_forward
        };
        assert!(Frustum::from_camera(&parallel_up, 1.5).contains_point(DVec3::new(0.0, 5.0, 0.0)));
        let good = unit_pose(DVec3::ZERO, 0.0, 0.0);
        let nan_position = CameraPose {
            position: DVec3::new(f64::NAN, 0.0, 0.0),
            ..good
        };
        assert!(Frustum::from_camera(&nan_position, 1.5).contains_point(DVec3::new(0.0, 0.0, 5.0)));

        // Non-finite points and invalid AABBs are never inside.
        let normal = Frustum::from_camera(&good, 1.5);
        assert!(!normal.contains_point(DVec3::new(f64::NAN, 0.0, 5.0)));
        assert!(!normal.contains_point(DVec3::new(0.0, f64::INFINITY, 5.0)));
        assert!(!normal.intersects_aabb(&Aabb::empty()));
        assert!(!normal.intersects_aabb(&Aabb {
            min: DVec3::new(0.0, 0.0, 30.0),
            max: DVec3::new(1.0, 1.0, 25.0),
        }));
        assert!(!normal.intersects_aabb(&Aabb {
            min: DVec3::new(f64::NAN, -1.0, 1.0),
            max: DVec3::new(1.0, 1.0, 2.0),
        }));
    }

    #[test]
    fn frustum_cull_flag_only_disables_the_frustum_gate() {
        let pose = unit_pose(DVec3::ZERO, 0.0, 0.0);
        let frustum = Frustum::from_camera(&pose, 16.0 / 9.0);
        // Outside the right side plane at 20 m depth, but only ~45 m from the camera.
        let side = box_at(DVec3::new(40.0, 0.0, 20.0), 1.0);
        assert!(
            !frustum.intersects_aabb(&side),
            "side box is outside the frustum"
        );
        assert!(!is_aabb_visible(
            &side,
            &pose,
            &frustum,
            &settings(3000.0, true)
        ));
        assert!(
            is_aabb_visible(&side, &pose, &frustum, &settings(3000.0, false)),
            "disabling frustum culling keeps the in-range side box"
        );

        // A box beyond the draw distance stays rejected whether or not frustum
        // culling is enabled.
        let far_box = box_at(DVec3::new(0.0, 0.0, 4000.0), 1.0);
        assert!(!is_aabb_visible(
            &far_box,
            &pose,
            &frustum,
            &settings(3000.0, true)
        ));
        assert!(!is_aabb_visible(
            &far_box,
            &pose,
            &frustum,
            &settings(3000.0, false)
        ));

        // A box inside both gates is visible either way.
        let front = box_at(DVec3::new(0.0, 0.0, 20.0), 1.0);
        assert!(is_aabb_visible(
            &front,
            &pose,
            &frustum,
            &settings(3000.0, true)
        ));
        assert!(is_aabb_visible(
            &front,
            &pose,
            &frustum,
            &settings(3000.0, false)
        ));
    }

    #[test]
    fn draw_distance_boundary_is_inclusive_and_zero_distance_is_always_kept() {
        let pose = unit_pose(DVec3::ZERO, 0.0, 0.0);
        let frustum = Frustum::from_camera(&pose, 16.0 / 9.0);
        let defaults = CullSettings::default();

        // Closest point is exactly 3000 m away: inclusive limit keeps it.
        let at_edge =
            Aabb::from_corners(DVec3::new(-1.0, -1.0, 3000.0), DVec3::new(1.0, 1.0, 3002.0));
        assert_close(
            at_edge.distance_to_point(pose.position),
            3000.0,
            1e-12,
            "edge distance",
        );
        assert!(frustum.intersects_aabb(&at_edge));
        assert!(
            is_aabb_visible(&at_edge, &pose, &frustum, &defaults),
            "box at exactly the draw-distance edge must be kept"
        );
        // One millimetre beyond the edge is rejected.
        let just_beyond = Aabb::from_corners(
            DVec3::new(-1.0, -1.0, 3000.001),
            DVec3::new(1.0, 1.0, 3002.0),
        );
        assert!(!is_aabb_visible(&just_beyond, &pose, &frustum, &defaults));

        // A box around the camera is always kept, even with a zero draw limit.
        let around_camera = box_at(DVec3::ZERO, 5.0);
        assert_eq!(around_camera.distance_to_point(pose.position), 0.0);
        for draw_distance in [0.0, -1.0] {
            assert!(
                is_aabb_visible(
                    &around_camera,
                    &pose,
                    &frustum,
                    &settings(draw_distance, true)
                ),
                "camera-containing box must be kept with draw distance {draw_distance}"
            );
        }

        // A box touching the camera from behind has distance zero and is kept.
        let touching_behind =
            Aabb::from_corners(DVec3::new(-1.0, -1.0, -5.0), DVec3::new(1.0, 1.0, 0.0));
        assert_eq!(touching_behind.distance_to_point(pose.position), 0.0);
        assert!(
            is_aabb_visible(&touching_behind, &pose, &frustum, &settings(0.0, true)),
            "zero-distance box must always be kept"
        );

        // A box behind but not touching the camera is rejected by the frustum.
        let behind = Aabb::from_corners(DVec3::new(-1.0, -1.0, -5.0), DVec3::new(1.0, 1.0, -1.0));
        assert!(!is_aabb_visible(&behind, &pose, &frustum, &defaults));

        // With a negative limit only zero-distance boxes survive.
        let negative = settings(-1.0, true);
        assert!(is_aabb_visible(&around_camera, &pose, &frustum, &negative));
        assert!(!is_aabb_visible(
            &box_at(DVec3::new(0.0, 0.0, 5.0), 0.5),
            &pose,
            &frustum,
            &negative
        ));
    }

    #[test]
    fn draw_distance_measures_closest_point_not_center() {
        let pose = unit_pose(DVec3::ZERO, 0.0, 0.0);
        let frustum = Frustum::from_camera(&pose, 16.0 / 9.0);
        // A large box whose closest corner is ~2828 m away but whose centre is
        // ~3536 m away and whose far corner is beyond 4000 m.
        let big = Aabb::from_corners(
            DVec3::new(2000.0, -1.0, 2000.0),
            DVec3::new(3000.0, 1.0, 3000.0),
        );
        let closest = big.distance_to_point(pose.position);
        assert_close(
            closest,
            2000.0_f64.hypot(2000.0),
            1e-9,
            "closest-point distance of the big box",
        );
        assert!(
            big.center().distance(pose.position) > 3500.0,
            "the centre is far beyond 3000 m"
        );
        assert!(
            frustum.intersects_aabb(&big),
            "the big box reaches into the frustum"
        );
        assert!(
            is_aabb_visible(&big, &pose, &frustum, &settings(2840.0, true)),
            "closest point (not centre) decides draw-distance visibility"
        );
        assert!(
            !is_aabb_visible(&big, &pose, &frustum, &settings(closest - 1.0e-6, true)),
            "below the closest-point distance the box is rejected"
        );
    }

    #[test]
    fn cull_aabbs_counts_rejections_and_preserves_input_order() {
        let pose = unit_pose(DVec3::ZERO, 0.0, 0.0);
        let frustum = Frustum::from_camera(&pose, 16.0 / 9.0);
        let bounds = vec![
            box_at(DVec3::new(0.0, 0.0, 20.0), 1.0),    // 0: visible
            box_at(DVec3::new(0.0, 0.0, -20.0), 1.0),   // 1: frustum rejected
            box_at(DVec3::new(0.0, 0.0, 4000.0), 1.0),  // 2: distance rejected
            Aabb::empty(),                              // 3: empty
            box_at(DVec3::ZERO, 3.0),                   // 4: contains camera
            box_at(DVec3::new(3.0, 1.0, 8.0), 0.5),     // 5: visible
            box_at(DVec3::new(0.0, 0.0, -5000.0), 1.0), // 6: distance checked before frustum
            Aabb {
                min: DVec3::new(f64::NAN, -1.0, 0.0),
                max: DVec3::new(1.0, 1.0, 2.0),
            }, // 7: non-finite -> empty
            Aabb {
                min: DVec3::new(0.0, 0.0, 30.0),
                max: DVec3::new(1.0, 1.0, 25.0),
            }, // 8: inverted -> empty
        ];

        let defaults = CullSettings::default();
        let mut visible = vec![99_usize, 100];
        let stats = cull_aabbs(&bounds, &pose, &frustum, &defaults, &mut visible);
        assert_eq!(visible, vec![0, 4, 5], "visible indices in input order");
        assert_eq!(
            stats,
            CullStats {
                total: 9,
                visible: 3,
                frustum_rejected: 1,
                distance_rejected: 2,
                empty_rejected: 3,
            }
        );
        assert_eq!(
            stats.total,
            stats.visible + stats.frustum_rejected + stats.distance_rejected + stats.empty_rejected,
            "stats buckets must partition the input"
        );
        for (index, bounds) in bounds.iter().enumerate() {
            assert_eq!(
                visible.contains(&index),
                is_aabb_visible(bounds, &pose, &frustum, &defaults),
                "is_aabb_visible agreement for box {index}"
            );
        }

        // Re-run with the frustum disabled and a short draw distance: the
        // output vector is cleared and refilled, and rejection precedence puts
        // distance before frustum.
        let short_and_no_frustum = settings(10.0, false);
        let stats = cull_aabbs(
            &bounds,
            &pose,
            &frustum,
            &short_and_no_frustum,
            &mut visible,
        );
        assert_eq!(visible, vec![4, 5]);
        assert_eq!(
            stats,
            CullStats {
                total: 9,
                visible: 2,
                frustum_rejected: 0,
                distance_rejected: 4,
                empty_rejected: 3,
            }
        );

        // Empty input clears any previous result.
        let stats = cull_aabbs(&[], &pose, &frustum, &defaults, &mut visible);
        assert!(visible.is_empty());
        assert_eq!(stats, CullStats::default());
    }

    #[test]
    fn frustum_and_culling_stay_precise_at_45_km() {
        // A target ~32.8 km from the origin (the stress coordinate from the
        // brief), viewed from the origin along the exact direction to it.
        let target = DVec3::new(-3589.0, -21.0, 32606.0);
        let eye = DVec3::ZERO;
        let to_target = target - eye;
        let yaw = to_target.x.atan2(to_target.z);
        let pitch = to_target.y.atan2(to_target.x.hypot(to_target.z));
        let pose = CameraPose::from_yaw_pitch(
            eye,
            yaw,
            pitch,
            crate::camera::DEFAULT_FOV_Y_RAD,
            crate::camera::DEFAULT_NEAR,
            crate::camera::DEFAULT_FAR,
        );
        let aspect = 16.0 / 9.0;
        let frustum = Frustum::from_camera(&pose, aspect);

        assert!(
            frustum.contains_point(target),
            "45 km target must be inside the f64 frustum"
        );
        let ndc = require(
            pose.world_direction_to_ndc(target, aspect),
            "45 km target ndc",
        );
        assert!(
            ndc.x.abs() < 1e-9 && ndc.y.abs() < 1e-9,
            "target aimed at directly should project to NDC (0, 0), got {ndc:?}"
        );
        let target_box = box_at(target, 5.0);
        assert!(frustum.intersects_aabb(&target_box));

        // Default 3000 m draw distance rejects the 32.8 km target...
        assert!(!is_aabb_visible(
            &target_box,
            &pose,
            &frustum,
            &CullSettings::default()
        ));
        // ...and the limit is inclusive to 1e-6 m at 45 km scale.
        let distance = target_box.distance_to_point(pose.position);
        assert!(distance > 30_000.0, "target is tens of kilometres away");
        assert!(is_aabb_visible(
            &target_box,
            &pose,
            &frustum,
            &settings(distance, true)
        ));
        assert!(!is_aabb_visible(
            &target_box,
            &pose,
            &frustum,
            &settings(distance - 1.0e-6, true)
        ));
        assert!(is_aabb_visible(
            &target_box,
            &pose,
            &frustum,
            &settings(40_000.0, true)
        ));

        // Far-plane precision at 45 km: 1 mm inside is kept, 1 mm beyond is
        // rejected, using the same aimed pose.
        let far_distance = 45_000.0;
        let far_pose = CameraPose::from_yaw_pitch(
            eye,
            yaw,
            pitch,
            crate::camera::DEFAULT_FOV_Y_RAD,
            crate::camera::DEFAULT_NEAR,
            far_distance,
        );
        let far_frustum = Frustum::from_camera(&far_pose, aspect);
        let inside_far = eye + pose.forward * (far_distance - 0.001);
        let outside_far = eye + pose.forward * (far_distance + 0.001);
        assert!(
            far_frustum.contains_point(inside_far),
            "1 mm inside a 45 km far plane must be kept"
        );
        assert!(
            !far_frustum.contains_point(outside_far),
            "1 mm beyond a 45 km far plane must be rejected"
        );

        // A camera standing at 45 km still classifies nearby boxes correctly.
        let far_eye = DVec3::new(45_000.0, -12.0, 32_000.0);
        let far_camera = CameraPose::from_yaw_pitch(
            far_eye,
            0.4,
            0.01,
            crate::camera::DEFAULT_FOV_Y_RAD,
            crate::camera::DEFAULT_NEAR,
            crate::camera::DEFAULT_FAR,
        );
        let far_camera_frustum = Frustum::from_camera(&far_camera, aspect);
        let ahead = far_eye + far_camera.forward * 80.0;
        let behind = far_eye - far_camera.forward * 80.0;
        let ahead_box = box_at(ahead, 2.0);
        assert!(
            far_camera_frustum.intersects_aabb(&ahead_box),
            "ahead of 45 km camera"
        );
        assert!(
            !far_camera_frustum.intersects_aabb(&box_at(behind, 2.0)),
            "behind 45 km camera"
        );
        // A 1e-6 m draw-distance difference is resolved at 45 km.
        let ahead_distance = ahead_box.distance_to_point(far_eye);
        assert!(is_aabb_visible(
            &ahead_box,
            &far_camera,
            &far_camera_frustum,
            &settings(ahead_distance, true)
        ));
        assert!(!is_aabb_visible(
            &ahead_box,
            &far_camera,
            &far_camera_frustum,
            &settings(ahead_distance - 1.0e-6, true)
        ));
    }
}
