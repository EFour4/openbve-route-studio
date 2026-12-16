mod support;

use bve_core::alignment::IntegrationMode;
use bve_core::{
    AngleDegrees, CantBehavior, CantMm, CoreError, CurveEvent, CurveRadius, HeightEvent,
    IntegrationOptions, Meters, PitchEvent, PitchPermille, Pose6, RailIndex, RouteCommandKind,
    RouteDocument, SectionIndex, StructureId, TrackAlignment, TrackPos, TrackSpline,
};
use glam::DVec3;
use support::{assert_close, require, TestResult};

fn single_curve(radius: f64, cant: f64, behavior: CantBehavior) -> TrackAlignment {
    TrackAlignment {
        curves: vec![CurveEvent {
            track_pos: TrackPos(0.0),
            radius: CurveRadius(radius),
            cant: CantMm(cant),
        }],
        cant_behavior: behavior,
        ..TrackAlignment::default()
    }
}

fn assert_unit_basis(follower: &bve_core::TrackFollower, label: &str) {
    assert_close(follower.direction.length(), 1.0, 1.0e-12, label);
    assert_close(follower.up.length(), 1.0, 1.0e-12, label);
    assert_close(follower.side.length(), 1.0, 1.0e-12, label);
    assert_close(follower.direction.dot(follower.up), 0.0, 1.0e-12, label);
    assert_close(follower.direction.dot(follower.side), 0.0, 1.0e-12, label);
    assert_close(follower.up.dot(follower.side), 0.0, 1.0e-12, label);
}

#[test]
fn straight_track_uses_native_left_handed_frame_and_partial_queries() -> TestResult {
    let alignment = TrackAlignment::new();
    let spline = alignment.integrate_to(TrackPos(100.0))?;
    assert_eq!(spline.sample_count(), 101);
    assert_eq!(spline.interval_count(), 100);
    assert_eq!(spline.step(), Meters(1.0));
    let end = require(spline.follow(TrackPos(100.0)), "follower at end")?;
    assert_eq!(end.world_position, DVec3::new(0.0, 0.0, 100.0));
    assert_eq!(end.direction, DVec3::Z);
    assert_eq!(end.up, DVec3::Y);
    assert_eq!(end.side, DVec3::X);
    assert_eq!(end.yaw.0, 0.0);
    assert_eq!(end.pitch_permille, PitchPermille(0.0));
    assert_eq!(end.radius, CurveRadius(0.0));
    assert_eq!(end.curvature, 0.0);
    assert_eq!(end.cant, Meters(0.0));
    assert_eq!(end.ground_height, Meters(0.0));
    assert_unit_basis(&end, "straight basis");
    assert_eq!(
        end.local_to_world(DVec3::new(1.0, 2.0, 3.0)),
        DVec3::new(1.0, 2.0, 103.0)
    );
    assert_eq!(
        end.offset_position(Meters(1.0), Meters(2.0), Meters(3.0)),
        DVec3::new(1.0, 2.0, 103.0)
    );

    let mid = require(spline.follow(TrackPos(50.5)), "partial follower")?;
    assert_eq!(mid.world_position, DVec3::new(0.0, 0.0, 50.5));
    assert_eq!(mid.direction, DVec3::Z);
    assert!(spline.follow(TrackPos(100.001)).is_none());
    assert!(spline.follow(TrackPos(f64::NAN)).is_none());
    assert!(spline.follow_clamped(TrackPos(f64::NAN)).is_none());
    assert!(spline.follow(TrackPos(f64::INFINITY)).is_none());
    assert!(spline.follow(TrackPos(0.0)).is_some());
    let clamped = require(
        spline.follow_clamped(TrackPos(150.0)),
        "clamped follower should exist",
    )?;
    assert_eq!(clamped.world_position.z, 100.0);
    let low = require(
        spline.follow_clamped(TrackPos(-5.0)),
        "clamped low follower should exist",
    )?;
    assert_eq!(low.world_position, DVec3::ZERO);
    Ok(())
}

