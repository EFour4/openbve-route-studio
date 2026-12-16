mod support;

use std::hint::black_box;
use std::time::Instant;

use bve_core::{
    CantMm, CurveEvent, CurveRadius, IntegrationOptions, Meters, PitchEvent, PitchPermille,
    TrackAlignment, TrackPos, TrackSpline,
};
use support::TestResult;

#[test]
fn sixty_kilometres_at_one_metre_steps_stays_inside_budget() -> TestResult {
    let alignment = TrackAlignment {
        curves: vec![CurveEvent {
            track_pos: TrackPos(0.0),
            radius: CurveRadius(1500.0),
            cant: CantMm(60.0),
        }],
        pitches: vec![
            PitchEvent {
                track_pos: TrackPos(0.0),
                permille: PitchPermille(0.0),
            },
            PitchEvent {
                track_pos: TrackPos(20_000.0),
                permille: PitchPermille(10.0),
            },
            PitchEvent {
                track_pos: TrackPos(40_000.0),
                permille: PitchPermille(0.0),
            },
            PitchEvent {
                track_pos: TrackPos(60_000.0),
                permille: PitchPermille(0.0),
            },
        ],
        ..TrackAlignment::default()
    };
    let options = IntegrationOptions::new(TrackPos(0.0), TrackPos(60_000.0), Meters(1.0));

    // Warm up allocator/pages so the measurement reflects re-integration.
    let mut spline = TrackSpline::integrate(&alignment, options)?;
    assert_eq!(spline.sample_count(), 60_001);
    assert_eq!(spline.interval_count(), 60_000);
    assert_eq!(spline.samples()[0].track_pos, TrackPos(0.0));
    assert_eq!(
        spline.samples().last().map(|sample| sample.track_pos),
        Some(TrackPos(60_000.0))
    );
    let end = spline.follow(TrackPos(60_000.0));
    assert!(end.is_some());
    assert_eq!(
        spline.samples().last().map(|sample| sample.world_position),
        end.map(|follower| follower.world_position)
    );

    const ITERATIONS: u32 = 5;
    let started = Instant::now();
    let mut checksum = 0.0_f64;
    for _ in 0..ITERATIONS {
        spline = TrackSpline::integrate(&alignment, options)?;
        checksum += black_box(
            spline
                .samples()
                .last()
                .map_or(0.0, |sample| sample.world_position.z),
        );
    }
    let elapsed = started.elapsed();
    let average = elapsed / ITERATIONS;
    black_box(checksum);
    eprintln!(
        "60 km @ 1 m ({}/{} samples): {} rebuilds in {:?}, average {:?}",
        spline.sample_count(),
        60_000,
        ITERATIONS,
        elapsed,
        average
    );

    if cfg!(debug_assertions) {
        // Debug builds are intentionally unoptimized. The release gate below
        // is the interactive <5 ms requirement.
        assert!(
            average.as_millis() < 1_000,
            "debug rebuild was unexpectedly slow: {average:?}"
        );
    } else {
        assert!(
            average < std::time::Duration::from_millis(5),
            "60 km re-integration exceeded the 5 ms release budget: {average:?}"
        );
    }
    Ok(())
}

#[test]
fn sixty_kilometres_of_straight_track_is_also_inside_budget() -> TestResult {
    let alignment = TrackAlignment::new();
    let options = IntegrationOptions::new(TrackPos(0.0), TrackPos(60_000.0), Meters(1.0));
    let spline = TrackSpline::integrate(&alignment, options)?;
    assert_eq!(spline.sample_count(), 60_001);
    let started = Instant::now();
    let mut checksum = 0.0_f64;
    for _ in 0..5 {
        let rebuilt = TrackSpline::integrate(&alignment, options)?;
        checksum += black_box(rebuilt.sample_count() as f64);
    }
    let average = started.elapsed() / 5;
    black_box(checksum);
    eprintln!("60 km straight @ 1 m: average rebuild {:?}", average);
    if cfg!(debug_assertions) {
        assert!(
            average.as_millis() < 1_000,
            "debug rebuild too slow: {average:?}"
        );
    } else {
        assert!(
            average < std::time::Duration::from_millis(5),
            "60 km straight rebuild exceeded 5 ms: {average:?}"
        );
    }
    Ok(())
}
