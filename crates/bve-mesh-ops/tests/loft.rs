//! Integration tests for track-spline lofting.
//!
//! Every test avoids `unwrap`/`expect`; helpers return `Result` so a failed
//! setup reports the missing value instead of panicking on an `Option`.

use bve_core::alignment::IntegrationMode;
use bve_core::{
    CantMm, CurveEvent, CurveRadius, HeightEvent, IntegrationOptions, Meters, PitchEvent,
    PitchPermille, RailIndex, RouteDocument, TrackAlignment, TrackPos, TrackSpline,
};
use bve_formats::{Material, Mesh, MeshSourceFormat, SubMesh};
use bve_mesh_ops::loft::{loft_track_spline, LoftOptions};
use bve_mesh_ops::{MeshOpError, Result as OpResult};
use glam::{DVec2, DVec3};

/// Boxed-error result used by the tests.
type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Unwraps an `Option` with a descriptive message instead of `unwrap`/`expect`.
fn require<T>(value: Option<T>, label: &str) -> Result<T, Box<dyn std::error::Error>> {
    value.ok_or_else(|| format!("expected {label}").into())
}

/// Asserts two `f64` values agree within `tolerance`.
fn assert_close(actual: f64, expected: f64, tolerance: f64, label: &str) {
    let difference = (actual - expected).abs();
    assert!(
        difference <= tolerance,
        "{label}: actual {actual}, expected {expected}, difference {difference:e}, tolerance {tolerance:e}"
    );
}

/// Asserts two world-space vectors agree within `tolerance` metres/units.
fn assert_vec_close(actual: DVec3, expected: DVec3, tolerance: f64, label: &str) {
    let difference = actual.distance(expected);
    assert!(
        difference <= tolerance,
        "{label}: actual {actual:?}, expected {expected:?}, difference {difference:e}, tolerance {tolerance:e}"
    );
}

/// Asserts a normal is unit length.
fn assert_unit(vector: DVec3, label: &str) {
    assert_close(vector.length(), 1.0, 1.0e-12, label);
}

/// Independent Newell normal for a face, matching `SubMesh::face_normal`'s
/// algebraic sign convention (the same convention the loft winding contract
/// uses). Returns `None` for a degenerate face.
fn polygon_normal(submesh: &SubMesh, face_index: usize) -> Option<DVec3> {
    let face = submesh.faces.get(face_index)?;
    let count = face.indices.len();
    let mut normal = DVec3::ZERO;
    for offset in 0..count {
        let current = usize::try_from(*face.indices.get(offset)?).ok()?;
        let next = usize::try_from(*face.indices.get((offset + 1) % count)?).ok()?;
        let a = submesh.vertices.get(current)?.position;
        let b = submesh.vertices.get(next)?.position;
        normal.x += (a.y - b.y) * (a.z + b.z);
        normal.y += (a.z - b.z) * (a.x + b.x);
        normal.z += (a.x - b.x) * (a.y + b.y);
    }
    let length = normal.length();
    (length > 1.0e-20).then(|| normal / length)
}

