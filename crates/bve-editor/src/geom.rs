//! Shared `f64` geometry primitives for culling, BVH picking, and RTE transforms.
//!
//! All positions and directions here are in openBVE's native **left-handed**
//! world (`+X` right, `+Y` up, `+Z` forward). Renderer conversions happen only
//! at the GPU boundary.

use glam::{DMat4, DVec3};

const RAY_EPSILON: f64 = 1.0e-12;

/// A world-space `f64` ray used for CPU picking and BVH queries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    /// Ray origin in native openBVE world coordinates.
    pub origin: DVec3,
    /// Unit ray direction in native openBVE world coordinates.
    pub direction: DVec3,
}

impl Ray {
    /// Builds a ray with a normalized direction. Returns `None` for a zero or
    /// non-finite direction.
    #[must_use]
    pub fn new(origin: DVec3, direction: DVec3) -> Option<Self> {
        if !origin.is_finite() || !direction.is_finite() {
            return None;
        }
        let length = direction.length();
        if length <= RAY_EPSILON || !length.is_finite() {
            return None;
        }
        Some(Self {
            origin,
            direction: direction / length,
        })
    }

    /// Returns the point at distance `t` along the ray.
    #[must_use]
    pub fn point_at(self, t: f64) -> DVec3 {
        self.origin + self.direction * t
    }
}

/// Axis-aligned bounding box in native openBVE `f64` world coordinates.
///
/// An empty box is represented by `min > max` on at least one axis. The
/// renderer and picking code treat empty boxes as never visible/pickable.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    /// Minimum corner.
    pub min: DVec3,
    /// Maximum corner.
    pub max: DVec3,
}

