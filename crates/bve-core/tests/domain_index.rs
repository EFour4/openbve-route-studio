mod support;

use bve_core::{
    effective_cant, resolve_section, CantBehavior, CurveRadius, IntegrationOptions, Meters,
    PitchPermille, RailIndex, RouteCommandKind, RouteDocument, SectionBehavior, SectionIndex,
    SectionOffset, SectionSource, SpeedKph, StructureId, TrackPos, WallAction,
};
use support::{assert_close, require, TestResult};

const ROUTE: &str = concat!(
    "With Options\r\n",
    ".UnitOfSpeed 3.6\r\n",
    "With Route\r\n",
    ".Gauge 1435\r\n",
    "With Track\r\n",
    "0, .Curve(600; 80)\r\n",
    "0, .Pitch(12)\r\n",
    "0, .Height(2.5)\r\n",
    "0, .RailStart(1; -2.2; 0.1; 4)\r\n",
    "0, .RailStart(2; 2; 0; 7)\r\n",
    "0, .Wall(0; -1; 2)\r\n",
    "0, .Dike(0; 1; 5)\r\n",
    "0, .Form(0; 1; 3; 7)\r\n",
    "25, .Rail(1; -2.5; 0.2; 6)\r\n",
    "25, .FreeObj(1; 9; -1.5; 0.4; 15; 2; -3)\r\n",
    "50, .Section(0; 2; 4)\r\n",
    "50, .SigF(3; 0; -3; 1; 10; 0; 0)\r\n",
    "50, .Signal(-4; 0; 2; 5; 0; 0; 0)\r\n",
    "50, .Limit(10; 1; 0)\r\n",
    "50, .Sta TEST;;;0;R;0;ATC;arr.wav;30;120;dep.wav;2\r\n",
    "50, .Stop(1; 3; 4; 6)\r\n",
    "50, .Beacon(7; -1; 0; -12345; 1.5; 0.25; 10; 20; 30)\r\n",
    "60, .RailType(1; 8)\r\n",
    "60, .RailType(2; 9)\r\n",
    "70, .Rail(1; -2.7; 0.25; 8)\r\n",
    "70, .Rail(2; 2.5; 0.1)\r\n",
    "75, .Section(2; 3)\r\n",
    "75, .SigF(4; 1; 2; 1; 0; 0; 0)\r\n",
    "75, .Beacon(7; 2; -1; 42)\r\n",
    "100, .Section(0; 1; 2; 3)\r\n",
    "100, .RailEnd(1; -3.0; 0.1)\r\n",
    "100, .RailEnd(2)\r\n",
    "100, .WallEnd(0)\r\n",
    "100, .DikeEnd(0)\r\n",
    "120, .Section(0; 4)\r\n",
);