/// Expected ring positions per the loft sampling contract: the step grid plus
/// block boundaries (default openBVE block mode) or signed-radius-change
/// samples (smooth PCHIP mode). Plain spline grid samples are not copied.
fn expected_ring_positions(spline: &TrackSpline, start: f64, end: f64, step: f64) -> Vec<f64> {
    let mut positions = vec![start, end];
    let steps = ((end - start) / step).ceil();
    let steps = if steps.is_finite() && steps >= 0.0 {
        steps as usize
    } else {
        0
    };
    for index in 1..=steps {
        let position = start + step * index as f64;
        if position > start && position < end {
            positions.push(position);
        }
    }
    match spline.mode() {
        IntegrationMode::OpenBveBlock => {
            let block_length = spline.block_length().0;
            if block_length.is_finite() && block_length > 0.0 {
                let first_index = (start / block_length).floor() + 1.0;
                let end_index = (end / block_length).ceil();
                let count = end_index - first_index;
                if count.is_finite() && count > 0.0 {
                    for offset in 0..count as usize {
                        let boundary = (first_index + offset as f64) * block_length;
                        if boundary > start && boundary < end {
                            positions.push(boundary);
                        }
                    }
                }
            }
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
    positions
}

/// Independent implementation of the 2D profile normal contract.
fn expected_local_normal(profile: &[(DVec2, f32)], index: usize, closed: bool) -> Option<DVec2> {
    let count = profile.len();
    let segment_normal = |segment: usize| -> Option<DVec2> {
        let a = profile.get(segment)?.0;
        let b = profile.get((segment + 1) % count)?.0;
        let delta = b - a;
        let length = delta.length();
        (length > 0.0).then(|| DVec2::new(delta.y, -delta.x) / length)
    };
    let normal = if closed {
        let previous = segment_normal((index + count - 1) % count)?;
        let next = segment_normal(index)?;
        let sum = previous + next;
        if sum.length() > 1.0e-12 {
            sum.normalize()
        } else {
            next
        }
    } else if index == 0 {
        segment_normal(0)?
    } else if index + 1 == count {
        segment_normal(count - 2)?
    } else {
        let previous = segment_normal(index - 1)?;
        let next = segment_normal(index)?;
        let sum = previous + next;
        if sum.length() > 1.0e-12 {
            sum.normalize()
        } else {
            next
        }
    };
    Some(normal)
}

/// 7-point CCW profile shaped like a rectangle (`x` in `-0.8..=0.8`, `y` in
/// `-0.2..=1.2`) whose bottom-left corner is cut diagonally by the closing
/// edge. The top edge midpoint has normal `+up`, the bottom-right and top-right
/// corners have diagonal outward normals, and the first and last vertices are
/// edge midpoints so both cap fans (forward from vertex 0, and reversed from
/// vertex `n - 1`) avoid degenerate collinear triangles.
fn rectangle_profile() -> Vec<(DVec2, f32)> {
    vec![
        (DVec2::new(0.0, -0.2), 0.0),
        (DVec2::new(0.8, -0.2), 0.125),
        (DVec2::new(0.8, 0.6), 0.25),
        (DVec2::new(0.8, 1.2), 0.375),
        (DVec2::new(0.0, 1.2), 0.5),
        (DVec2::new(-0.8, 1.2), 0.625),
        (DVec2::new(-0.8, 0.6), 0.75),
    ]
}

/// Curved, canted, and pitched alignment whose PCHIP spline breaks fall at
/// 17.5 m (curve/cant), 22.0 m (height), and 33.25 m (pitch). Only the signed
/// radius change at 17.5 m adds a loft ring; pitch and height are smooth.
fn curved_canted_pitched_alignment() -> TrackAlignment {
    TrackAlignment {
        curves: vec![
            CurveEvent {
                track_pos: TrackPos(0.0),
                radius: CurveRadius(320.0),
                cant: CantMm(90.0),
            },
            CurveEvent {
                track_pos: TrackPos(17.5),
                radius: CurveRadius(420.0),
                cant: CantMm(40.0),
            },
        ],
        pitches: vec![
            PitchEvent {
                track_pos: TrackPos(0.0),
                permille: PitchPermille(14.0),
            },
            PitchEvent {
                track_pos: TrackPos(33.25),
                permille: PitchPermille(-6.0),
            },
        ],
        heights: vec![HeightEvent {
            track_pos: TrackPos(22.0),
            height: Meters(5.0),
        }],
        ..TrackAlignment::default()
    }
}

/// Integrates [`curved_canted_pitched_alignment`] over 0..60 m at 1 m in the
/// explicit smooth PCHIP mode.
fn curved_canted_pitched_spline() -> Result<TrackSpline, Box<dyn std::error::Error>> {
    Ok(curved_canted_pitched_alignment().integrate(
        IntegrationOptions::new(TrackPos(0.0), TrackPos(60.0), Meters(1.0))
            .with_mode(IntegrationMode::SmoothPchip),
    )?)
}

/// Returns the message of an expected `MeshOpError::InvalidData`.
fn invalid_message<T>(
    result: OpResult<T>,
    label: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    match result {
        Ok(_) => Err(format!("{label}: expected InvalidData, got Ok").into()),
        Err(MeshOpError::InvalidData { message }) => Ok(message),
        Err(other) => Err(format!("{label}: expected InvalidData, got {other:?}").into()),
    }
}

fn assert_invalid_contains<T>(result: OpResult<T>, needle: &str, label: &str) -> TestResult {
    let message = invalid_message(result, label)?;
    assert!(
        message.contains(needle),
        "{label}: message {message:?} should contain {needle:?}"
    );
    Ok(())
}

#[test]
fn loft_options_defaults_and_builders() {
    let options = LoftOptions::new(
        RailIndex(2),
        TrackPos(3.0),
        TrackPos(9.0),
        vec![(DVec2::new(0.0, 0.0), 0.0), (DVec2::new(0.0, 1.0), 1.0)],
        Material::default(),
    );
    assert_eq!(options.rail, RailIndex(2));
    assert_eq!(options.start, TrackPos(3.0));
    assert_eq!(options.end, TrackPos(9.0));
    assert_eq!(options.step, Meters(1.0));
    assert!(!options.closed_profile);
    assert!(!options.cap_start);
    assert!(!options.cap_end);
    assert!(!options.double_sided);
    assert_eq!(options.v_scale, 1.0);
    assert_eq!(options.name, None);
    assert_eq!(options.profile.len(), 2);

    let built = options
        .clone()
        .with_step(Meters(2.5))
        .with_closed_profile()
        .with_caps(true, false)
        .with_double_sided()
        .with_v_scale(0.25)
        .with_name("lofted");
    assert_eq!(built.step, Meters(2.5));
    assert!(built.closed_profile);
    assert!(built.cap_start);
    assert!(!built.cap_end);
    assert!(built.double_sided);
    assert_eq!(built.v_scale, 0.25);
    assert_eq!(built.name.as_deref(), Some("lofted"));
    // Builder chaining must not mutate the original struct.
    assert_eq!(options.step, Meters(1.0));
    assert!(!options.closed_profile);
    assert_eq!(options.name, None);
}

#[test]
fn straight_wall_loft_has_exact_layout_uvs_and_normals() -> TestResult {
    let spline = TrackAlignment::new().integrate_to(TrackPos(10.0))?;
    let profile = vec![
        (DVec2::new(0.0, 0.0), 0.25_f32),
        (DVec2::new(0.0, 2.0), 0.75_f32),
    ];
    let material = Material {
        color: [200, 180, 160, 255],
        daytime_texture: Some("wall.png".to_owned()),
        ..Material::default()
    };
    let options = LoftOptions::new(
        RailIndex::PRIMARY,
        TrackPos(0.0),
        TrackPos(10.0),
        profile.clone(),
        material.clone(),
    )
    .with_step(Meters(1.0))
    .with_v_scale(0.5)
    .with_double_sided()
    .with_name("straight wall");

    let mesh = loft_track_spline(&spline, &options)?;
    assert_eq!(mesh.submeshes.len(), 1);
    assert_eq!(mesh.vertex_count(), 22);
    assert_eq!(mesh.face_count(), 10);
    assert_eq!(mesh.triangle_count(), 20);
    assert_eq!(mesh.validate(), Ok(()));

    let submesh = require(mesh.submeshes.first(), "single submesh")?;
    assert_eq!(submesh.name.as_deref(), Some("straight wall"));
    assert_eq!(submesh.material, material);
    assert_eq!(
        submesh.provenance.source_format,
        MeshSourceFormat::Generated
    );
    assert_eq!(submesh.provenance.builder_index, 0);
    assert_eq!(submesh.provenance.material_index, 0);
    assert_eq!(submesh.provenance.source_path, None);
    assert_eq!(submesh.provenance.first_line, 0);
    assert_eq!(submesh.provenance.last_line, 0);

    let bounds = require(mesh.bounds(), "mesh bounds")?;
    assert_eq!(bounds.min, DVec3::new(0.0, 0.0, 0.0));
    assert_eq!(bounds.max, DVec3::new(0.0, 2.0, 10.0));

    // 11 rings at 0, 1, ..., 10 m; two profile points per ring.
    for ring in 0..=10_usize {
        let position = ring as f64;
        let bottom = require(submesh.vertices.get(ring * 2), "bottom vertex")?;
        let top = require(submesh.vertices.get(ring * 2 + 1), "top vertex")?;
        assert_eq!(
            bottom.position,
            DVec3::new(0.0, 0.0, position),
            "bottom position at ring {ring}"
        );
        assert_eq!(
            top.position,
            DVec3::new(0.0, 2.0, position),
            "top position at ring {ring}"
        );
        assert_eq!(bottom.normal, DVec3::X, "bottom normal at ring {ring}");
        assert_eq!(top.normal, DVec3::X, "top normal at ring {ring}");
        assert_eq!(bottom.uv, DVec2::new(0.25, position * 0.5));
        assert_eq!(top.uv, DVec2::new(0.75, position * 0.5));
    }

    // Quad vertex order is `[ring_i j, ring_i j+1, ring_{i+1} j+1, ring_{i+1} j]`.
    for ring in 0..10_usize {
        let face = require(submesh.faces.get(ring), "side quad")?;
        let base = (ring * 2) as u32;
        assert_eq!(
            face.indices,
            vec![base, base + 1, base + 3, base + 2],
            "quad indices at ring {ring}"
        );
        assert!(face.double_sided, "double-sided flag at ring {ring}");
    }

    // The wall runs bottom -> top, so the algebraic Newell normal is +X and
    // agrees with the smooth side normals.
    let first_normal = require(polygon_normal(submesh, 0), "first quad normal")?;
    assert_vec_close(
        first_normal,
        DVec3::X,
        1.0e-12,
        "first quad geometric normal",
    );
    for ring in 0..10_usize {
        let face_normal = require(polygon_normal(submesh, ring), "quad general normal")?;
        assert_vec_close(face_normal, DVec3::X, 1.0e-12, "side quad geometric normal");
    }
    for (index, vertex) in submesh.vertices.iter().enumerate() {
        assert_unit(vertex.normal, &format!("side vertex {index} normal"));
        assert!(vertex.normal.dot(first_normal) > 0.999_999);
    }

    // The default options remain single-sided.
    let single_sided = LoftOptions::new(
        RailIndex::PRIMARY,
        TrackPos(0.0),
        TrackPos(10.0),
        profile,
        Material::default(),
    );
    let default_mesh = loft_track_spline(&spline, &single_sided)?;
    let default_submesh = require(default_mesh.submeshes.first(), "default submesh")?;
    assert!(default_submesh.faces.iter().all(|face| !face.double_sided));
    assert_eq!(default_submesh.name, None);
    assert_eq!(default_submesh.vertices.len(), 22);
    assert_eq!(default_submesh.faces.len(), 10);
    Ok(())
}

#[test]
fn curved_canted_pitched_tube_matches_track_frames_and_caps() -> TestResult {
    let spline = curved_canted_pitched_spline()?;
    let profile = rectangle_profile();
    let point_count = profile.len();
    let expected_positions = expected_ring_positions(&spline, 0.0, 60.0, 1.0);
    // `step = 1` gives the 61 integer rings 0..=60. Only the signed-radius
    // change at 17.5 m adds a ring: pitch at 33.25 m (smooth PCHIP) and height
    // at 22.0 m do not, and the spline's phase-shifted grid samples (18.5,
    // 34.25, ...) must not leak into a step-controlled loft.
    assert_eq!(
        expected_positions.len(),
        62,
        "step 1 on a 1 m PCHIP spline must yield 61 grid rings + the 17.5 m curvature break"
    );
    assert!(expected_positions.contains(&17.5));
    for excluded in [18.5_f64, 33.25, 34.25, 59.25] {
        assert!(
            !expected_positions.contains(&excluded),
            "spline grid sample {excluded} m must not add a ring"
        );
    }
    for spline_break in [17.5_f64, 22.0, 33.25] {
        assert!(
            spline
                .samples()
                .iter()
                .any(|sample| sample.track_pos.0 == spline_break),
            "PCHIP spline should expose its break at {spline_break} m"
        );
    }
    assert_eq!(expected_positions.first().copied(), Some(0.0));
    assert_eq!(expected_positions.last().copied(), Some(60.0));

    let material = Material {
        color: [180, 200, 220, 255],
        daytime_texture: Some("tube.png".to_owned()),
        ..Material::default()
    };
    let options = LoftOptions::new(
        RailIndex::PRIMARY,
        TrackPos(0.0),
        TrackPos(60.0),
        profile.clone(),
        material.clone(),
    )
    .with_step(Meters(1.0))
    .with_closed_profile()
    .with_caps(true, true)
    .with_double_sided()
    .with_v_scale(0.5)
    .with_name("curved tube");

    let mesh = loft_track_spline(&spline, &options)?;
    assert_eq!(mesh.validate(), Ok(()));
    assert_eq!(mesh.submeshes.len(), 1);
    let submesh = require(mesh.submeshes.first(), "single submesh")?;
    assert_eq!(submesh.name.as_deref(), Some("curved tube"));
    assert_eq!(submesh.material, material);
    assert_eq!(
        submesh.provenance.source_format,
        MeshSourceFormat::Generated
    );

    let ring_count = expected_positions.len();
    let side_vertex_count = ring_count * point_count;
    let side_face_count = (ring_count - 1) * point_count;
    let cap_triangle_count = point_count - 2;
    let start_cap_base = side_vertex_count;
    let end_cap_base = side_vertex_count + point_count;
    assert_eq!(submesh.vertices.len(), side_vertex_count + 2 * point_count);
    assert_eq!(
        submesh.faces.len(),
        side_face_count + 2 * cap_triangle_count
    );
    assert_eq!(
        mesh.vertex_count(),
        expected_positions.len() * point_count + 2 * point_count
    );
    assert_eq!(
        mesh.face_count(),
        (expected_positions.len() - 1) * point_count + 2 * (point_count - 2)
    );
    assert_eq!(
        mesh.triangle_count(),
        (expected_positions.len() - 1) * point_count * 2 + 2 * (point_count - 2)
    );

    let start_frame = require(spline.follow(TrackPos(0.0)), "start frame")?;
    let end_frame = require(spline.follow(TrackPos(60.0)), "end frame")?;

    // Cant and pitch really affect the frames: the side/up basis is rolled and
    // the forward direction is pitched, not planar.
    assert!(start_frame.cant.0 > 0.05, "start cant should be ~90 mm");
    assert!(start_frame.up.x > 0.01, "cant should tilt up toward +X");
    assert!(
        start_frame.side.y < -0.01,
        "cant should roll the side vector"
    );
    assert!(
        start_frame.direction.y > 0.01,
        "start pitch should tilt direction upward"
    );
    assert!(
        end_frame.direction.y < -0.005,
        "pitch transition at 33.25 m should make the end direction descend"
    );
    assert!(end_frame.cant.0 > 0.03, "end cant should persist");

    // Every side vertex must equal `follower.local_to_world((x, y, 0))` exactly.
    for (ring_index, &position) in expected_positions.iter().enumerate() {
        let follower = require(spline.follow(TrackPos(position)), "ring follower")?;
        for (profile_index, &(local, u)) in profile.iter().enumerate() {
            let vertex_index = ring_index * point_count + profile_index;
            let vertex = require(submesh.vertices.get(vertex_index), "side vertex")?;
            let expected = follower.local_to_world(DVec3::new(local.x, local.y, 0.0));
            assert_eq!(
                vertex.position, expected,
                "ring {ring_index} at {position} m profile {profile_index}"
            );
            assert_eq!(vertex.uv.x, f64::from(u), "side u at ring {ring_index}");
            assert_close(
                vertex.uv.y,
                (position - 0.0) * 0.5,
                1.0e-12,
                "side v formula",
            );
            assert_unit(vertex.normal, "side normal");

            // Analytic smooth normal from adjacent local segments.
            let local_normal = require(
                expected_local_normal(&profile, profile_index, true),
                "expected local normal",
            )?;
            let expected_normal = follower.side * local_normal.x + follower.up * local_normal.y;
            assert_vec_close(vertex.normal, expected_normal, 1.0e-12, "side normal");
        }
    }

    // Side quads use the documented index order and wind outward (their
    // algebraic normal agrees with the smooth vertex normals).
    for ring_index in 0..ring_count - 1 {
        for profile_index in 0..point_count {
            let face_index = ring_index * point_count + profile_index;
            let face = require(submesh.faces.get(face_index), "side face")?;
            let next_profile = (profile_index + 1) % point_count;
            let a = ring_index * point_count + profile_index;
            let b = ring_index * point_count + next_profile;
            let c = (ring_index + 1) * point_count + next_profile;
            let d = (ring_index + 1) * point_count + profile_index;
            assert_eq!(
                face.indices,
                vec![a as u32, b as u32, c as u32, d as u32],
                "side quad order at ring {ring_index} segment {profile_index}"
            );
            assert!(face.double_sided, "double-sided side quad");
            let geometric = require(polygon_normal(submesh, face_index), "side quad normal")?;
            let mut smooth_sum = DVec3::ZERO;
            for vertex_index in [a, b, c, d] {
                let vertex = require(submesh.vertices.get(vertex_index), "quad vertex")?;
                smooth_sum += vertex.normal;
            }
            let smooth = smooth_sum.normalize_or_zero();
            assert!(
                geometric.dot(smooth) > 0.8,
                "side quad {face_index} should wind outward: geometric {geometric:?}, smooth {smooth:?}"
            );

            // For the convex CCW rectangle, every local expected normal points
            // away from the profile centre.
            if ring_index == 0 {
                let local_normal = require(
                    expected_local_normal(&profile, profile_index, true),
                    "outward local normal",
                )?;
                let point = profile[profile_index].0;
                let outward = point - DVec2::new(0.0, 0.5);
                assert!(
                    local_normal.dot(outward) > 0.0,
                    "profile point {profile_index} normal {local_normal:?} should point outward"
                );
            }
        }
    }

    // Known points: the top edge midpoint normal is exactly +up, and the
    // bottom-right / top-right corners have diagonal outward normals.
    let bottom_mid = require(submesh.vertices.first(), "bottom midpoint")?;
    let top_mid = require(submesh.vertices.get(4), "top midpoint")?;
    let bottom_right = require(submesh.vertices.get(1), "bottom-right corner")?;
    let top_right = require(submesh.vertices.get(3), "top-right corner")?;
    assert_vec_close(
        top_mid.normal,
        start_frame.up,
        1.0e-12,
        "top midpoint normal",
    );
    let bottom_local = require(
        expected_local_normal(&profile, 0, true),
        "bottom midpoint expected normal",
    )?;
    assert_vec_close(
        bottom_mid.normal,
        start_frame.side * bottom_local.x + start_frame.up * bottom_local.y,
        1.0e-12,
        "bottom midpoint normal",
    );
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    assert_vec_close(
        top_right.normal,
        (start_frame.side + start_frame.up) * diagonal,
        1.0e-12,
        "top-right corner normal",
    );
    assert_vec_close(
        bottom_right.normal,
        (start_frame.side - start_frame.up) * diagonal,
        1.0e-12,
        "bottom-right corner normal",
    );
    assert!(top_mid.normal.dot(start_frame.up) > 0.999_999);

    // Cant makes vertices at the same local height differ in world Y, and
    // pitch lifts the ring at 10 m above the origin.
    let ring_10 = expected_positions
        .iter()
        .position(|position| *position == 10.0)
        .ok_or("expected a ring at 10 m")?;
    let at_10 = require(spline.follow(TrackPos(10.0)), "follower at 10 m")?;
    let ten_bottom_mid = require(
        submesh.vertices.get(ring_10 * point_count),
        "bottom midpoint at 10 m",
    )?;
    let ten_bottom_right = require(
        submesh.vertices.get(ring_10 * point_count + 1),
        "bottom-right at 10 m",
    )?;
    let ten_top_mid = require(
        submesh.vertices.get(ring_10 * point_count + 4),
        "top midpoint at 10 m",
    )?;
    let cant_drop = ten_bottom_right.position.y - ten_bottom_mid.position.y;
    assert!(
        cant_drop.abs() > 1.0e-3,
        "cant should change world Y across a profile edge (got {cant_drop})"
    );
    assert_close(
        cant_drop,
        0.8 * at_10.side.y,
        1.0e-12,
        "cant drop equals side.y * dx",
    );
    let vertical_extent = ten_top_mid.position.y - ten_bottom_mid.position.y;
    assert!(
        (vertical_extent - 1.4).abs() > 1.0e-4,
        "cant/pitch should shorten the projected vertical extent (got {vertical_extent})"
    );
    assert!(
        at_10.world_position.y > 0.05,
        "positive pitch should lift the 10 m ring, got {}",
        at_10.world_position.y
    );
    assert!(
        end_frame.world_position.y < at_10.world_position.y,
        "negative pitch after 33.25 m should lower the end ring"
    );
    assert!(
        submesh
            .vertices
            .iter()
            .any(|vertex| vertex.position.y > 0.1),
        "pitched tube must leave the XZ plane"
    );

    // ---- Caps ----
    // Start cap: dedicated vertices repeat ring 0 positions, normal -direction,
    // and normalized profile-bounds UVs.
    let width = 1.6_f64;
    let height = 1.4_f64;
    for (profile_index, &(local, _)) in profile.iter().enumerate() {
        let start_vertex = require(
            submesh.vertices.get(start_cap_base + profile_index),
            "start cap vertex",
        )?;
        let expected_position = start_frame.local_to_world(DVec3::new(local.x, local.y, 0.0));
        assert_eq!(
            start_vertex.position, expected_position,
            "start cap position {profile_index}"
        );
        assert_eq!(start_vertex.normal, -start_frame.direction);
        let expected_u = (local.x - (-0.8)) / width;
        let expected_v = (1.2 - local.y) / height;
        assert_close(start_vertex.uv.x, expected_u, 1.0e-12, "start cap u");
        assert_close(start_vertex.uv.y, expected_v, 1.0e-12, "start cap v");
        assert!(start_vertex.uv.x >= 0.0 && start_vertex.uv.x <= 1.0);
        assert!(start_vertex.uv.y >= 0.0 && start_vertex.uv.y <= 1.0);

        let end_vertex = require(
            submesh.vertices.get(end_cap_base + profile_index),
            "end cap vertex",
        )?;
        let expected_end = end_frame.local_to_world(DVec3::new(local.x, local.y, 0.0));
        assert_eq!(
            end_vertex.position, expected_end,
            "end cap position {profile_index}"
        );
        assert_eq!(end_vertex.normal, end_frame.direction);
        assert_close(end_vertex.uv.x, expected_u, 1.0e-12, "end cap u");
        assert_close(end_vertex.uv.y, expected_v, 1.0e-12, "end cap v");
    }

    // Start cap fan uses reversed profile order; end cap fan uses profile order.
    for fan in 0..cap_triangle_count {
        let start_face_index = side_face_count + fan;
        let start_face = require(submesh.faces.get(start_face_index), "start cap face")?;
        let k = fan + 1;
        assert_eq!(
            start_face.indices,
            vec![
                (start_cap_base + point_count - 1) as u32,
                (start_cap_base + point_count - 1 - k) as u32,
                (start_cap_base + point_count - 2 - k) as u32,
            ],
            "start cap fan triangle {fan}"
        );
        assert!(start_face.double_sided);
        let normal = require(
            polygon_normal(submesh, start_face_index),
            "start cap normal",
        )?;
        assert!(
            normal.dot(-start_frame.direction) > 1.0 - 1.0e-10,
            "start cap triangle {fan} must face -start direction"
        );

        let end_face_index = side_face_count + cap_triangle_count + fan;
        let end_face = require(submesh.faces.get(end_face_index), "end cap face")?;
        assert_eq!(
            end_face.indices,
            vec![
                end_cap_base as u32,
                (end_cap_base + k) as u32,
                (end_cap_base + k + 1) as u32,
            ],
            "end cap fan triangle {fan}"
        );
        assert!(end_face.double_sided);
        let normal = require(polygon_normal(submesh, end_face_index), "end cap normal")?;
        assert!(
            normal.dot(end_frame.direction) > 1.0 - 1.0e-10,
            "end cap triangle {fan} must face +end direction"
        );
    }

    // Cap UVs span the full 0..=1 square in both axes.
    for cap_base in [start_cap_base, end_cap_base] {
        let cap_vertices = submesh
            .vertices
            .get(cap_base..cap_base + point_count)
            .ok_or("cap vertex range")?;
        let min_u = cap_vertices
            .iter()
            .map(|vertex| vertex.uv.x)
            .fold(f64::INFINITY, f64::min);
        let max_u = cap_vertices
            .iter()
            .map(|vertex| vertex.uv.x)
            .fold(f64::NEG_INFINITY, f64::max);
        let min_v = cap_vertices
            .iter()
            .map(|vertex| vertex.uv.y)
            .fold(f64::INFINITY, f64::min);
        let max_v = cap_vertices
            .iter()
            .map(|vertex| vertex.uv.y)
            .fold(f64::NEG_INFINITY, f64::max);
        assert_close(min_u, 0.0, 1.0e-12, "cap min u");
        assert_close(max_u, 1.0, 1.0e-12, "cap max u");
        assert_close(min_v, 0.0, 1.0e-12, "cap min v");
        assert_close(max_v, 1.0, 1.0e-12, "cap max v");
    }
    Ok(())
}

#[test]
fn caps_are_created_only_when_requested() -> TestResult {
    let spline = curved_canted_pitched_spline()?;
    let profile = rectangle_profile();
    let point_count = profile.len();
    let expected_positions = expected_ring_positions(&spline, 0.0, 60.0, 1.0);
    let side_vertex_count = expected_positions.len() * point_count;
    let side_face_count = (expected_positions.len() - 1) * point_count;
    let cap_triangle_count = point_count - 2;
    let base = LoftOptions::new(
        RailIndex::PRIMARY,
        TrackPos(0.0),
        TrackPos(60.0),
        profile,
        Material::default(),
    )
    .with_step(Meters(1.0))
    .with_closed_profile();

    let uncapped = loft_track_spline(&spline, &base)?;
    let uncapped_submesh = require(uncapped.submeshes.first(), "uncapped submesh")?;
    assert_eq!(uncapped_submesh.vertices.len(), side_vertex_count);
    assert_eq!(uncapped_submesh.faces.len(), side_face_count);
    assert_eq!(uncapped.validate(), Ok(()));

    let start_frame = require(spline.follow(TrackPos(0.0)), "start frame")?;
    let end_frame = require(spline.follow(TrackPos(60.0)), "end frame")?;

    for (cap_start, cap_end) in [(true, false), (false, true), (true, true)] {
        let options = base.clone().with_caps(cap_start, cap_end);
        let mesh = loft_track_spline(&spline, &options)?;
        assert_eq!(mesh.validate(), Ok(()));
        let submesh = require(mesh.submeshes.first(), "capped submesh")?;
        let expected_caps = usize::from(cap_start) + usize::from(cap_end);
        assert_eq!(
            submesh.vertices.len(),
            side_vertex_count + expected_caps * point_count,
            "vertex count for caps ({cap_start}, {cap_end})"
        );
        assert_eq!(
            submesh.faces.len(),
            side_face_count + expected_caps * cap_triangle_count,
            "face count for caps ({cap_start}, {cap_end})"
        );

        // Side geometry (positions, smooth normals, UVs) is untouched by caps.
        let side_prefix = submesh
            .vertices
            .get(..side_vertex_count)
            .ok_or("side prefix")?;
        let uncapped_prefix = uncapped_submesh
            .vertices
            .get(..side_vertex_count)
            .ok_or("uncapped prefix")?;
        assert_eq!(
            side_prefix, uncapped_prefix,
            "cap flags must not alter side vertices"
        );
        let side_faces = submesh.faces.get(..side_face_count).ok_or("side faces")?;
        let uncapped_faces = uncapped_submesh
            .faces
            .get(..side_face_count)
            .ok_or("uncapped faces")?;
        assert_eq!(
            side_faces, uncapped_faces,
            "cap flags must not alter side faces"
        );

        let mut next_base = side_vertex_count;
        if cap_start {
            let cap_vertices = submesh
                .vertices
                .get(next_base..next_base + point_count)
                .ok_or("start cap vertices")?;
            for vertex in cap_vertices {
                assert_eq!(vertex.normal, -start_frame.direction);
            }
            for fan in 0..cap_triangle_count {
                let face = require(submesh.faces.get(side_face_count + fan), "start cap face")?;
                let normal = require(polygon_normal(submesh, side_face_count + fan), "cap normal")?;
                assert!(normal.dot(-start_frame.direction) > 1.0 - 1.0e-10);
                assert_eq!(face.indices.len(), 3);
            }
            next_base += point_count;
        }
        if cap_end {
            let cap_vertices = submesh
                .vertices
                .get(next_base..next_base + point_count)
                .ok_or("end cap vertices")?;
            for vertex in cap_vertices {
                assert_eq!(vertex.normal, end_frame.direction);
            }
            let first_end_face = side_face_count + if cap_start { cap_triangle_count } else { 0 };
            for fan in 0..cap_triangle_count {
                let normal = require(polygon_normal(submesh, first_end_face + fan), "cap normal")?;
                assert!(normal.dot(end_frame.direction) > 1.0 - 1.0e-10);
            }
        }
        let expected_base = side_vertex_count + expected_caps * point_count;
        assert_eq!(submesh.vertices.len(), expected_base);
    }
    Ok(())
}

#[test]
fn secondary_rail_loft_uses_offset_origin_and_primary_frame() -> TestResult {
    // Rail 10002 starts 2 m left of Track 0 and rises 0.5 m; it shifts to 2.5 m
    // left at 25 m and ends at 50 m. The route curves right with cant.
    let source = concat!(
        "With Track\r\n",
        "0, Track.Curve(300; 100)\r\n",
        "0, Track.RailStart(10002; -2; 0.5; 4)\r\n",
        "25, Track.Rail(10002; -2.5; 0.5; 4)\r\n",
        "50, Track.RailEnd(10002; -2.5; 0.5)\r\n",
    );
    let document = RouteDocument::from_text("secondary-loft.csv", source)?;
    let spline = document.index().integrate(
        IntegrationOptions::to(TrackPos(60.0)).with_mode(IntegrationMode::SmoothPchip),
    )?;
    let profile = vec![
        (DVec2::new(0.0, 0.0), 0.0_f32),
        (DVec2::new(0.0, 1.0), 0.5_f32),
        (DVec2::new(0.0, 2.0), 1.0_f32),
    ];
    let point_count = profile.len();
    let options = LoftOptions::new(
        RailIndex(10002),
        TrackPos(0.0),
        TrackPos(50.0),
        profile.clone(),
        Material::default(),
    )
    .with_step(Meters(1.0))
    .with_v_scale(0.25)
    .with_name("rail 10002 wall");
    let mesh = loft_track_spline(&spline, &options)?;
    assert_eq!(mesh.validate(), Ok(()));
    let submesh = require(mesh.submeshes.first(), "secondary rail submesh")?;
    let expected_positions = expected_ring_positions(&spline, 0.0, 50.0, 1.0);
    assert_eq!(expected_positions.len(), 51);
    assert_eq!(submesh.vertices.len(), 51 * point_count);
    assert_eq!(submesh.faces.len(), 50 * (point_count - 1));

    let primary_at_0 = require(spline.follow(TrackPos(0.0)), "primary at 0")?;
    let primary_at_25 = require(spline.follow(TrackPos(25.0)), "primary at 25")?;
    let primary_at_50 = require(spline.follow(TrackPos(50.0)), "primary at 50")?;

    for (ring_index, &position) in expected_positions.iter().enumerate() {
        let secondary = require(
            spline.secondary_rail_at(RailIndex(10002), TrackPos(position)),
            "secondary rail 10002 frame",
        )?;
        let primary = require(spline.follow(TrackPos(position)), "primary frame")?;
        // Orientation comes from the primary follower; origin from the rail.
        assert_eq!(secondary.primary.side, primary.side);
        assert_eq!(secondary.primary.up, primary.up);
        assert_eq!(secondary.primary.direction, primary.direction);
        for (profile_index, &(local, u)) in profile.iter().enumerate() {
            let vertex = require(
                submesh
                    .vertices
                    .get(ring_index * point_count + profile_index),
                "rail 10002 vertex",
            )?;
            let expected = secondary.world_position
                + secondary.primary.side * local.x
                + secondary.primary.up * local.y;
            assert_eq!(
                vertex.position, expected,
                "rail 10002 vertex at {position} m profile {profile_index}"
            );
            // It must also equal the primary frame's mapping of offset + local.
            let combined = primary.local_to_world(DVec3::new(
                secondary.offset.x.0 + local.x,
                secondary.offset.y.0 + local.y,
                0.0,
            ));
            assert_vec_close(vertex.position, combined, 1.0e-12, "combined rail mapping");
            assert_eq!(vertex.uv.x, f64::from(u));
            assert_close(vertex.uv.y, position * 0.25, 1.0e-12, "rail 10002 v");
        }
        // The rail origin is the secondary world position, not the primary's.
        let origin_vertex = require(
            submesh.vertices.get(ring_index * point_count),
            "origin vertex",
        )?;
        assert_eq!(origin_vertex.position, secondary.world_position);
        assert!(
            origin_vertex.position.distance(primary.world_position) > 1.0e-3,
            "rail 10002 offset must move the origin away from Track 0"
        );
    }

    // Far along the offset has interpolated to -2.5 m; after the rail's end the
    // schedule is undefined even though Track 0 continues.
    let rail_at_25 = require(
        spline.secondary_rail_at(RailIndex(10002), TrackPos(25.0)),
        "rail 10002 at 25 m",
    )?;
    assert_close(rail_at_25.offset.x.0, -2.5, 1.0e-12, "rail 10002 x at 25 m");
    assert_close(rail_at_25.offset.y.0, 0.5, 1.0e-12, "rail 10002 y at 25 m");
    assert_eq!(
        rail_at_25.world_position,
        primary_at_25.local_to_world(DVec3::new(-2.5, 0.5, 0.0))
    );
    let rail_at_50 = require(
        spline.secondary_rail_at(RailIndex(10002), TrackPos(50.0)),
        "rail 10002 at 50 m",
    )?;
    assert_eq!(
        rail_at_50.world_position,
        primary_at_50.local_to_world(DVec3::new(-2.5, 0.5, 0.0))
    );
    let rail_at_0 = require(
        spline.secondary_rail_at(RailIndex(10002), TrackPos(0.0)),
        "rail 10002 at 0 m",
    )?;
    assert_eq!(
        rail_at_0.world_position,
        primary_at_0.local_to_world(DVec3::new(-2.0, 0.5, 0.0))
    );

    // Normals use the primary frame: the vertical rail-1 wall faces +side.
    let top_vertex = require(submesh.vertices.get(2), "rail 10002 top vertex")?;
    assert_vec_close(
        top_vertex.normal,
        primary_at_0.side,
        1.0e-12,
        "rail 10002 wall normal",
    );

    // The rail has ended at 50 m: lofting beyond its lifetime must fail with a
    // diagnostic naming the rail and the first unsupported track position.
    let beyond = LoftOptions::new(
        RailIndex(10002),
        TrackPos(50.0),
        TrackPos(60.0),
        profile.clone(),
        Material::default(),
    )
    .with_step(Meters(1.0));
    let message = invalid_message(loft_track_spline(&spline, &beyond), "rail 10002 beyond end")?;
    assert!(
        message.contains("rail 10002"),
        "message {message:?} should name rail 10002"
    );
    assert!(
        message.contains("track position 51"),
        "message {message:?} should name the first missing position (51 m)"
    );

    // A rail that was never started fails at the first sample.
    let unknown = LoftOptions::new(
        RailIndex(9),
        TrackPos(0.0),
        TrackPos(5.0),
        profile,
        Material::default(),
    )
    .with_step(Meters(1.0));
    let message = invalid_message(loft_track_spline(&spline, &unknown), "undefined rail 9")?;
    assert!(
        message.contains("rail 9"),
        "message {message:?} should name rail 9"
    );
    assert!(
        message.contains("track position 0"),
        "message {message:?} should name position 0"
    );
    Ok(())
}

#[test]
fn sampling_uses_step_with_block_and_curvature_breaks() -> TestResult {
    let profile = vec![
        (DVec2::new(0.0, 0.0), 0.0_f32),
        (DVec2::new(0.0, 1.0), 1.0_f32),
    ];

    // --- SmoothPchip: signed-radius change at 3 m adds a ring; the smooth
    // pitch event at 7 m does not, and pre-integrated grid samples do not. ---
    let alignment = TrackAlignment {
        curves: vec![CurveEvent {
            track_pos: TrackPos(3.0),
            radius: CurveRadius(500.0),
            cant: CantMm(50.0),
        }],
        pitches: vec![PitchEvent {
            track_pos: TrackPos(7.0),
            permille: PitchPermille(10.0),
        }],
        ..TrackAlignment::default()
    };
    let spline = alignment.integrate(
        IntegrationOptions::new(TrackPos(0.0), TrackPos(10.0), Meters(2.0))
            .with_mode(IntegrationMode::SmoothPchip),
    )?;
    for event in [3.0_f64, 7.0] {
        assert!(
            spline
                .samples()
                .iter()
                .any(|sample| sample.track_pos.0 == event),
            "spline samples should break at event {event} m"
        );
    }
    let options = LoftOptions::new(
        RailIndex::PRIMARY,
        TrackPos(0.0),
        TrackPos(10.0),
        profile.clone(),
        Material::default(),
    )
    .with_step(Meters(2.0));
    let mesh = loft_track_spline(&spline, &options)?;
    let submesh = require(mesh.submeshes.first(), "curvature sampling submesh")?;
    let expected = expected_ring_positions(&spline, 0.0, 10.0, 2.0);
    // Step grid: 0, 2, 4, 6, 8, 10. The signed-radius change at 3 m adds 3.
    // The spline's own samples are 0, 2, 3, 5, 7, 9, 10: the phase-shifted 5
    // and 9 and the smooth pitch break at 7 must not become rings.
    assert_eq!(expected, vec![0.0, 2.0, 3.0, 4.0, 6.0, 8.0, 10.0]);
    assert!(
        !expected.contains(&7.0),
        "a smooth pitch event must not add a ring"
    );
    assert!(
        !expected.contains(&5.0) && !expected.contains(&9.0),
        "plain spline grid samples must not add rings"
    );
    assert_eq!(submesh.vertices.len(), expected.len() * 2);
    // A two-point open profile produces one quad per ring interval.
    assert_eq!(submesh.faces.len(), expected.len() - 1);
    for (ring_index, &position) in expected.iter().enumerate() {
        let follower = require(spline.follow(TrackPos(position)), "sampled follower")?;
        let vertex = require(submesh.vertices.get(ring_index * 2), "sampled vertex")?;
        assert_eq!(
            vertex.position, follower.world_position,
            "ring {ring_index} should sit at {position} m"
        );
        assert_close(vertex.uv.y, position, 1.0e-12, "v equals track offset");
    }
    assert_eq!(expected.first().copied(), Some(0.0));
    assert_eq!(expected.last().copied(), Some(10.0));
    for pair in expected.windows(2) {
        if let [left, right] = pair {
            assert!(
                right - left <= 2.0 + 1.0e-9,
                "gap {left}..{right} must not exceed the requested 2 m step"
            );
        }
    }

    // --- A 1 m-integrated PCHIP spline lofted with step 5 m: only the 3 m
    // curvature break subdivides the grid. The 1 m spline sampling must not
    // make this 1 m-dense. ---
    let fine_spline = alignment.integrate(
        IntegrationOptions::new(TrackPos(0.0), TrackPos(10.0), Meters(1.0))
            .with_mode(IntegrationMode::SmoothPchip),
    )?;
    let coarse_options = LoftOptions::new(
        RailIndex::PRIMARY,
        TrackPos(0.0),
        TrackPos(10.0),
        profile.clone(),
        Material::default(),
    )
    .with_step(Meters(5.0));
    let coarse_mesh = loft_track_spline(&fine_spline, &coarse_options)?;
    let coarse_submesh = require(coarse_mesh.submeshes.first(), "coarse mesh")?;
    let coarse_expected = expected_ring_positions(&fine_spline, 0.0, 10.0, 5.0);
    assert_eq!(coarse_expected, vec![0.0, 3.0, 5.0, 10.0]);
    assert_eq!(coarse_submesh.vertices.len(), 4 * 2);
    assert_eq!(coarse_submesh.faces.len(), 3);
    for (ring_index, &position) in coarse_expected.iter().enumerate() {
        let follower = require(fine_spline.follow(TrackPos(position)), "coarse follower")?;
        let vertex = require(coarse_submesh.vertices.get(ring_index * 2), "coarse vertex")?;
        assert_eq!(vertex.position, follower.world_position);
    }
    let coarse_gaps: Vec<f64> = coarse_expected
        .windows(2)
        .filter_map(|pair| match pair {
            [left, right] => Some(right - left),
            _ => None,
        })
        .collect();
    assert_eq!(coarse_gaps, vec![3.0, 2.0, 5.0]);
    assert!(coarse_gaps.iter().all(|gap| *gap <= 5.0 + 1.0e-9));

    // --- openBVE block grid: block boundaries at 3, 6, 9 m with step 2 m. ---
    let block_spline = TrackAlignment::new().integrate(
        IntegrationOptions::new(TrackPos(0.0), TrackPos(10.0), Meters(2.0))
            .with_block_length(Meters(3.0)),
    )?;
    for boundary in [3.0_f64, 6.0, 9.0] {
        assert!(
            block_spline
                .samples()
                .iter()
                .any(|sample| sample.track_pos.0 == boundary),
            "block spline samples should include boundary {boundary} m"
        );
    }
    let block_options = LoftOptions::new(
        RailIndex::PRIMARY,
        TrackPos(0.0),
        TrackPos(10.0),
        profile.clone(),
        Material::default(),
    )
    .with_step(Meters(2.0));
    let block_mesh = loft_track_spline(&block_spline, &block_options)?;
    let block_submesh = require(block_mesh.submeshes.first(), "block sampling submesh")?;
    let block_expected = expected_ring_positions(&block_spline, 0.0, 10.0, 2.0);
    // Grid 0, 2, 4, 6, 8, 10 plus block boundaries 3, 6, 9 (6 is already on
    // the grid); boundaries at 6 and 9 come from the block length, not from
    // the loft step.
    assert_eq!(
        block_expected,
        vec![0.0, 2.0, 3.0, 4.0, 6.0, 8.0, 9.0, 10.0]
    );
    assert_eq!(block_expected.first().copied(), Some(0.0));
    assert_eq!(block_expected.last().copied(), Some(10.0));
    for pair in block_expected.windows(2) {
        if let [left, right] = pair {
            assert!(
                right - left <= 2.0 + 1.0e-9,
                "block gap {left}..{right} must not exceed 2 m"
            );
        }
    }
    assert_eq!(block_submesh.vertices.len(), block_expected.len() * 2);
    assert_eq!(block_submesh.faces.len(), block_expected.len() - 1);
    for (ring_index, &position) in block_expected.iter().enumerate() {
        let vertex = require(
            block_submesh.vertices.get(ring_index * 2),
            "block sampled vertex",
        )?;
        // A straight, level track maps the ring origin to (0, 0, track_pos).
        assert_eq!(vertex.position, DVec3::new(0.0, 0.0, position));
        assert_eq!(vertex.uv.y, position);
    }

    // --- A 1 m-integrated default block spline (block length 25 m) lofted at
    // step 2 m over 0..30 m: the ring count is the 16 step-grid rings plus the
    // block boundary at 25 m, with no 1 m-density and no sample phase drift. ---
    let fine_block_spline = TrackAlignment::new().integrate_to(TrackPos(30.0))?;
    assert!(fine_block_spline.sample_count() > 30);
    let fine_block_options = LoftOptions::new(
        RailIndex::PRIMARY,
        TrackPos(0.0),
        TrackPos(30.0),
        profile,
        Material::default(),
    )
    .with_step(Meters(2.0));
    let fine_block_mesh = loft_track_spline(&fine_block_spline, &fine_block_options)?;
    let fine_block_submesh = require(fine_block_mesh.submeshes.first(), "fine block submesh")?;
    let fine_block_expected = expected_ring_positions(&fine_block_spline, 0.0, 30.0, 2.0);
    let mut expected_fine: Vec<f64> = (0..=12_u32).map(|index| f64::from(index) * 2.0).collect();
    expected_fine.extend([25.0, 26.0, 28.0, 30.0]);
    assert_eq!(expected_fine.len(), 17);
    assert_eq!(fine_block_expected, expected_fine);
    assert!(fine_block_expected.contains(&25.0));
    for excluded in [1.0_f64, 23.0, 27.0, 29.0] {
        assert!(
            !fine_block_expected.contains(&excluded),
            "a 1 m spline must not make step-2 loft rings at {excluded} m"
        );
    }
    assert_eq!(fine_block_submesh.vertices.len(), 17 * 2);
    assert_eq!(fine_block_submesh.faces.len(), 16);
    for (ring_index, &position) in fine_block_expected.iter().enumerate() {
        let vertex = require(
            fine_block_submesh.vertices.get(ring_index * 2),
            "fine block vertex",
        )?;
        assert_eq!(vertex.position, DVec3::new(0.0, 0.0, position));
        assert_eq!(vertex.uv.y, position);
    }
    for pair in fine_block_expected.windows(2) {
        if let [left, right] = pair {
            assert!(
                right - left <= 2.0 + 1.0e-9,
                "fine block gap {left}..{right} must not exceed 2 m"
            );
        }
    }
    Ok(())
}
#[test]
fn fifty_kilometre_loft_retains_f64_precision() -> TestResult {
    // A 50 km route on broad curves so the track actually travels tens of
    // kilometres from the origin (where f32 loses millimetres of precision).
    let alignment = TrackAlignment {
        curves: vec![
            CurveEvent {
                track_pos: TrackPos(0.0),
                radius: CurveRadius(20_000.0),
                cant: CantMm(60.0),
            },
            CurveEvent {
                track_pos: TrackPos(20_000.0),
                radius: CurveRadius(18_000.0),
                cant: CantMm(90.0),
            },
        ],
        pitches: vec![
            PitchEvent {
                track_pos: TrackPos(0.0),
                permille: PitchPermille(12.0),
            },
            PitchEvent {
                track_pos: TrackPos(30_000.0),
                permille: PitchPermille(5.0),
            },
        ],
        ..TrackAlignment::default()
    };
    let spline = alignment.integrate(IntegrationOptions::new(
        TrackPos(0.0),
        TrackPos(50_010.0),
        Meters(1.0),
    ))?;

    // A CCW rectangle whose first point is the rail origin, so ring vertex 0 is
    // the follower's world position.
    let profile = vec![
        (DVec2::new(0.0, 0.0), 0.0_f32),
        (DVec2::new(1.6, 0.0), 0.25_f32),
        (DVec2::new(1.6, 2.0), 0.5_f32),
        (DVec2::new(0.0, 2.0), 0.75_f32),
    ];
    let point_count = profile.len();
    let options = LoftOptions::new(
        RailIndex::PRIMARY,
        TrackPos(50_000.0),
        TrackPos(50_010.0),
        profile.clone(),
        Material::default(),
    )
    .with_step(Meters(1.0))
    .with_closed_profile()
    .with_caps(true, true)
    .with_name("50 km tube");
    let mesh = loft_track_spline(&spline, &options)?;
    assert_eq!(mesh.validate(), Ok(()));
    let submesh = require(mesh.submeshes.first(), "50 km submesh")?;

    let expected_positions = expected_ring_positions(&spline, 50_000.0, 50_010.0, 1.0);
    assert_eq!(expected_positions.len(), 11);
    assert_eq!(expected_positions.first().copied(), Some(50_000.0));
    assert_eq!(expected_positions.last().copied(), Some(50_010.0));
    let ring_count = expected_positions.len();
    let side_vertex_count = ring_count * point_count;
    assert_eq!(submesh.vertices.len(), side_vertex_count + 2 * point_count);
    assert_eq!(
        submesh.faces.len(),
        (ring_count - 1) * point_count + 2 * (point_count - 2)
    );

    let start_frame = require(spline.follow(TrackPos(50_000.0)), "50 km start frame")?;
    let mid_frame = require(spline.follow(TrackPos(50_005.0)), "50 km mid frame")?;
    let end_frame = require(spline.follow(TrackPos(50_010.0)), "50 km end frame")?;

    // The route is genuinely far along, curved, canted, and pitched.
    assert!(
        start_frame.world_position.x.abs() > 10_000.0
            || start_frame.world_position.z.abs() > 10_000.0,
        "start should be far from the world origin: {:?}",
        start_frame.world_position
    );
    assert!(
        start_frame.world_position.y > 100.0,
        "route should have climbed"
    );
    assert!(end_frame.cant.0 > 0.05, "50 km frame should be canted");
    assert!(
        end_frame.up.x.abs() > 0.01,
        "cant should roll the 50 km frame"
    );
    assert!(
        end_frame.up.y < 1.0 - 1.0e-4,
        "cant should tilt the up vector away from world +Y"
    );
    assert!(end_frame.side.y < -0.01, "cant should roll the 50 km frame");
    assert!(
        end_frame.direction.y > 0.001,
        "pitch should tilt direction upward"
    );

    let mut max_origin_error = 0.0_f64;
    let mut max_vertex_error = 0.0_f64;
    let mut max_f32_deviation = 0.0_f64;

    for (ring_index, &position) in expected_positions.iter().enumerate() {
        let follower = require(spline.follow(TrackPos(position)), "50 km follower")?;
        let origin_vertex = require(
            submesh.vertices.get(ring_index * point_count),
            "50 km origin vertex",
        )?;
        let origin_error = origin_vertex.position.distance(follower.world_position);
        max_origin_error = max_origin_error.max(origin_error);
        assert!(
            origin_error <= 1.0e-7,
            "ring {ring_index} origin at {position} m deviates by {origin_error:e} m"
        );

        for (profile_index, &(local, _)) in profile.iter().enumerate() {
            let vertex = require(
                submesh
                    .vertices
                    .get(ring_index * point_count + profile_index),
                "50 km side vertex",
            )?;
            let expected = follower.local_to_world(DVec3::new(local.x, local.y, 0.0));
            let error = vertex.position.distance(expected);
            max_vertex_error = max_vertex_error.max(error);
            assert!(
                error <= 1.0e-7,
                "ring {ring_index} at {position} m profile {profile_index} deviates by {error:e} m"
            );
            assert_eq!(
                vertex.position,
                origin_vertex.position + follower.side * local.x + follower.up * local.y
            );

            // f32 would quantize these world coordinates; show how much.
            let f32_expected = DVec3::new(
                f64::from(expected.x as f32),
                f64::from(expected.y as f32),
                f64::from(expected.z as f32),
            );
            let f32_error = vertex.position.distance(f32_expected);
            max_f32_deviation = max_f32_deviation.max(f32_error);
        }
    }

    // Cap vertices at the 50 km endpoints also match their f64 frames.
    let end_cap_base = side_vertex_count;
    for (cap_label, frame) in [("start", start_frame), ("end", end_frame)] {
        let base = if cap_label == "start" {
            side_vertex_count
        } else {
            end_cap_base + point_count
        };
        for (profile_index, &(local, _)) in profile.iter().enumerate() {
            let vertex = require(
                submesh.vertices.get(base + profile_index),
                "50 km cap vertex",
            )?;
            let expected = frame.local_to_world(DVec3::new(local.x, local.y, 0.0));
            let error = vertex.position.distance(expected);
            max_vertex_error = max_vertex_error.max(error);
            assert!(
                error <= 1.0e-7,
                "{cap_label} cap vertex {profile_index} at 50 km deviates by {error:e} m"
            );
        }
    }

    // f32 quantization at ~35 km horizontal coordinates is millimetres; assert
    // the measurement is well above the 1e-4 m threshold so f64 is meaningful.
    assert!(
        max_f32_deviation > 1.0e-4,
        "f32-rounded coordinates should deviate by more than 1e-4 m, got {max_f32_deviation:e} m"
    );
    assert!(
        max_f32_deviation > max_vertex_error * 1.0e4,
        "f64 error {max_vertex_error:e} m should be orders of magnitude below f32 deviation {max_f32_deviation:e} m"
    );

    eprintln!(
        "50 km precision: max origin error {max_origin_error:.3e} m, max f64 vertex error {max_vertex_error:.3e} m, max f32-rounded deviation {max_f32_deviation:.3e} m, start world {:?}",
        start_frame.world_position
    );

    // A mid-route frame differs from the rounded start frame; prevents a false
    // pass where both endpoints accidentally round identically.
    assert!(
        mid_frame
            .world_position
            .distance(start_frame.world_position)
            > 4.0,
        "50 km route should advance across the 10 m loft interval"
    );
    Ok(())
}

#[test]
fn invalid_options_and_profiles_are_rejected() -> TestResult {
    let spline = TrackAlignment::new().integrate_to(TrackPos(20.0))?;
    let valid_profile = vec![
        (DVec2::new(0.0, 0.0), 0.0_f32),
        (DVec2::new(0.0, 1.0), 1.0_f32),
    ];
    let make = |profile: Vec<(DVec2, f32)>| {
        LoftOptions::new(
            RailIndex::PRIMARY,
            TrackPos(0.0),
            TrackPos(10.0),
            profile,
            Material::default(),
        )
    };

    // step validation
    for bad_step in [0.0_f64, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let options = make(valid_profile.clone()).with_step(Meters(bad_step));
        assert_invalid_contains(
            loft_track_spline(&spline, &options),
            "step",
            &format!("bad step {bad_step}"),
        )?;
    }

    // start/end validation
    let mut options = make(valid_profile.clone());
    options.start = TrackPos(f64::NAN);
    assert_invalid_contains(loft_track_spline(&spline, &options), "start", "NaN start")?;
    let mut options = make(valid_profile.clone());
    options.start = TrackPos(f64::INFINITY);
    assert_invalid_contains(
        loft_track_spline(&spline, &options),
        "start",
        "infinite start",
    )?;
    let mut options = make(valid_profile.clone());
    options.end = TrackPos(f64::NAN);
    assert_invalid_contains(loft_track_spline(&spline, &options), "end", "NaN end")?;
    let mut options = make(valid_profile.clone());
    options.end = TrackPos(f64::INFINITY);
    assert_invalid_contains(loft_track_spline(&spline, &options), "end", "infinite end")?;

    let mut equal = make(valid_profile.clone());
    equal.end = equal.start;
    let message = invalid_message(loft_track_spline(&spline, &equal), "equal start/end")?;
    assert!(message.contains("greater"), "message {message:?}");
    let mut reversed = make(valid_profile.clone());
    reversed.end = TrackPos(-1.0);
    assert_invalid_contains(
        loft_track_spline(&spline, &reversed),
        "greater",
        "end before start",
    )?;

    // v_scale validation
    for bad_scale in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let options = make(valid_profile.clone()).with_v_scale(bad_scale);
        assert_invalid_contains(
            loft_track_spline(&spline, &options),
            "v_scale",
            &format!("bad v_scale {bad_scale}"),
        )?;
    }

    // profile arity validation
    let message = invalid_message(
        loft_track_spline(&spline, &make(Vec::new())),
        "empty profile",
    )?;
    assert!(message.contains("empty"), "message {message:?}");
    assert!(message.contains("profile"), "message {message:?}");
    assert_invalid_contains(
        loft_track_spline(
            &spline,
            &make(valid_profile.get(..1).unwrap_or(&[]).to_vec()),
        ),
        "2 points",
        "one-point open profile",
    )?;
    assert_invalid_contains(
        loft_track_spline(&spline, &make(valid_profile.clone()).with_closed_profile()),
        "3 points",
        "two-point closed profile",
    )?;

    // non-finite profile coordinates and u
    for (label, bad_point) in [
        ("NaN x", (DVec2::new(f64::NAN, 0.0), 0.0_f32)),
        ("infinite y", (DVec2::new(0.0, f64::INFINITY), 0.0_f32)),
        ("NaN y", (DVec2::new(1.0, f64::NAN), 0.0_f32)),
    ] {
        let profile = vec![bad_point, (DVec2::new(0.0, 1.0), 1.0_f32)];
        assert_invalid_contains(
            loft_track_spline(&spline, &make(profile)),
            "non-finite",
            label,
        )?;
    }
    for bad_u in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let profile = vec![
            (DVec2::new(0.0, 0.0), bad_u),
            (DVec2::new(0.0, 1.0), 1.0_f32),
        ];
        assert_invalid_contains(
            loft_track_spline(&spline, &make(profile)),
            "u coordinate",
            &format!("bad u {bad_u}"),
        )?;
    }

    // caps require a closed profile
    for (cap_start, cap_end) in [(true, false), (false, true), (true, true)] {
        let options = make(valid_profile.clone()).with_caps(cap_start, cap_end);
        let message = invalid_message(
            loft_track_spline(&spline, &options),
            &format!("open caps ({cap_start}, {cap_end})"),
        )?;
        assert!(message.contains("cap"), "message {message:?}");
        assert!(message.contains("closed"), "message {message:?}");
    }

    // zero-length profile segments (open duplicate, closed duplicate, closed
    // closing edge back to the first point)
    assert_invalid_contains(
        loft_track_spline(
            &spline,
            &make(vec![
                (DVec2::new(0.0, 0.0), 0.0_f32),
                (DVec2::new(0.0, 0.0), 1.0_f32),
            ]),
        ),
        "zero length",
        "zero-length open segment",
    )?;
    assert_invalid_contains(
        loft_track_spline(
            &spline,
            &make(vec![
                (DVec2::new(0.0, 0.0), 0.0_f32),
                (DVec2::new(1.0, 0.0), 0.25_f32),
                (DVec2::new(1.0, 0.0), 0.5_f32),
                (DVec2::new(0.0, 1.0), 0.75_f32),
            ])
            .with_closed_profile(),
        ),
        "zero length",
        "zero-length closed interior segment",
    )?;
    assert_invalid_contains(
        loft_track_spline(
            &spline,
            &make(vec![
                (DVec2::new(0.0, 0.0), 0.0_f32),
                (DVec2::new(1.0, 0.0), 0.25_f32),
                (DVec2::new(1.0, 1.0), 0.5_f32),
                (DVec2::new(0.0, 0.0), 0.75_f32),
            ])
            .with_closed_profile(),
        ),
        "zero length",
        "zero-length closed wrap segment",
    )?;

    // closed profile with caps must span non-zero width and height
    let mut flat = make(vec![
        (DVec2::new(0.0, 0.0), 0.0_f32),
        (DVec2::new(0.0, 1.0), 0.5_f32),
        (DVec2::new(0.0, 2.0), 1.0_f32),
    ])
    .with_closed_profile();
    flat.cap_start = true;
    let message = invalid_message(loft_track_spline(&spline, &flat), "flat profile with caps")?;
    assert!(message.contains("non-zero"), "message {message:?}");
    assert!(message.contains("width"), "message {message:?}");

    // An interval needing more than the ring budget is rejected instead of
    // attempting unbounded allocation.
    let tiny_step = make(valid_profile.clone()).with_step(Meters(1.0e-9));
    let message = invalid_message(loft_track_spline(&spline, &tiny_step), "too many rings")?;
    assert!(message.contains("step"), "message {message:?}");
    assert!(
        message.contains("limit") || message.contains("exceed"),
        "message {message:?}"
    );
    Ok(())
}