impl Aabb {
    /// Creates an empty box at the origin.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            min: DVec3::splat(f64::INFINITY),
            max: DVec3::splat(f64::NEG_INFINITY),
        }
    }

    /// Builds a box from two arbitrary corners, sorting each axis.
    #[must_use]
    pub fn from_corners(a: DVec3, b: DVec3) -> Self {
        Self {
            min: a.min(b),
            max: a.max(b),
        }
    }

    /// Builds a box from a center and half extents.
    #[must_use]
    pub fn from_center_half(center: DVec3, half: DVec3) -> Self {
        let half = half.abs();
        Self {
            min: center - half,
            max: center + half,
        }
    }

    /// Builds a box enclosing all `points`. Returns an empty box for an empty
    /// iterator or non-finite input.
    #[must_use]
    pub fn from_points<I>(points: I) -> Self
    where
        I: IntoIterator<Item = DVec3>,
    {
        let mut bounds = Self::empty();
        for point in points {
            bounds = bounds.expanded(point);
        }
        bounds
    }

    /// Returns whether the box has content: all six bounds are finite and
    /// `min <= max` on every axis.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.min.is_finite() && self.max.is_finite() && self.min.cmple(self.max).all()
    }

    /// Returns whether the box has no usable extent.
    #[must_use]
    pub fn is_empty(self) -> bool {
        !self.is_valid()
    }

    /// Returns the box center.
    #[must_use]
    pub fn center(self) -> DVec3 {
        (self.min + self.max) * 0.5
    }

    /// Returns the box half extents.
    #[must_use]
    pub fn half_extents(self) -> DVec3 {
        (self.max - self.min) * 0.5
    }

    /// Returns the full size along each axis.
    #[must_use]
    pub fn size(self) -> DVec3 {
        self.max - self.min
    }

    /// Returns the surface area, used by BVH split heuristics.
    #[must_use]
    pub fn surface_area(self) -> f64 {
        if self.is_empty() {
            return 0.0;
        }
        let size = self.size();
        2.0 * (size.x * size.y + size.y * size.z + size.z * size.x)
    }

    /// Expands the box to include `point`. Non-finite points are ignored.
    #[must_use]
    pub fn expanded(self, point: DVec3) -> Self {
        if !point.is_finite() {
            return self;
        }
        Self {
            min: self.min.min(point),
            max: self.max.max(point),
        }
    }

    /// Returns the smallest box enclosing both inputs.
    #[must_use]
    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    /// Returns the smallest box enclosing both inputs, growing from empty.
    #[must_use]
    pub fn merged(self, other: Self) -> Self {
        self.union(other)
    }

    /// Returns the eight corners in `(min, max)` bit order.
    #[must_use]
    pub fn corners(self) -> [DVec3; 8] {
        [
            DVec3::new(self.min.x, self.min.y, self.min.z),
            DVec3::new(self.max.x, self.min.y, self.min.z),
            DVec3::new(self.min.x, self.max.y, self.min.z),
            DVec3::new(self.max.x, self.max.y, self.min.z),
            DVec3::new(self.min.x, self.min.y, self.max.z),
            DVec3::new(self.max.x, self.min.y, self.max.z),
            DVec3::new(self.min.x, self.max.y, self.max.z),
            DVec3::new(self.max.x, self.max.y, self.max.z),
        ]
    }

    /// Bound an affine transform by summing each input axis's independent
    /// interval. Negative, mirrored and sheared axes work without enumerating
    /// eight corners for every placement in every frame.
    #[must_use]
    pub fn transformed(self, matrix: DMat4) -> Self {
        if self.is_empty() {
            return self;
        }
        let x = matrix.x_axis.truncate();
        let y = matrix.y_axis.truncate();
        let z = matrix.z_axis.truncate();
        let t = matrix.w_axis.truncate();
        let (xa, xb) = (x * self.min.x, x * self.max.x);
        let (ya, yb) = (y * self.min.y, y * self.max.y);
        let (za, zb) = (z * self.min.z, z * self.max.z);
        let result = Self {
            min: xa.min(xb) + ya.min(yb) + za.min(zb) + t,
            max: xa.max(xb) + ya.max(yb) + za.max(zb) + t,
        };
        if result.is_valid() {
            result
        } else {
            Self::empty()
        }
    }

    /// Returns the squared distance from `point` to the closest point on the
    /// box. Inside points have distance zero.
    #[must_use]
    pub fn distance_squared_to_point(self, point: DVec3) -> f64 {
        let closest = point.clamp(self.min, self.max);
        (point - closest).length_squared()
    }

    /// Returns the distance from `point` to the closest point on the box.
    #[must_use]
    pub fn distance_to_point(self, point: DVec3) -> f64 {
        self.distance_squared_to_point(point).sqrt()
    }

    /// Slab ray/AABB test. Returns the entry distance when the ray intersects
    /// the box within `[t_min, t_max]`.
    #[must_use]
    pub fn intersects_ray(self, ray: &Ray, t_min: f64, t_max: f64) -> Option<f64> {
        if self.is_empty() {
            return None;
        }
        let mut near = t_min;
        let mut far = t_max;
        for axis in 0..3 {
            let origin = ray.origin[axis];
            let direction = ray.direction[axis];
            if direction.abs() <= RAY_EPSILON {
                if origin < self.min[axis] || origin > self.max[axis] {
                    return None;
                }
                continue;
            }
            let inverse = 1.0 / direction;
            let mut a = (self.min[axis] - origin) * inverse;
            let mut b = (self.max[axis] - origin) * inverse;
            if a > b {
                std::mem::swap(&mut a, &mut b);
            }
            near = near.max(a);
            far = far.min(b);
            if near > far {
                return None;
            }
        }
        (far >= 0.0).then_some(near)
    }

    /// Returns the four side planes / corners for debugging overlays.
    #[must_use]
    pub fn closest_point_on_surface(self, point: DVec3) -> DVec3 {
        let mut closest = point.clamp(self.min, self.max);
        let inside = point.cmple(self.max).all() && point.cmpge(self.min).all();
        if inside {
            let dx = (point.x - self.min.x)
                .abs()
                .min((point.x - self.max.x).abs());
            let dy = (point.y - self.min.y)
                .abs()
                .min((point.y - self.max.y).abs());
            let dz = (point.z - self.min.z)
                .abs()
                .min((point.z - self.max.z).abs());
            if dx <= dy && dx <= dz {
                closest.x = if (point.x - self.min.x).abs() <= (point.x - self.max.x).abs() {
                    self.min.x
                } else {
                    self.max.x
                };
            } else if dy <= dz {
                closest.y = if (point.y - self.min.y).abs() <= (point.y - self.max.y).abs() {
                    self.min.y
                } else {
                    self.max.y
                };
            } else {
                closest.z = if (point.z - self.min.z).abs() <= (point.z - self.max.z).abs() {
                    self.min.z
                } else {
                    self.max.z
                };
            }
        }
        closest
    }
}