#[test]
fn parses_every_domain_model_in_sorted_order() -> TestResult {
    let document = RouteDocument::from_text("domain.csv", ROUTE)?;
    assert_eq!(document.render_root(), ROUTE);
    let index = document.index();
    assert_eq!(index.commands.len(), 30);
    assert_eq!(index.extent(), TrackPos(120.0));
    assert_eq!(index.options.unit_of_speed, 3.6);
    assert_eq!(index.options.gauge, Meters(1.435));
    assert_eq!(index.options.cant_behavior, CantBehavior::Unsigned);
    assert_eq!(index.options.section_behavior, SectionBehavior::Default);
    assert!(index
        .commands
        .windows(2)
        .all(|pair| pair[0].track_pos <= pair[1].track_pos));
    assert_eq!(index.commands[0].track_pos, TrackPos(0.0));
    assert_eq!(index.commands[0].kind.canonical_name(), "Track.Curve");

    assert_eq!(index.rails.len(), 9);
    assert_eq!(index.walls.len(), 2);
    assert_eq!(index.dikes.len(), 2);
    assert_eq!(index.forms.len(), 1);
    assert_eq!(index.free_objects.len(), 1);
    assert_eq!(index.beacons.len(), 2);
    assert_eq!(index.sections.len(), 5);
    assert_eq!(index.sigfs.len(), 2);
    assert_eq!(index.functional_signals.len(), 1);
    assert_eq!(index.limits.len(), 1);
    assert_eq!(index.stops.len(), 1);
    assert_eq!(index.stations.len(), 1);
    assert_eq!(index.alignment.curves.len(), 1);
    assert_eq!(index.alignment.pitches.len(), 1);
    assert_eq!(index.alignment.heights.len(), 1);

    let curve_event = require(index.alignment.curves.first(), "curve event expected")?;
    assert_eq!(curve_event.radius, CurveRadius(600.0));
    assert_eq!(curve_event.cant.0, 80.0);
    let pitch_event = require(index.alignment.pitches.first(), "pitch event expected")?;
    assert_eq!(pitch_event.permille, PitchPermille(12.0));
    let height_event = require(index.alignment.heights.first(), "height event expected")?;
    assert_eq!(height_event.height, Meters(2.5));

    let wall = require(index.walls.first(), "wall expected")?;
    assert_eq!(wall.rail, RailIndex::PRIMARY);
    assert_eq!(
        wall.action,
        WallAction::Set {
            direction: -1,
            structure: StructureId(2)
        }
    );
    assert_eq!(index.walls[1].action, WallAction::End);
    assert_eq!(
        require(index.dikes.first(), "dike expected")?.action,
        WallAction::Set {
            direction: 1,
            structure: StructureId(5)
        }
    );
    assert_eq!(index.dikes[1].action, WallAction::End);
    let form = require(index.forms.first(), "form expected")?;
    assert_eq!((form.rail1, form.rail2), (RailIndex(0), RailIndex(1)));
    assert_eq!(
        (form.roof_structure, form.form_structure),
        (StructureId(3), StructureId(7))
    );

    let free = require(index.free_objects.first(), "free object expected")?;
    assert_eq!(free.track_pos, TrackPos(25.0));
    assert_eq!(free.rail, RailIndex(1));
    assert_eq!(free.structure, StructureId(9));
    assert_eq!(free.pose.x, Meters(-1.5));
    assert_eq!(free.pose.y, Meters(0.4));
    assert_eq!(free.pose.yaw.0, 15.0);
    assert_eq!(free.pose.pitch.0, 2.0);
    assert_eq!(free.pose.roll.0, -3.0);

    assert_eq!(
        index
            .sections
            .iter()
            .map(|section| section.track_pos.0)
            .collect::<Vec<_>>(),
        vec![50.0, 50.0, 75.0, 100.0, 120.0]
    );
    assert_eq!(
        index
            .sections
            .iter()
            .map(|section| section.block_index)
            .collect::<Vec<_>>(),
        vec![
            SectionIndex(0),
            SectionIndex(1),
            SectionIndex(2),
            SectionIndex(3),
            SectionIndex(4)
        ]
    );
    assert_eq!(
        index
            .sections
            .iter()
            .map(|section| section.source)
            .collect::<Vec<_>>(),
        vec![
            SectionSource::Explicit,
            SectionSource::ImplicitSignal,
            SectionSource::Explicit,
            SectionSource::Explicit,
            SectionSource::Explicit
        ]
    );
    assert_eq!(
        index.sections[0]
            .aspects
            .iter()
            .map(|aspect| aspect.0)
            .collect::<Vec<_>>(),
        vec![0, 2, 4]
    );
    assert_eq!(index.sections[0].aspect_count(), 3);
    assert_eq!(
        index.sections[1]
            .aspects
            .iter()
            .map(|aspect| aspect.0)
            .collect::<Vec<_>>(),
        vec![0, 2, 3, 4]
    );
    assert_eq!(index.sections[2].aspect_count(), 2);
    assert_eq!(index.sections[3].aspect_count(), 4);
    assert_eq!(index.sections[4].aspect_count(), 2);
    let section_100 = require(
        index
            .sections
            .iter()
            .find(|section| section.track_pos == TrackPos(100.0)),
        "section at 100 expected",
    )?;
    assert_eq!(section_100.origin.span.file, document.root_id());
    assert_eq!(section_100.origin.span.len(), 21);
    assert_eq!(
        &document.render_root()[section_100.origin.span.start..section_100.origin.span.end],
        " .Section(0; 1; 2; 3)"
    );

    let functional = require(
        index.functional_signals.first(),
        "functional signal expected",
    )?;
    assert_eq!(functional.aspects_code, -4);
    assert_eq!(functional.unused, Some(0));
    assert_eq!(functional.pose.x, Meters(2.0));
    assert_eq!(functional.pose.y, Meters(5.0));
    assert_eq!(functional.pose.yaw.0, 0.0);
    assert_eq!(functional.governed_section, SectionIndex(2));
    assert_eq!(
        functional.resolved_section(&index.sections),
        Some(SectionIndex(2))
    );

    let limit = require(index.limits.first(), "limit expected")?;
    assert_eq!(limit.speed, SpeedKph(36.0));
    assert_eq!((limit.post, limit.course), (1, 0));

    let stop = require(index.stops.first(), "stop expected")?;
    assert_eq!(stop.direction, 1);
    assert_eq!(stop.backward_tolerance, Meters(3.0));
    assert_eq!(stop.forward_tolerance, Meters(4.0));
    assert_eq!(stop.cars, 6);

    let station = require(index.stations.first(), "station expected")?;
    assert_eq!(station.name, "TEST");
    assert_eq!(station.arrival_time, "");
    assert_eq!(station.departure_time, "");
    assert!(!station.pass_alarm);
    assert_eq!(station.doors, "R");
    assert!(!station.forced_red_signal);
    assert_eq!(station.system, "ATC");
    assert_eq!(station.arrival_sound, "arr.wav");
    assert_eq!(require(station.stop_duration, "stop duration")?.0, 30.0);
    assert_eq!(
        require(station.passenger_ratio, "passenger ratio")?.0,
        120.0
    );
    assert_eq!(station.departure_sound, "dep.wav");
    assert_eq!(station.timetable_index, Some(2));
    Ok(())
}