#[test]
fn interval_outside_spline_is_rejected_with_position() -> TestResult {
    let spline = TrackAlignment::new().integrate(IntegrationOptions::new(
        TrackPos(5.0),
        TrackPos(20.0),
        Meters(1.0),
    ))?;
    let profile = vec![
        (DVec2::new(0.0, 0.0), 0.0_f32),
        (DVec2::new(0.0, 1.0), 1.0_f32),
    ];

    // Start before the integrated range.
    let before = LoftOptions::new(
        RailIndex::PRIMARY,
        TrackPos(0.0),
        TrackPos(10.0),
        profile.clone(),
        Material::default(),
    )
    .with_step(Meters(1.0));
    let message = invalid_message(loft_track_spline(&spline, &before), "before spline")?;
    assert!(message.contains("track position 0"), "message {message:?}");
    assert!(message.contains("primary rail 0"), "message {message:?}");

    // End after the integrated range: the first unsupported grid sample (21 m)
    // is reported, not silently clamped.
    let after = LoftOptions::new(
        RailIndex::PRIMARY,
        TrackPos(10.0),
        TrackPos(25.0),
        profile.clone(),
        Material::default(),
    )
    .with_step(Meters(1.0));
    let message = invalid_message(loft_track_spline(&spline, &after), "after spline")?;
    assert!(message.contains("track position 21"), "message {message:?}");

    // An interval that ends exactly at the spline end is valid (end inclusive).
    let at_end = LoftOptions::new(
        RailIndex::PRIMARY,
        TrackPos(10.0),
        TrackPos(20.0),
        profile,
        Material::default(),
    )
    .with_step(Meters(1.0));
    let mesh = loft_track_spline(&spline, &at_end)?;
    assert_eq!(mesh.vertex_count(), 22);
    Ok(())
}