#[test]
fn right_hand_arc_matches_closed_form_including_cant_roll() -> TestResult {
    let alignment = single_curve(500.0, 100.0, CantBehavior::Unsigned);
    let spline = alignment.integrate_to(TrackPos(100.0))?;
    let follower = require(spline.follow(TrackPos(100.0)), "arc follower")?;
    let theta = 100.0_f64 / 500.0;
    assert_close(follower.yaw.0, theta, 1.0e-12, "yaw");
    assert_close(
        follower.world_position.x,
        500.0 * (1.0 - theta.cos()),
        1.0e-8,
        "arc x",
    );
    assert_close(
        follower.world_position.z,
        500.0 * theta.sin(),
        1.0e-8,
        "arc z",
    );
    assert_close(follower.world_position.y, 0.0, 1.0e-12, "arc y");
    assert_eq!(follower.radius, CurveRadius(500.0));
    assert_close(follower.curvature, 0.002, 1.0e-15, "curvature");
    assert_eq!(follower.cant, Meters(0.1));
    let roll = follower.cant_angle.0;
    assert_close(roll, 0.1_f64.atan2(1.435), 1.0e-12, "roll");
    assert_close(roll.tan(), 0.1 / 1.435, 1.0e-12, "cant tangent");
    assert!(
        follower.up.x > 0.0,
        "right curve cant should tilt up toward right"
    );
    assert!(
        follower.side.y < 0.0,
        "right curve cant should lower the right rail"
    );
    assert_unit_basis(&follower, "right arc basis");
    assert_close(follower.direction.x, theta.sin(), 1.0e-12, "direction x");
    assert_close(follower.direction.z, theta.cos(), 1.0e-12, "direction z");
    assert_close(follower.direction.y, 0.0, 1.0e-12, "direction y");

    let half = require(spline.follow(TrackPos(50.0)), "arc halfway follower")?;
    let tenth = 50.0_f64 / 500.0;
    assert_close(
        half.world_position.x,
        500.0 * (1.0 - tenth.cos()),
        1.0e-8,
        "half arc x",
    );
    assert_close(
        half.world_position.z,
        500.0 * tenth.sin(),
        1.0e-8,
        "half arc z",
    );
    assert_close(half.yaw.0, tenth, 1.0e-12, "half arc yaw");
    assert_close(half.cant.0, 0.1, 1.0e-12, "constant cant");
    Ok(())
}

#[test]
fn left_hand_arc_and_unsigned_cant_mirror_the_curve() -> TestResult {
    let alignment = single_curve(-300.0, 120.0, CantBehavior::Unsigned);
    let spline = alignment.integrate_to(TrackPos(60.0))?;
    let follower = require(spline.follow(TrackPos(60.0)), "left arc follower")?;
    let theta = 60.0_f64 / 300.0;
    assert_close(follower.yaw.0, -theta, 1.0e-12, "left yaw");
    assert_close(
        follower.world_position.x,
        -300.0 * (1.0 - theta.cos()),
        1.0e-8,
        "left arc x",
    );
    assert_close(
        follower.world_position.z,
        300.0 * theta.sin(),
        1.0e-8,
        "left arc z",
    );
    assert_close(follower.cant.0, -0.12, 1.0e-12, "signed left cant");
    assert!(
        follower.up.x < 0.0,
        "left curve cant should tilt up toward left"
    );
    assert!(
        follower.side.y > 0.0,
        "left curve cant should raise the right rail"
    );
    assert_unit_basis(&follower, "left arc basis");
    assert_eq!(follower.radius, CurveRadius(-300.0));
    assert_close(follower.curvature, -1.0 / 300.0, 1.0e-15, "left curvature");
    Ok(())
}