#[test]
fn beacons_and_signals_resolve_their_section_boundaries() -> TestResult {
    let document = RouteDocument::from_text("sections.csv", ROUTE)?;
    let index = document.index();
    let sections = &index.sections;
    let first_signal = &index.sigfs[0];
    assert_eq!(first_signal.track_pos, TrackPos(50.0));
    assert_eq!(first_signal.signal_index.0, 3);
    assert_eq!(first_signal.section_offset, SectionOffset(0));
    assert_eq!(first_signal.section_anchor, SectionIndex(1));
    assert_eq!(
        first_signal.resolved_section(sections),
        Some(SectionIndex(1))
    );
    assert_eq!(sections[1].source, SectionSource::ImplicitSignal);
    assert_eq!(first_signal.pose.x, Meters(-3.0));
    assert_eq!(first_signal.pose.y, Meters(1.0));
    assert_eq!(first_signal.pose.yaw.0, 10.0);
    let second_signal = &index.sigfs[1];
    assert_eq!(second_signal.track_pos, TrackPos(75.0));
    assert_eq!(second_signal.section_offset, SectionOffset(1));
    assert_eq!(second_signal.section_anchor, SectionIndex(3));
    assert_eq!(
        second_signal.resolved_section(sections),
        Some(SectionIndex(4))
    );

    assert_eq!(
        resolve_section(sections, SectionIndex(1), SectionOffset(0)),
        Some(SectionIndex(1))
    );
    assert_eq!(
        resolve_section(sections, SectionIndex(1), SectionOffset(1)),
        Some(SectionIndex(2))
    );
    assert_eq!(
        resolve_section(sections, SectionIndex(1), SectionOffset(3)),
        Some(SectionIndex(4))
    );
    assert_eq!(
        resolve_section(sections, SectionIndex(1), SectionOffset(4)),
        None
    );
    assert_eq!(
        resolve_section(sections, SectionIndex(0), SectionOffset(0)),
        Some(SectionIndex(0))
    );
    assert_eq!(
        resolve_section(sections, SectionIndex(0), SectionOffset(5)),
        None
    );
    assert_eq!(
        resolve_section(sections, SectionIndex(3), SectionOffset(-1)),
        None
    );
    assert_eq!(
        SectionIndex(2).checked_offset(SectionOffset(-1)),
        Some(SectionIndex(1))
    );
    assert_eq!(SectionIndex(0).checked_offset(SectionOffset(-1)), None);

    let first_beacon = &index.beacons[0];
    assert_eq!(first_beacon.track_pos, TrackPos(50.0));
    assert_eq!(first_beacon.beacon_type.0, 7);
    assert_eq!(first_beacon.structure, StructureId(-1));
    assert!(!first_beacon.structure.is_present());
    assert_eq!(first_beacon.payload.0, -12345);
    assert_eq!(
        first_beacon.payload.to_le_bytes(),
        (-12345_i32).to_le_bytes()
    );
    assert_eq!(first_beacon.pose.x, Meters(1.5));
    assert_eq!(first_beacon.pose.y, Meters(0.25));
    assert_eq!(first_beacon.pose.yaw.0, 10.0);
    assert_eq!(first_beacon.pose.pitch.0, 20.0);
    assert_eq!(first_beacon.pose.roll.0, 30.0);
    assert_eq!(first_beacon.section_anchor, SectionIndex(2));
    assert_eq!(
        first_beacon.resolved_section(sections),
        Some(SectionIndex(2))
    );
    assert_eq!(first_beacon.linked_section(sections), Some(SectionIndex(2)));

    let special = &index.beacons[1];
    assert_eq!(special.track_pos, TrackPos(75.0));
    assert_eq!(special.structure, StructureId(2));
    assert_eq!(special.section_offset, SectionOffset(-1));
    assert_eq!(special.section_anchor, SectionIndex(3));
    assert_eq!(special.payload.0, 42);
    assert_eq!(special.resolved_section(sections), None);
    assert_eq!(special.linked_section(sections), Some(SectionIndex(3)));
    Ok(())
}