#[test]
fn closed_triangle_loft_caps_fan_a_single_triangle_each() -> TestResult {
    let spline = TrackAlignment::new().integrate_to(TrackPos(2.0))?;
    // CCW right triangle in local XY.
    let profile = vec![
        (DVec2::new(0.0, 0.0), 0.0_f32),
        (DVec2::new(1.0, 0.0), 0.5_f32),
        (DVec2::new(0.0, 1.0), 1.0_f32),
    ];
    let options = LoftOptions::new(
        RailIndex::PRIMARY,
        TrackPos(0.0),
        TrackPos(2.0),
        profile,
        Material::default(),
    )
    .with_step(Meters(1.0))
    .with_closed_profile()
    .with_caps(true, true);
    let mesh = loft_track_spline(&spline, &options)?;
    assert_eq!(mesh.validate(), Ok(()));
    let submesh = require(mesh.submeshes.first(), "triangle submesh")?;
    // 3 rings * 3 side vertices + 2 caps * 3 vertices.
    assert_eq!(submesh.vertices.len(), 15);
    // 2 ring intervals * 3 side quads + 2 cap triangles.
    assert_eq!(submesh.faces.len(), 8);
    assert_eq!(mesh.triangle_count(), 14);

    // Start cap: one triangle [2, 1, 0] facing -Z; end cap: [0, 1, 2] facing +Z.
    let start_cap = require(submesh.faces.get(6), "start cap triangle")?;
    assert_eq!(start_cap.indices, vec![11, 10, 9]);
    let start_normal = require(polygon_normal(submesh, 6), "start cap normal")?;
    assert_vec_close(
        start_normal,
        -DVec3::Z,
        1.0e-12,
        "triangle start cap normal",
    );
    let end_cap = require(submesh.faces.get(7), "end cap triangle")?;
    assert_eq!(end_cap.indices, vec![12, 13, 14]);
    let end_normal = require(polygon_normal(submesh, 7), "end cap normal")?;
    assert_vec_close(end_normal, DVec3::Z, 1.0e-12, "triangle end cap normal");

    // Side quad 0 (bottom edge) faces -Y; its winding must agree with that.
    let bottom_normal = require(polygon_normal(submesh, 0), "bottom side normal")?;
    assert_vec_close(
        bottom_normal,
        -DVec3::Y,
        1.0e-12,
        "triangle bottom side normal",
    );
    // The diagonal edge faces (+X +Y) / sqrt(2).
    let diagonal_normal = require(polygon_normal(submesh, 1), "diagonal side normal")?;
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    assert_vec_close(
        diagonal_normal,
        DVec3::new(diagonal, diagonal, 0.0),
        1.0e-12,
        "triangle diagonal side normal",
    );
    Ok(())
}