#[test]
fn pitch_and_height_follow_openbve_semantics() -> TestResult {
    // This test exercises the smooth PCHIP pitch transition between knots.
    // The default block-grid equivalent is covered by `block_parity.rs`.
    let alignment = TrackAlignment {
        pitches: vec![
            PitchEvent {
                track_pos: TrackPos(0.0),
                permille: PitchPermille(0.0),
            },
            PitchEvent {
                track_pos: TrackPos(100.0),
                permille: PitchPermille(50.0),
            },
            PitchEvent {
                track_pos: TrackPos(200.0),
                permille: PitchPermille(50.0),
            },
        ],
        heights: vec![
            HeightEvent {
                track_pos: TrackPos(0.0),
                height: Meters(1.0),
            },
            HeightEvent {
                track_pos: TrackPos(100.0),
                height: Meters(4.0),
            },
        ],
        ..TrackAlignment::default()
    };
    let spline = alignment.integrate(
        IntegrationOptions::to(TrackPos(200.0)).with_mode(IntegrationMode::SmoothPchip),
    )?;
    let at_50 = require(spline.follow(TrackPos(50.0)), "follower at 50")?;
    let at_100 = require(spline.follow(TrackPos(100.0)), "follower at 100")?;
    let at_200 = require(spline.follow(TrackPos(200.0)), "follower at 200")?;

    assert_close(at_100.pitch_permille.0, 50.0, 1.0e-10, "pitch at 100");
    assert_close(at_200.pitch_permille.0, 50.0, 1.0e-10, "pitch at 200");
    assert_close(at_100.slope, 0.05, 1.0e-12, "slope at 100");
    assert_close(
        at_100.direction.y,
        0.05 / (1.0_f64 + 0.0025).sqrt(),
        1.0e-12,
        "pitched direction y",
    );
    assert_close(
        at_100.direction.length(),
        1.0,
        1.0e-12,
        "pitched direction length",
    );
    assert!(at_50.slope > 0.0 && at_50.slope < 0.05);
    assert!(at_50.world_position.y < at_100.world_position.y);
    assert!(at_100.world_position.y < at_200.world_position.y);
    assert!(at_100.world_position.y > 2.5 && at_100.world_position.y < 3.5);
    assert!(at_100.world_position.z < 100.0 && at_100.world_position.z > 99.9);
    assert!(at_200.world_position.z < 200.0 && at_200.world_position.z > 199.5);

    assert_eq!(at_50.ground_height, Meters(2.5));
    assert_eq!(at_100.ground_height, Meters(4.0));
    assert_eq!(at_200.ground_height, Meters(4.0));
    assert_ne!(at_100.world_position.y, at_100.ground_height.0);
    assert_unit_basis(&at_100, "pitched basis");
    Ok(())
}

#[test]
fn pchip_pitch_transition_is_smooth_at_its_knots() -> TestResult {
    let alignment = TrackAlignment {
        pitches: vec![
            PitchEvent {
                track_pos: TrackPos(0.0),
                permille: PitchPermille(0.0),
            },
            PitchEvent {
                track_pos: TrackPos(100.0),
                permille: PitchPermille(50.0),
            },
            PitchEvent {
                track_pos: TrackPos(200.0),
                permille: PitchPermille(50.0),
            },
        ],
        ..TrackAlignment::default()
    };
    let spline = alignment.integrate(
        IntegrationOptions::to(TrackPos(200.0)).with_mode(IntegrationMode::SmoothPchip),
    )?;
    let before_50 = require(spline.follow(TrackPos(49.999)), "before 50")?;
    let at_50 = require(spline.follow(TrackPos(50.0)), "at 50")?;
    let after_50 = require(spline.follow(TrackPos(50.001)), "after 50")?;
    assert_close(
        before_50.slope,
        at_50.slope,
        5.0e-5,
        "slope continuity at 50 (left)",
    );
    assert_close(
        after_50.slope,
        at_50.slope,
        5.0e-5,
        "slope continuity at 50 (right)",
    );
    let before_100 = require(spline.follow(TrackPos(99.999)), "before 100")?;
    let at_100 = require(spline.follow(TrackPos(100.0)), "at 100")?;
    let after_100 = require(spline.follow(TrackPos(100.001)), "after 100")?;
    assert_close(
        before_100.slope,
        at_100.slope,
        5.0e-5,
        "slope continuity at 100 (left)",
    );
    assert_close(
        after_100.slope,
        at_100.slope,
        5.0e-5,
        "slope continuity at 100 (right)",
    );
    assert_close(at_100.slope, 0.05, 1.0e-12, "knot value at 100");
    let at_150 = require(spline.follow(TrackPos(150.0)), "at 150")?;
    assert_close(at_150.slope, 0.05, 1.0e-12, "flat pitch after 100");
    assert_close(at_150.pitch_permille.0, 50.0, 1.0e-10, "flat per-mille");
    Ok(())
}