#[test]
fn section_anchors_follow_sorted_parse_order_and_implicit_signal_sections() -> TestResult {
    let source = concat!(
        "50, Track.SigF(3; 0)\r\n",
        "50, Track.Section(0; 2)\r\n",
        "100, Track.Signal(-2; 0)\r\n",
        "100, Track.SigF(4; 0)\r\n",
        "150, Track.Section(1; 4)\r\n",
        "150, Track.SigF(5; 1)\r\n",
        "200, Track.Section(2; 5)\r\n",
        "250, Track.Section(0; 6)\r\n",
    );
    let document = RouteDocument::from_text("anchors.csv", source)?;
    let index = document.index();
    assert_eq!(index.sections.len(), 5);
    assert_eq!(
        index
            .sections
            .iter()
            .map(|section| section.track_pos.0)
            .collect::<Vec<_>>(),
        vec![50.0, 100.0, 150.0, 200.0, 250.0]
    );
    assert_eq!(
        index
            .sections
            .iter()
            .map(|section| section.source)
            .collect::<Vec<_>>(),
        vec![
            SectionSource::Explicit,
            SectionSource::ImplicitSignal,
            SectionSource::Explicit,
            SectionSource::Explicit,
            SectionSource::Explicit
        ]
    );
    assert_eq!(index.sections[1].block_index, SectionIndex(1));
    assert_eq!(
        index.sections[1].origin.node,
        index.functional_signals[0].origin.node
    );
    assert_eq!(
        index.sections[1]
            .aspects
            .iter()
            .map(|aspect| aspect.0)
            .collect::<Vec<_>>(),
        vec![0, 4]
    );
    assert_eq!(
        index.functional_signals[0].governed_section,
        SectionIndex(2)
    );
    assert_eq!(
        index
            .sigfs
            .iter()
            .map(|signal| signal.section_anchor)
            .collect::<Vec<_>>(),
        vec![SectionIndex(0), SectionIndex(2), SectionIndex(3)]
    );
    assert_eq!(
        index
            .sigfs
            .iter()
            .map(|signal| signal.resolved_section(&index.sections))
            .collect::<Vec<_>>(),
        vec![
            Some(SectionIndex(0)),
            Some(SectionIndex(2)),
            Some(SectionIndex(4))
        ]
    );
    Ok(())
}