/// Builds a nontrivial curved/canted/pitched closed tube used by the export
/// round-trip tests.
fn export_loft_mesh() -> Result<Mesh, Box<dyn std::error::Error>> {
    let spline = curved_canted_pitched_spline()?;
    let material = Material {
        color: [128, 160, 200, 220],
        emissive_color: [8, 16, 24],
        daytime_texture: Some("tube.png".to_owned()),
        ..Material::default()
    };
    let options = LoftOptions::new(
        RailIndex::PRIMARY,
        TrackPos(0.0),
        TrackPos(60.0),
        rectangle_profile(),
        material,
    )
    .with_step(Meters(1.0))
    .with_closed_profile()
    .with_caps(true, true)
    .with_double_sided()
    .with_v_scale(0.5)
    .with_name("loft export tube");
    Ok(loft_track_spline(&spline, &options)?)
}

/// Returns all vertex positions of a mesh sorted lexicographically so two
/// meshes with different vertex orderings can be compared as multisets.
fn sorted_positions(mesh: &Mesh) -> Vec<DVec3> {
    let mut positions: Vec<DVec3> = mesh
        .submeshes
        .iter()
        .flat_map(|submesh| submesh.vertices.iter().map(|vertex| vertex.position))
        .collect();
    positions.sort_by(|left, right| {
        left.x
            .total_cmp(&right.x)
            .then_with(|| left.y.total_cmp(&right.y))
            .then_with(|| left.z.total_cmp(&right.z))
    });
    positions
}