#[test]
fn duplicate_and_unsorted_events_use_last_value_in_integration() -> TestResult {
    let alignment = TrackAlignment {
        curves: vec![
            CurveEvent {
                track_pos: TrackPos(100.0),
                radius: CurveRadius(800.0),
                cant: CantMm(0.0),
            },
            CurveEvent {
                track_pos: TrackPos(0.0),
                radius: CurveRadius(500.0),
                cant: CantMm(40.0),
            },
            CurveEvent {
                track_pos: TrackPos(100.0),
                radius: CurveRadius(200.0),
                cant: CantMm(60.0),
            },
        ],
        pitches: vec![
            PitchEvent {
                track_pos: TrackPos(100.0),
                permille: PitchPermille(50.0),
            },
            PitchEvent {
                track_pos: TrackPos(0.0),
                permille: PitchPermille(0.0),
            },
            PitchEvent {
                track_pos: TrackPos(100.0),
                permille: PitchPermille(20.0),
            },
        ],
        heights: vec![
            HeightEvent {
                track_pos: TrackPos(50.0),
                height: Meters(2.0),
            },
            HeightEvent {
                track_pos: TrackPos(0.0),
                height: Meters(1.0),
            },
            HeightEvent {
                track_pos: TrackPos(50.0),
                height: Meters(6.0),
            },
        ],
        ..TrackAlignment::default()
    };
    let spline = alignment.integrate_to(TrackPos(200.0))?;
    let before = require(spline.follow(TrackPos(99.999)), "before event")?;
    let at = require(spline.follow(TrackPos(100.0)), "at event")?;
    let after = require(spline.follow(TrackPos(150.0)), "after event")?;
    assert_eq!(before.radius, CurveRadius(500.0));
    assert_eq!(at.radius, CurveRadius(200.0));
    assert_eq!(after.radius, CurveRadius(200.0));
    assert!(
        before.cant.0 > 0.04 && before.cant.0 <= 0.06,
        "cant before duplicate: {}",
        before.cant.0
    );
    assert_close(at.cant.0, 0.06, 1.0e-12, "cant after duplicate");
    assert_close(at.slope, 0.02, 1.0e-12, "duplicate pitch last wins");
    assert_eq!(before.ground_height, Meters(6.0));
    assert_eq!(at.ground_height, Meters(6.0));
    assert_eq!(after.ground_height, Meters(6.0));
    Ok(())
}

#[test]
fn range_integration_and_event_breakpoints_respect_the_step_limit() -> TestResult {
    // Exact event breakpoints and step restarts at events are SmoothPchip
    // behaviour; the default mode breaks at block boundaries instead.
    let alignment = TrackAlignment {
        curves: vec![CurveEvent {
            track_pos: TrackPos(12.34),
            radius: CurveRadius(100.0),
            cant: CantMm(10.0),
        }],
        pitches: vec![PitchEvent {
            track_pos: TrackPos(12.34),
            permille: PitchPermille(10.0),
        }],
        ..TrackAlignment::default()
    };
    let spline = alignment.integrate(
        IntegrationOptions::new(TrackPos(0.0), TrackPos(25.0), Meters(5.0))
            .with_mode(IntegrationMode::SmoothPchip),
    )?;
    let positions = spline
        .samples()
        .iter()
        .map(|sample| sample.track_pos.0)
        .collect::<Vec<_>>();
    assert_eq!(positions, vec![0.0, 5.0, 10.0, 12.34, 17.34, 22.34, 25.0]);
    assert!(spline
        .samples()
        .windows(2)
        .all(|pair| pair[1].track_pos.0 - pair[0].track_pos.0 <= 5.0 + 1.0e-12));
    let after_event = require(spline.follow(TrackPos(12.34)), "event follower")?;
    assert_eq!(after_event.radius, CurveRadius(100.0));
    assert_close(after_event.pitch_permille.0, 10.0, 1.0e-12, "event pitch");

    let between = alignment.integrate(
        IntegrationOptions::new(TrackPos(20.0), TrackPos(25.0), Meters(1.0))
            .with_mode(IntegrationMode::SmoothPchip),
    )?;
    assert_eq!(between.start(), TrackPos(20.0));
    assert_eq!(between.end(), TrackPos(25.0));
    assert_eq!(between.sample_count(), 6);
    let start = require(between.follow(TrackPos(20.0)), "range start")?;
    assert_eq!(start.world_position, DVec3::ZERO);
    assert_eq!(start.yaw.0, 0.0);
    assert_eq!(start.radius, CurveRadius(100.0));
    Ok(())
}