#[test]
fn secondary_rail_schedule_interpolates_types_and_lifetimes() -> TestResult {
    let document = RouteDocument::from_text("rails.csv", ROUTE)?;
    let index = document.index();
    let rails = &index.secondary_rails;
    assert_eq!(rails.spans().len(), 2);
    assert!(!rails.is_empty());
    let rail_one = &rails.spans()[0];
    assert_eq!(rail_one.rail, RailIndex(1));
    assert_eq!(rail_one.start, TrackPos(0.0));
    assert_eq!(rail_one.end, Some(TrackPos(100.0)));
    assert_eq!(rail_one.points.len(), 5);

    let at_0 = require(rails.offset_at(RailIndex(1), TrackPos(0.0)), "rail 1 at 0")?;
    assert_eq!(
        (at_0.x, at_0.y, at_0.rail_type),
        (Meters(-2.2), Meters(0.1), StructureId(4))
    );
    let at_12_5 = require(
        rails.offset_at(RailIndex(1), TrackPos(12.5)),
        "rail 1 at 12.5",
    )?;
    assert_close(at_12_5.x.0, -2.35, 1.0e-12, "interpolated rail x");
    assert_close(at_12_5.y.0, 0.15, 1.0e-12, "interpolated rail y");
    assert_eq!(at_12_5.rail_type, StructureId(4));

    let at_25 = require(
        rails.offset_at(RailIndex(1), TrackPos(25.0)),
        "rail 1 at 25",
    )?;
    assert_eq!(
        (at_25.x, at_25.y, at_25.rail_type),
        (Meters(-2.5), Meters(0.2), StructureId(6))
    );
    let at_60 = require(
        rails.offset_at(RailIndex(1), TrackPos(60.0)),
        "rail 1 at 60",
    )?;
    assert_eq!(at_60.rail_type, StructureId(8));
    assert_eq!((at_60.x, at_60.y), (Meters(-2.5), Meters(0.2)));
    let at_90 = require(
        rails.offset_at(RailIndex(1), TrackPos(90.0)),
        "rail 1 at 90",
    )?;
    assert_close(at_90.x.0, -2.9, 1.0e-12, "rail 1 x at 90");
    assert_close(at_90.y.0, 0.15, 1.0e-12, "rail 1 y at 90");
    let at_100 = require(
        rails.offset_at(RailIndex(1), TrackPos(100.0)),
        "rail 1 at 100",
    )?;
    assert_eq!(
        (at_100.x, at_100.y, at_100.rail_type),
        (Meters(-3.0), Meters(0.1), StructureId(8))
    );
    assert!(rails.offset_at(RailIndex(1), TrackPos(100.01)).is_none());

    // Rail 2 exercises defaulted Rail arguments and an open type change.
    let rail_two_at_35 = require(
        rails.offset_at(RailIndex(2), TrackPos(35.0)),
        "rail 2 at 35",
    )?;
    assert_eq!(
        (rail_two_at_35.x, rail_two_at_35.y, rail_two_at_35.rail_type),
        (Meters(2.0), Meters(0.0), StructureId(7))
    );
    let rail_two_at_65 = require(
        rails.offset_at(RailIndex(2), TrackPos(65.0)),
        "rail 2 at 65",
    )?;
    assert_close(rail_two_at_65.x.0, 2.25, 1.0e-12, "rail 2 x at 65");
    assert_close(rail_two_at_65.y.0, 0.05, 1.0e-12, "rail 2 y at 65");
    assert_eq!(rail_two_at_65.rail_type, StructureId(9));
    let rail_two_at_100 = require(
        rails.offset_at(RailIndex(2), TrackPos(100.0)),
        "rail 2 at 100",
    )?;
    assert_eq!(
        (
            rail_two_at_100.x,
            rail_two_at_100.y,
            rail_two_at_100.rail_type
        ),
        (Meters(2.5), Meters(0.1), StructureId(9))
    );
    assert!(rails.offset_at(RailIndex(2), TrackPos(100.01)).is_none());
    assert!(rails
        .offset_at(RailIndex::PRIMARY, TrackPos(10.0))
        .is_none());
    assert!(rails.offset_at(RailIndex(9), TrackPos(10.0)).is_none());
    Ok(())
}