#[test]
fn loft_exports_to_wavefront_obj_and_reads_back() -> TestResult {
    let original = export_loft_mesh()?;
    assert_eq!(original.validate(), Ok(()));
    let directory = tempfile::tempdir()?;
    let obj_path = directory.path().join("loft.obj");
    bve_formats::obj::write_obj(&obj_path, &original)?;
    assert!(obj_path.is_file(), "OBJ writer must create the .obj file");
    assert!(
        directory.path().join("loft.mtl").is_file(),
        "OBJ writer must create the sibling .mtl file"
    );

    let read = bve_formats::obj::read_obj(&obj_path)?;
    assert_eq!(read.validate(), Ok(()));
    assert_eq!(read.submeshes.len(), 1);

    // Vertices are unique by (position, uv, normal), so the OBJ reader's
    // deduplication reproduces the loft's vertex count. Every original polygon
    // is fan-triangulated, so the triangle count is preserved and every read
    // face is a triangle.
    assert_eq!(read.vertex_count(), original.vertex_count());
    assert_eq!(read.triangle_count(), original.triangle_count());
    assert_eq!(read.face_count(), original.triangle_count());
    assert!(read
        .submeshes
        .iter()
        .flat_map(|submesh| &submesh.faces)
        .all(|face| face.indices.len() == 3));

    let read_submesh = require(read.submeshes.first(), "read OBJ submesh")?;
    assert_eq!(read_submesh.name.as_deref(), Some("loft export tube"));
    assert_eq!(
        read_submesh.material.daytime_texture.as_deref(),
        Some("tube.png")
    );

    let original_bounds = require(original.bounds(), "original bounds")?;
    let read_bounds = require(read.bounds(), "read OBJ bounds")?;
    assert_vec_close(
        read_bounds.min,
        original_bounds.min,
        1.0e-9,
        "OBJ round-trip bounds min",
    );
    assert_vec_close(
        read_bounds.max,
        original_bounds.max,
        1.0e-9,
        "OBJ round-trip bounds max",
    );

    let original_positions = sorted_positions(&original);
    let read_positions = sorted_positions(&read);
    assert_eq!(original_positions.len(), read_positions.len());
    for (index, (expected, actual)) in original_positions
        .iter()
        .zip(read_positions.iter())
        .enumerate()
    {
        assert_vec_close(
            *actual,
            *expected,
            1.0e-9,
            &format!("OBJ round-trip vertex {index} position"),
        );
    }

    // Normals and UVs survive as authored (this loft emits only unit normals).
    let mut min_u = f64::INFINITY;
    let mut max_u = f64::NEG_INFINITY;
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    for vertex in &read_submesh.vertices {
        assert_unit(vertex.normal, "OBJ read normal");
        min_u = min_u.min(vertex.uv.x);
        max_u = max_u.max(vertex.uv.x);
        min_v = min_v.min(vertex.uv.y);
        max_v = max_v.max(vertex.uv.y);
    }
    // Authored u spans 0..0.75 on the sides and 0..1 on the caps; v spans
    // 0..(60 * 0.5) on the sides and 0..1 on the caps.
    assert_close(min_u, 0.0, 1.0e-9, "OBJ min u");
    assert_close(max_u, 1.0, 1.0e-9, "OBJ max u");
    assert_close(min_v, 0.0, 1.0e-9, "OBJ min v");
    assert_close(max_v, 30.0, 1.0e-9, "OBJ max v");
    Ok(())
}