#[test]
fn invalid_spline_inputs_return_structured_errors() {
    let alignment = TrackAlignment::new();
    let checks = [
        TrackSpline::integrate(
            &alignment,
            IntegrationOptions::new(TrackPos(0.0), TrackPos(10.0), Meters(0.0)),
        ),
        TrackSpline::integrate(
            &alignment,
            IntegrationOptions::new(TrackPos(0.0), TrackPos(10.0), Meters(-1.0)),
        ),
        TrackSpline::integrate(
            &alignment,
            IntegrationOptions::new(TrackPos(10.0), TrackPos(5.0), Meters(1.0)),
        ),
        TrackSpline::integrate(
            &alignment,
            IntegrationOptions::new(TrackPos(-1.0), TrackPos(5.0), Meters(1.0)),
        ),
        TrackSpline::integrate(
            &alignment,
            IntegrationOptions::new(TrackPos(0.0), TrackPos(f64::INFINITY), Meters(1.0)),
        ),
    ];
    assert!(checks
        .iter()
        .all(|result| matches!(result, Err(CoreError::InvalidSpline { .. }))));

    let bad_gauge = TrackAlignment {
        gauge: Meters(0.0),
        ..TrackAlignment::default()
    };
    assert!(matches!(
        TrackSpline::integrate(&bad_gauge, IntegrationOptions::to(TrackPos(1.0))),
        Err(CoreError::InvalidSpline { .. })
    ));
    let bad_curve = TrackAlignment {
        curves: vec![CurveEvent {
            track_pos: TrackPos(-3.0),
            radius: CurveRadius(100.0),
            cant: CantMm(0.0),
        }],
        ..TrackAlignment::default()
    };
    assert!(matches!(
        TrackSpline::integrate(&bad_curve, IntegrationOptions::to(TrackPos(1.0))),
        Err(CoreError::InvalidSpline { .. })
    ));
    let bad_pitch = TrackAlignment {
        pitches: vec![PitchEvent {
            track_pos: TrackPos(1.0),
            permille: PitchPermille(f64::NAN),
        }],
        ..TrackAlignment::default()
    };
    assert!(matches!(
        TrackSpline::integrate(&bad_pitch, IntegrationOptions::to(TrackPos(2.0))),
        Err(CoreError::InvalidSpline { .. })
    ));
}