#[test]
fn indexed_spline_uses_the_parsed_alignment_and_secondary_rails() -> TestResult {
    let document = RouteDocument::from_text("integrate.csv", ROUTE)?;
    let index = document.index();
    let spline = index.integrate(IntegrationOptions::to(TrackPos(100.0)))?;
    assert_eq!(spline.sample_count(), 101);
    assert_eq!(spline.start(), TrackPos(0.0));
    assert_eq!(spline.end(), TrackPos(100.0));
    let follower = require(spline.follow(TrackPos(50.0)), "follower at 50")?;
    assert_eq!(follower.radius, CurveRadius(600.0));
    assert_close(follower.pitch_permille.0, 12.0, 1.0e-9, "pitch");
    assert_close(
        follower.cant_angle.0,
        0.08_f64.atan2(1.435),
        1.0e-12,
        "cant roll",
    );
    assert_eq!(follower.ground_height, Meters(2.5));
    assert!(
        follower.yaw.0 < 50.0 / 600.0,
        "pitch reduces horizontal arc length"
    );
    assert_close(
        follower.world_position.x,
        600.0 * (1.0 - follower.yaw.0.cos()),
        1.0e-9,
        "x at 50",
    );

    let rail = require(
        spline.secondary_rail_at(RailIndex(1), TrackPos(90.0)),
        "rail 1 at 90",
    )?;
    // The 70 m update belongs to block 50. Block 75 inherits it, then
    // interpolates 60% of the way to the RailEnd at 100.
    assert_close(rail.offset.x.0, -2.88, 1.0e-12, "sampled rail x");
    assert_eq!(
        rail.primary,
        require(spline.follow(TrackPos(90.0)), "primary at 90")?
    );
    let yaw = 102.5 / (600.0 * (1.0 + 0.012_f64.powi(2)).sqrt());
    let expected =
        rail.primary.world_position + glam::DVec3::new(-2.88 * yaw.cos(), 0.16, 2.88 * yaw.sin());
    assert!(rail.world_position.distance(expected) < 1e-10);
    let primary_rail = require(
        spline.secondary_rail_at(RailIndex::PRIMARY, TrackPos(50.0)),
        "primary rail query",
    )?;
    assert_eq!(primary_rail.offset.x, Meters(0.0));
    assert_eq!(primary_rail.offset.y, Meters(0.0));
    assert_eq!(primary_rail.world_position, follower.world_position);
    let attached = require(
        spline.attached_position(RailIndex(1), TrackPos(90.0), Meters(0.5), Meters(0.25)),
        "attached position",
    )?;
    let block = require(
        spline.rail_block(RailIndex(1), TrackPos(90.0)),
        "rail block",
    )?;
    let forward = (block.end - block.start).normalize();
    let side = glam::DVec3::Y.cross(forward).normalize();
    // The sample follows the interpolated arc. Point objects advance
    // 15 metres from the start of the 75 m block along its unit chord.
    let origin = block.start + forward * 15.;
    assert!(origin.distance(rail.world_position) > 0.1);
    assert!(attached.distance(origin + side * 0.5 + forward.cross(side) * 0.25) < 1e-10);
    assert!(spline
        .secondary_rail_at(RailIndex(1), TrackPos(100.01))
        .is_none());
    Ok(())
}

#[test]
fn unit_of_length_speed_and_block_length_apply_during_parsing() -> TestResult {
    let source = concat!(
        "With Options\r\n",
        ".UnitOfLength 1; 0.3048\r\n",
        ".UnitOfSpeed 3.6\r\n",
        ".BlockLength 100:0\r\n",
        ".CantBehavior 1\r\n",
        ".SectionBehavior 1\r\n",
        "With Track\r\n",
        "10, .Pitch(5)\r\n",
        "10:5, .FreeObj(0; 1; 2:1; 1; 0; 0; 0)\r\n",
        "20, .Limit(10)\r\n",
    );
    let document = RouteDocument::from_text("units.csv", source)?;
    let index = document.index();
    assert_eq!(index.options.units_of_length, vec![1.0, 0.3048]);
    assert_eq!(index.options.block_length, Meters(100.0));
    assert_eq!(index.options.cant_behavior, CantBehavior::Signed);
    assert_eq!(index.options.section_behavior, SectionBehavior::Simplified);
    assert_eq!(index.options.unit_of_speed, 3.6);

    let positions = index
        .commands
        .iter()
        .map(|command| (command.kind.canonical_name(), command.track_pos.0))
        .collect::<Vec<_>>();
    assert_eq!(positions.len(), 3);
    assert_eq!(positions[0].0, "Track.Pitch");
    assert_close(
        positions[0].1,
        10.0 * 0.3048,
        1.0e-12,
        "single-unit position",
    );
    assert_eq!(positions[1].0, "Track.Limit");
    assert_close(
        positions[1].1,
        20.0 * 0.3048,
        1.0e-12,
        "single-unit position",
    );
    assert_eq!(positions[2].0, "Track.FreeObj");
    assert_close(
        positions[2].1,
        10.0 + 5.0 * 0.3048,
        1.0e-12,
        "compound position",
    );

    let free = require(index.free_objects.first(), "free object expected")?;
    assert_close(free.pose.x.0, 2.0 + 0.3048, 1.0e-12, "compound X");
    assert_close(free.pose.y.0, 0.3048, 1.0e-12, "single-unit Y");
    let limit = require(index.limits.first(), "limit expected")?;
    assert_eq!(limit.speed, SpeedKph(36.0));
    Ok(())
}