#[test]
fn loft_exports_to_csv_meshbuilder_and_reads_back() -> TestResult {
    let original = export_loft_mesh()?;
    assert_eq!(original.validate(), Ok(()));
    let original_submesh = require(original.submeshes.first(), "original submesh")?;
    let directory = tempfile::tempdir()?;
    let csv_path = directory.path().join("loft.csv");
    bve_formats::csv_b3d::write_csv(&csv_path, &original)?;
    assert!(
        csv_path.is_file(),
        "CSV writer must create the MeshBuilder file"
    );
    let text = std::fs::read_to_string(&csv_path)?;
    assert!(text.contains("CreateMeshBuilder"));
    assert!(text.contains("AddVertex"));
    assert!(text.contains("AddFace2"), "double-sided lofts use AddFace2");
    assert!(text.contains("SetTextureCoordinates"));

    let read = bve_formats::csv_b3d::read_csv(&csv_path)?;
    assert_eq!(read.validate(), Ok(()));
    assert_eq!(read.submeshes.len(), 1);
    let read_submesh = require(read.submeshes.first(), "read CSV submesh")?;

    // CSV keeps polygon arity: 61*7 side quads plus 2*5 cap triangles.
    assert_eq!(read.vertex_count(), original.vertex_count());
    assert_eq!(read.face_count(), original.face_count());
    assert_eq!(read.triangle_count(), original.triangle_count());
    for arity in [3_usize, 4] {
        let original_count = original_submesh
            .faces
            .iter()
            .filter(|face| face.indices.len() == arity)
            .count();
        let read_count = read_submesh
            .faces
            .iter()
            .filter(|face| face.indices.len() == arity)
            .count();
        assert_eq!(
            read_count, original_count,
            "CSV round-trip must preserve {arity}-gon face count"
        );
    }
    assert_eq!(
        original_submesh
            .faces
            .iter()
            .filter(|face| face.indices.len() == 4)
            .count(),
        61 * 7
    );
    assert_eq!(
        original_submesh
            .faces
            .iter()
            .filter(|face| face.indices.len() == 3)
            .count(),
        2 * 5
    );

    // Material and per-face flags are part of the MeshBuilder round-trip.
    assert_eq!(read_submesh.material, original_submesh.material);
    assert!(
        read_submesh.faces.iter().all(|face| face.double_sided),
        "AddFace2 flags must survive the CSV round-trip"
    );

    let original_bounds = require(original.bounds(), "original bounds")?;
    let read_bounds = require(read.bounds(), "read CSV bounds")?;
    assert_vec_close(
        read_bounds.min,
        original_bounds.min,
        1.0e-4,
        "CSV round-trip bounds min",
    );
    assert_vec_close(
        read_bounds.max,
        original_bounds.max,
        1.0e-4,
        "CSV round-trip bounds max",
    );

    // Position multiset, normals, and UV ranges survive the text round-trip.
    let original_positions = sorted_positions(&original);
    let read_positions = sorted_positions(&read);
    assert_eq!(original_positions.len(), read_positions.len());
    for (index, (expected, actual)) in original_positions
        .iter()
        .zip(read_positions.iter())
        .enumerate()
    {
        assert_vec_close(
            *actual,
            *expected,
            1.0e-4,
            &format!("CSV round-trip vertex {index} position"),
        );
    }

    let mut min_u = f64::INFINITY;
    let mut max_u = f64::NEG_INFINITY;
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    for vertex in &read_submesh.vertices {
        assert_unit(vertex.normal, "CSV read normal");
        min_u = min_u.min(vertex.uv.x);
        max_u = max_u.max(vertex.uv.x);
        min_v = min_v.min(vertex.uv.y);
        max_v = max_v.max(vertex.uv.y);
    }
    assert_close(min_u, 0.0, 1.0e-6, "CSV min u");
    assert_close(max_u, 1.0, 1.0e-6, "CSV max u");
    assert_close(min_v, 0.0, 1.0e-6, "CSV min v");
    assert_close(max_v, 30.0, 1.0e-6, "CSV max v");
    Ok(())
}