#[test]
fn secondary_rails_follow_primary_curve_cant_pitch_and_lifetimes() -> TestResult {
    // The pitch transition at 50 m is a PCHIP profile, so opt into the smooth
    // mode explicitly; the default block mode applies pitch from block 50.
    let source = concat!(
        "With Track\r\n",
        "0, Track.Curve(300; 100)\r\n",
        "0, Track.RailStart(1; -2; 0.5; 4)\r\n",
        "0, Track.RailStart(2; 2; 0; 5)\r\n",
        "25, Track.Rail(1; -2.5; 0.5; 4)\r\n",
        "50, Track.RailEnd(1; -2.5; 0.5)\r\n",
        "50, Track.Pitch(10)\r\n",
    );
    let document = RouteDocument::from_text("rail-spline.csv", source)?;
    let spline = document.index().integrate(
        IntegrationOptions::to(TrackPos(60.0)).with_mode(IntegrationMode::SmoothPchip),
    )?;
    assert_eq!(spline.secondary_rails().spans().len(), 2);
    let primary_25 = require(spline.follow(TrackPos(25.0)), "primary at 25")?;
    let primary_50 = require(spline.follow(TrackPos(50.0)), "primary at 50")?;
    let primary_60 = require(spline.follow(TrackPos(60.0)), "primary at 60")?;
    assert_eq!(primary_25.radius, CurveRadius(300.0));
    assert!(
        primary_25.yaw.0 < 25.0 / 300.0,
        "uphill pitch shortens the horizontal arc"
    );
    assert_close(
        primary_25.world_position.x,
        300.0 * (1.0 - primary_25.yaw.0.cos()),
        1.0e-9,
        "x at 25",
    );
    assert_close(primary_25.cant.0, 0.1, 1.0e-12, "cant at 25");
    assert!(primary_25.pitch_permille.0 > 0.0 && primary_25.pitch_permille.0 < 10.0);
    assert_close(primary_50.pitch_permille.0, 10.0, 1.0e-10, "pitch at 50");
    assert!(primary_60.world_position.y > primary_50.world_position.y);

    let rail_12_5 = require(
        spline.secondary_rail_at(RailIndex(1), TrackPos(12.5)),
        "rail 1 at 12.5",
    )?;
    let primary_12_5 = require(spline.follow(TrackPos(12.5)), "primary at 12.5")?;
    assert_close(rail_12_5.offset.x.0, -2.25, 1.0e-12, "rail 1 offset x");
    assert_close(rail_12_5.offset.y.0, 0.5, 1.0e-12, "rail 1 offset y");
    assert_eq!(rail_12_5.offset.rail_type, StructureId(4));
    assert_eq!(
        rail_12_5.world_position,
        primary_12_5.local_to_world(DVec3::new(-2.25, 0.5, 0.0))
    );
    let rail_25 = require(
        spline.secondary_rail_at(RailIndex(1), TrackPos(25.0)),
        "rail 1 at 25",
    )?;
    assert_eq!(
        rail_25.world_position,
        primary_25.local_to_world(DVec3::new(-2.5, 0.5, 0.0))
    );
    let rail_50 = require(
        spline.secondary_rail_at(RailIndex(1), TrackPos(50.0)),
        "rail 1 at 50",
    )?;
    assert_eq!(
        rail_50.world_position,
        primary_50.local_to_world(DVec3::new(-2.5, 0.5, 0.0))
    );
    assert!(spline
        .secondary_rail_at(RailIndex(1), TrackPos(50.1))
        .is_none());
    let rail_60 = require(
        spline.secondary_rail_at(RailIndex(2), TrackPos(60.0)),
        "open rail 2 at 60",
    )?;
    assert_eq!(rail_60.offset.rail_type, StructureId(5));
    assert_eq!(
        rail_60.world_position,
        primary_60.local_to_world(DVec3::new(2.0, 0.0, 0.0))
    );
    let attached = require(
        spline.attached_position(RailIndex(2), TrackPos(60.0), Meters(0.5), Meters(1.0)),
        "attached to open rail 2",
    )?;
    assert_eq!(
        attached,
        primary_60.local_to_world(DVec3::new(2.5, 1.0, 0.0))
    );
    let primary = require(
        spline.secondary_rail_at(RailIndex::PRIMARY, TrackPos(60.0)),
        "primary rail",
    )?;
    assert_eq!(primary.world_position, primary_60.world_position);
    assert_eq!(primary.offset.x, Meters(0.0));
    assert!(spline
        .secondary_rail_at(RailIndex(9), TrackPos(60.0))
        .is_none());
    Ok(())
}