#[cfg(test)]
mod tests {
    use super::{Aabb, Ray};
    use glam::{DMat4, DVec3};

    #[test]
    fn ray_aabb_hits_and_misses() {
        let box_ = Aabb::from_corners(DVec3::new(-1.0, -1.0, -1.0), DVec3::new(1.0, 1.0, 1.0));
        let ray = Ray::new(DVec3::new(0.0, 0.0, -5.0), DVec3::new(0.0, 0.0, 1.0));
        let Some(ray) = ray else {
            panic!("valid ray");
        };
        let hit = box_.intersects_ray(&ray, 0.0, 100.0);
        assert!(hit.is_some_and(|t| (t - 4.0).abs() < 1e-12));
        let miss = Ray::new(DVec3::new(2.0, 0.0, -5.0), DVec3::new(0.0, 0.0, 1.0));
        let Some(miss) = miss else {
            panic!("valid miss");
        };
        assert!(box_.intersects_ray(&miss, 0.0, 100.0).is_none());
        let behind = Ray::new(DVec3::new(0.0, 0.0, 5.0), DVec3::new(0.0, 0.0, 1.0));
        let Some(behind) = behind else {
            panic!("valid behind ray");
        };
        assert!(box_.intersects_ray(&behind, 0.0, 100.0).is_none());
    }

    #[test]
    fn transformed_bounds_cover_corners() {
        let bounds = Aabb::from_corners(DVec3::new(-1.0, 0.0, -2.0), DVec3::new(3.0, 4.0, 2.0));
        let transform = DMat4::from_translation(DVec3::new(45000.0, -3.5, 32000.0));
        let moved = bounds.transformed(transform);
        assert!((moved.min.x - 44999.0).abs() < 1e-9);
        assert!((moved.max.z - 32002.0).abs() < 1e-9);
        assert!(moved.is_valid());
    }

    #[test]
    fn affine_intervals_match_corner_extrema() {
        let b = Aabb::from_corners(DVec3::new(-4., 1., -3.), DVec3::new(2., 8., 24.));
        for i in -60..=60 {
            let mut m = DMat4::from_rotation_y(i as f64 / 13.)
                * DMat4::from_scale(DVec3::new(-1.2, 0.4, 1.05));
            m.z_axis.x += 0.12;
            m.w_axis = DVec3::new(41000., -10., 54000.).extend(1.);
            let corners = Aabb::from_points(b.corners().map(|p| m.transform_point3(p)));
            let bounds = b.transformed(m);
            assert!(
                bounds.min.distance(corners.min) < 1e-10
                    && bounds.max.distance(corners.max) < 1e-10
            );
        }
    }

    #[test]
    fn empty_union_is_identity() {
        let bounds = Aabb::from_corners(DVec3::ZERO, DVec3::ONE);
        assert_eq!(Aabb::empty().union(bounds), bounds);
        assert_eq!(bounds.union(Aabb::empty()), bounds);
        assert!(Aabb::empty().is_empty());
    }
}