#[test]
fn defaults_aliases_space_style_and_cant_behavior_are_supported() -> TestResult {
    let source = concat!(
        "With Track\r\n",
        "0, Track.Station(Local; 10:00; 10:01; 1; ATC; bye.wav)\r\n",
        "0, Track.Signal(-2;;-3;5)\r\n",
        "0, Track.RailStart(3; 5), Track.RailEnd(3)\r\n",
        "10, Track.Pitch 5, Track.FreeObj 0; 2\r\n",
        "20, Track.Beacon(1; -1; 0; 7)\r\n",
    );
    let document = RouteDocument::from_text("defaults.csv", source)?;
    let index = document.index();
    assert_eq!(index.stations.len(), 1);
    let station = &index.stations[0];
    assert_eq!(station.name, "Local");
    assert_eq!(station.arrival_time, "10:00");
    assert_eq!(station.departure_time, "10:01");
    assert!(station.forced_red_signal);
    assert_eq!(station.system, "ATC");
    assert_eq!(station.departure_sound, "bye.wav");
    assert_eq!(station.doors, "B");
    assert_eq!(require(station.stop_duration, "default duration")?.0, 15.0);
    assert_eq!(require(station.passenger_ratio, "default ratio")?.0, 100.0);
    assert_eq!(station.timetable_index, None);

    let signal = require(index.functional_signals.first(), "signal")?;
    assert_eq!(signal.aspects_code, -2);
    assert_eq!(signal.unused, None);
    assert_eq!(signal.pose.x, Meters(-3.0));
    assert_eq!(signal.pose.y, Meters(5.0));

    assert_eq!(index.rails.len(), 2);
    assert_eq!(index.rails[0].x, Meters(5.0));
    assert_eq!(index.rails[0].y, Meters(0.0));
    assert_eq!(index.rails[0].rail_type, StructureId(0));
    assert_eq!(index.rails[1].x, Meters(5.0));
    assert_eq!(index.rails[1].y, Meters(0.0));
    assert_eq!(index.rails[1].rail_type, StructureId(0));
    assert_eq!(index.rails[1].action, bve_core::RailAction::End);

    let pitch = require(
        index
            .commands
            .iter()
            .find_map(|command| match &command.kind {
                RouteCommandKind::Pitch(pitch) => Some(pitch),
                _ => None,
            }),
        "space-style pitch",
    )?;
    assert_eq!(pitch.permille, PitchPermille(5.0));
    let free = require(index.free_objects.first(), "space-style free obj")?;
    assert_eq!(free.track_pos, TrackPos(10.0));
    assert_eq!(free.rail, RailIndex::PRIMARY);
    assert_eq!(free.structure, StructureId(2));
    assert_eq!(free.pose, bve_core::Pose6::default());
    assert_eq!(index.beacons.len(), 1);
    assert_eq!(index.beacons[0].track_pos, TrackPos(20.0));
    assert_eq!(index.beacons[0].structure, StructureId(-1));

    assert_eq!(
        effective_cant(
            CurveRadius(400.0),
            bve_core::CantMm(-80.0),
            CantBehavior::Signed
        ),
        Meters(-0.08)
    );
    assert_eq!(
        effective_cant(
            CurveRadius(400.0),
            bve_core::CantMm(-80.0),
            CantBehavior::Unsigned
        ),
        Meters(0.08)
    );
    assert_eq!(
        effective_cant(
            CurveRadius(-400.0),
            bve_core::CantMm(80.0),
            CantBehavior::Unsigned
        ),
        Meters(-0.08)
    );
    assert_eq!(
        effective_cant(
            CurveRadius(0.0),
            bve_core::CantMm(60.0),
            CantBehavior::Signed
        ),
        Meters(0.06)
    );
    assert_eq!(
        effective_cant(
            CurveRadius(0.0),
            bve_core::CantMm(60.0),
            CantBehavior::Unsigned
        ),
        Meters(0.0)
    );
    Ok(())
}