#[test]
fn editing_curve_and_rail_reintegrates_attached_objects() -> TestResult {
    let source = concat!(
        "With Track\r\n",
        "0, Track.Curve(1000; 0)\r\n",
        "0, Track.RailStart(1; -2; 0; 4)\r\n",
        "50, Track.FreeObj(1; 7; 0; 0; 0; 0; 0)\r\n",
        "50, Track.FreeObj(0; 8; 3; 2; 0; 0; 0)\r\n",
        "100, Track.Rail(1; -3; 0.5; 4)\r\n",
    );
    let mut document = RouteDocument::from_text("edit-spline.csv", source)?;
    let first_index = document.index().clone();
    // This test exercises continuous interpolation between distant authored
    // controls. Block mode inherits the last offset until the final interval.
    let options = IntegrationOptions::to(TrackPos(100.0)).with_mode(IntegrationMode::SmoothPchip);
    let first_spline = first_index.integrate(options)?;
    let curve_node = match &first_index.commands[0].kind {
        RouteCommandKind::Curve(curve) => curve.origin.node,
        _ => panic!("curve should be first"),
    };
    let rail_node = match &first_index.commands[1].kind {
        RouteCommandKind::Rail(rail) => rail.origin.node,
        _ => panic!("rail should be second"),
    };
    let before_primary_attached = require(
        first_spline.attached_position(
            RailIndex::PRIMARY,
            TrackPos(50.0),
            Meters(3.0),
            Meters(2.0),
        ),
        "primary attached before",
    )?;
    let before_rail_attached = require(
        first_spline.attached_position(RailIndex(1), TrackPos(50.0), Meters(0.0), Meters(0.0)),
        "rail attached before",
    )?;
    let primary_before = require(first_spline.follow(TrackPos(50.0)), "primary before")?;
    assert_eq!(
        before_primary_attached,
        primary_before.local_to_world(DVec3::new(3.0, 2.0, 0.0))
    );
    assert_close(primary_before.yaw.0, 0.05, 1.0e-12, "yaw before edit");
    assert_eq!(
        before_rail_attached,
        primary_before.local_to_world(DVec3::new(-2.5, 0.25, 0.0))
    );

    document.set_curve_radius(curve_node, CurveRadius(300.0))?;
    let curve_spline = document.index().integrate(options)?;
    let primary_after_curve = require(curve_spline.follow(TrackPos(50.0)), "primary after curve")?;
    assert_eq!(primary_after_curve.radius, CurveRadius(300.0));
    assert_close(
        primary_after_curve.yaw.0,
        50.0 / 300.0,
        1.0e-12,
        "yaw after curve edit",
    );
    let after_primary_attached = require(
        curve_spline.attached_position(
            RailIndex::PRIMARY,
            TrackPos(50.0),
            Meters(3.0),
            Meters(2.0),
        ),
        "primary attached after curve",
    )?;
    assert_ne!(after_primary_attached, before_primary_attached);
    assert_eq!(
        after_primary_attached,
        primary_after_curve.local_to_world(DVec3::new(3.0, 2.0, 0.0))
    );
    let end_before = require(first_spline.follow(TrackPos(100.0)), "end before")?;
    let end_after = require(curve_spline.follow(TrackPos(100.0)), "end after")?;
    assert_ne!(end_before.world_position, end_after.world_position);
    assert_ne!(end_before.yaw, end_after.yaw);

    document.set_rail_offset(rail_node, Meters(-4.0), Meters(1.0))?;
    let rail_spline = document.index().integrate(options)?;
    let primary_after_rail = require(
        rail_spline.follow(TrackPos(50.0)),
        "primary after rail edit",
    )?;
    let rail_after = require(
        rail_spline.secondary_rail_at(RailIndex(1), TrackPos(50.0)),
        "rail after offset edit",
    )?;
    assert_close(
        rail_after.offset.x.0,
        -3.5,
        1.0e-12,
        "reinterpolated rail x",
    );
    assert_close(
        rail_after.offset.y.0,
        0.75,
        1.0e-12,
        "reinterpolated rail y",
    );
    assert_eq!(
        rail_after.world_position,
        primary_after_rail.local_to_world(DVec3::new(-3.5, 0.75, 0.0))
    );
    assert_ne!(rail_after.world_position, before_rail_attached);
    let rail0_after = require(
        rail_spline.attached_position(RailIndex::PRIMARY, TrackPos(50.0), Meters(3.0), Meters(2.0)),
        "primary attached after rail edit",
    )?;
    assert_eq!(rail0_after, after_primary_attached);
    assert_eq!(
        document.render_root(),
        source
            .replace("Track.Curve(1000; 0)", "Track.Curve(300; 0)")
            .replace(
                "Track.RailStart(1; -2; 0; 4)",
                "Track.RailStart(1; -4; 1; 4)"
            )
    );

    let free_world_before = first_spline.attached_position(
        RailIndex::PRIMARY,
        TrackPos(50.0),
        Meters(3.0),
        Meters(2.0),
    );
    let free_world_after =
        rail_spline.attached_position(RailIndex::PRIMARY, TrackPos(50.0), Meters(3.0), Meters(2.0));
    assert!(free_world_before.is_some());
    assert_eq!(free_world_after, Some(after_primary_attached));
    Ok(())
}

#[test]
fn editing_track_pos_and_pose_updates_beacon_and_sigf_index_entries() -> TestResult {
    let source = concat!(
        "With Track\r\n",
        "50, Track.Section(0; 2; 4)\r\n",
        "50, Track.SigF(3; 0; -3; 1; 10; 0; 0)\r\n",
        "50, Track.Beacon(2; -1; -1; 17)\r\n",
        "100, Track.Section(1; 3)\r\n",
        "150, Track.Section(2; 4)\r\n",
    );
    let mut document = RouteDocument::from_text("move-entities.csv", source)?;
    let beacon_node = require(document.index().beacons.first(), "beacon")?
        .origin
        .node;
    let sigf_node = require(document.index().sigfs.first(), "sigf")?.origin.node;
    document.relocate_command(beacon_node, TrackPos(75.0))?;
    let beacon = require(document.index().beacons.first(), "beacon after move")?;
    assert_eq!(beacon.track_pos, TrackPos(75.0));
    assert_eq!(beacon.section_anchor, SectionIndex(1));
    assert_eq!(beacon.resolved_section(&document.index().sections), None);
    assert_eq!(
        beacon.linked_section(&document.index().sections),
        Some(SectionIndex(1))
    );
    document.relocate_command(sigf_node, TrackPos(100.0))?;
    let sigf = require(document.index().sigfs.first(), "sigf after move")?;
    assert_eq!(sigf.track_pos, TrackPos(100.0));
    assert_eq!(sigf.section_anchor, SectionIndex(2));
    assert_eq!(
        sigf.resolved_section(&document.index().sections),
        Some(SectionIndex(2))
    );
    document.set_entity_pose(
        sigf.origin.node,
        Pose6 {
            x: Meters(2.0),
            y: Meters(4.0),
            yaw: AngleDegrees(30.0),
            pitch: AngleDegrees(0.0),
            roll: AngleDegrees(0.0),
        },
    )?;
    let sigf = require(document.index().sigfs.first(), "sigf after pose")?;
    assert_eq!(sigf.pose.x, Meters(2.0));
    assert_eq!(sigf.pose.y, Meters(4.0));
    assert_eq!(sigf.pose.yaw, AngleDegrees(30.0));
    let expected = concat!(
        "With Track\r\n",
        "50, Track.Section(0; 2; 4)\r\n",
        "75, Track.Beacon(2; -1; -1; 17)\r\n",
        "100, Track.Section(1; 3)\r\n",
        "100, Track.SigF(3; 0; 2; 4; 30; 0; 0)\r\n",
        "150, Track.Section(2; 4)\r\n",
    );
    assert_eq!(document.render_root(), expected);
    Ok(())
}

#[test]
fn sixty_kilometres_preserves_sub_millimetre_f64_precision() -> TestResult {
    let spline = TrackAlignment::new().integrate_to(TrackPos(60_000.0))?;
    assert_eq!(spline.sample_count(), 60_001);
    let base = require(spline.follow(TrackPos(50_000.0)), "follower at 50 km")?;
    let forward = require(spline.follow(TrackPos(50_000.001)), "follower 1 mm later")?;
    assert_eq!(base.world_position.z, 50_000.0);
    assert_close(
        forward.world_position.z - base.world_position.z,
        0.001,
        1.0e-11,
        "sub-millimetre f64 step at 50 km",
    );
    // The same coordinates rounded to f32 for a GPU would collapse the 1 mm
    // step at this distance, which is why render conversion is camera-relative.
    assert_eq!(
        (base.world_position.z as f32).to_bits(),
        (forward.world_position.z as f32).to_bits()
    );
    Ok(())
}
