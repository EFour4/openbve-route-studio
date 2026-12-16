mod support;

use bve_core::{
    BeaconPayload, BeaconType, CantMm, CoreError, CurveRadius, Meters, PitchPermille, Pose6,
    RailIndex, RouteCommandKind, RouteDocument, SectionIndex, SectionOffset, SignalIndex,
    StructureId, TrackPos,
};
use support::{require, TempDir, TestResult};

#[test]
fn lossless_roundtrip_preserves_bom_encodings_comments_and_unknown_commands() -> TestResult {
    let source = "\u{feff}; Header — 路線\r\nWith Route\r\n.Comment 測試,$Chr(44) keep\r\nWith Track\r\n0, .Curve(600; 50)\r\n25, .Pitch 12, .Height(1.5)\r\n50, Track.Fog 10; 20; 1; 2; 3\r\n;; tail\r\nTrack.Buffer";
    let document = RouteDocument::from_text("memory.csv", source)?;
    assert_eq!(document.render_root(), source);
    assert_eq!(document.files().count(), 1);
    let index = document.index();
    assert_eq!(index.commands.len(), 3);
    assert_eq!(index.commands[0].track_pos, TrackPos(0.0));
    assert!(matches!(
        &index.commands[0].kind,
        RouteCommandKind::Curve(curve) if curve.radius == CurveRadius(600.0) && curve.cant == CantMm(50.0)
    ));
    assert!(matches!(
        &index.commands[1].kind,
        RouteCommandKind::Pitch(pitch) if pitch.permille == PitchPermille(12.0)
    ));
    assert!(matches!(
        &index.commands[2].kind,
        RouteCommandKind::Height(height) if height.height == Meters(1.5)
    ));

    let temp = TempDir::new("roundtrip")?;
    let path = temp.write("route.csv", source)?;
    let loaded = RouteDocument::load(&path)?;
    assert_eq!(loaded.render_root(), source);
    loaded.save_file(loaded.root_id(), temp.path().join("copy.csv"))?;
    let copied = std::fs::read_to_string(temp.path().join("copy.csv"))?;
    assert_eq!(copied, source);
    Ok(())
}

#[test]
fn patches_only_argument_bytes_and_refreshes_spans() -> TestResult {
    let source = "; header\r\n0, Track.Curve(600; 50)\r\n\t25, Track.Pitch(10), ; keep note\r\nTrack.Fog(1;2)   ";
    let mut document = RouteDocument::from_text("memory.csv", source)?;
    let index = document.index();
    let curve_node = match &index.commands[0].kind {
        RouteCommandKind::Curve(curve) => curve.origin.node,
        _ => panic!("first command should be a curve"),
    };
    let pitch_node = match &index.commands[1].kind {
        RouteCommandKind::Pitch(pitch) => pitch.origin.node,
        _ => panic!("second command should be pitch"),
    };

    document.set_curve_radius(curve_node, CurveRadius(800.0))?;
    let after_radius = source.replacen("Track.Curve(600; 50)", "Track.Curve(800; 50)", 1);
    assert_eq!(document.render_root(), after_radius);
    document.set_curve_cant(curve_node, CantMm(75.0))?;
    let after_cant = after_radius.replacen("Track.Curve(800; 50)", "Track.Curve(800; 75)", 1);
    assert_eq!(document.render_root(), after_cant);
    document.set_pitch(pitch_node, PitchPermille(15.0))?;
    let expected = after_cant.replacen("Track.Pitch(10)", "Track.Pitch(15)", 1);
    assert_eq!(document.render_root(), expected);
    assert_ne!(document.render_root(), source);

    let curve = match &document.index().commands[0].kind {
        RouteCommandKind::Curve(curve) => curve,
        _ => panic!("patched command remains a curve"),
    };
    assert_eq!(curve.radius, CurveRadius(800.0));
    assert_eq!(curve.cant, CantMm(75.0));
    let pitch = match &document.index().commands[1].kind {
        RouteCommandKind::Pitch(pitch) => pitch,
        _ => panic!("patched command remains pitch"),
    };
    assert_eq!(pitch.permille, PitchPermille(15.0));

    let file = require(document.file(document.root_id()), "root file should exist")?;
    let rendered = file.render();
    assert_eq!(rendered, expected);
    for (_, _, expression) in file.iter_exprs() {
        let span = expression.span();
        assert_eq!(span.file, file.id());
        assert_eq!(&rendered[span.start..span.end], expression.raw());
    }
    Ok(())
}

#[test]
fn typed_setters_patch_every_supported_entity_field() -> TestResult {
    let source = concat!(
        "With Track\r\n",
        "0, .Curve(1000; 0)\r\n",
        "1, .Pitch(6)\r\n",
        "2, .Height(1.25)\r\n",
        "3, .RailStart(1; -2; 0; 4)\r\n",
        "10, .FreeObj(1; 7; 1; 2; 3; 4; 5)\r\n",
        "20, .Beacon(5; -1; 0; 10)\r\n",
        "30, .SigF(3; 0; -2; 4; 15; 0; 0)\r\n",
    );
    let mut document = RouteDocument::from_text("entities.csv", source)?;
    let index = document.index();
    let curve_node = match &index.commands[0].kind {
        RouteCommandKind::Curve(command) => command.origin.node,
        _ => panic!("curve expected"),
    };
    let pitch_node = match &index.commands[1].kind {
        RouteCommandKind::Pitch(command) => command.origin.node,
        _ => panic!("pitch expected"),
    };
    let height_node = match &index.commands[2].kind {
        RouteCommandKind::Height(command) => command.origin.node,
        _ => panic!("height expected"),
    };
    let rail_node = match &index.commands[3].kind {
        RouteCommandKind::Rail(command) => command.origin.node,
        _ => panic!("rail expected"),
    };
    let free_node = require(index.free_objects.first(), "free object expected")?
        .origin
        .node;
    let beacon_node = require(index.beacons.first(), "beacon expected")?
        .origin
        .node;
    let sigf_node = require(index.sigfs.first(), "sigf expected")?.origin.node;

    document.set_curve_radius(curve_node, CurveRadius(750.0))?;
    document.set_curve_cant(curve_node, CantMm(45.0))?;
    document.set_pitch(pitch_node, PitchPermille(8.0))?;
    document.set_height(height_node, Meters(2.5))?;
    document.set_rail_offset(rail_node, Meters(-2.75), Meters(0.25))?;

    document.set_free_obj_rail(free_node, RailIndex(1))?;
    document.set_free_obj_structure(free_node, StructureId(9))?;
    document.set_entity_pose(
        free_node,
        Pose6 {
            x: Meters(1.5),
            y: Meters(2.5),
            yaw: bve_core::AngleDegrees(35.0),
            pitch: bve_core::AngleDegrees(-4.0),
            roll: bve_core::AngleDegrees(12.0),
        },
    )?;

    document.set_beacon_type(beacon_node, BeaconType(-3))?;
    document.set_beacon_structure(beacon_node, StructureId(2))?;
    document.set_beacon_section(beacon_node, SectionOffset(1))?;
    document.set_beacon_payload(beacon_node, BeaconPayload(i32::MIN))?;
    document.set_entity_pose(
        beacon_node,
        Pose6 {
            x: Meters(1.0),
            y: Meters(0.5),
            yaw: bve_core::AngleDegrees(10.0),
            pitch: bve_core::AngleDegrees(0.0),
            roll: bve_core::AngleDegrees(0.0),
        },
    )?;

    document.set_sigf_signal_and_section(sigf_node, SignalIndex(6), SectionOffset(1))?;
    document.set_entity_pose(
        sigf_node,
        Pose6 {
            x: Meters(-1.0),
            y: Meters(3.0),
            yaw: bve_core::AngleDegrees(45.0),
            pitch: bve_core::AngleDegrees(1.0),
            roll: bve_core::AngleDegrees(2.0),
        },
    )?;

    let expected = concat!(
        "With Track\r\n",
        "0, .Curve(750; 45)\r\n",
        "1, .Pitch(8)\r\n",
        "2, .Height(2.5)\r\n",
        "3, .RailStart(1; -2.75; 0.25; 4)\r\n",
        "10, .FreeObj(1; 9; 1.5; 2.5; 35; -4; 12)\r\n",
        "20, .Beacon(-3; 2; 1; -2147483648; 1; 0.5; 10; 0; 0)\r\n",
        "30, .SigF(6; 1; -1; 3; 45; 1; 2)\r\n",
    );
    assert_eq!(document.render_root(), expected);

    let index = document.index();
    let curve = match &index.commands[0].kind {
        RouteCommandKind::Curve(curve) => curve,
        _ => panic!("curve expected"),
    };
    assert_eq!(curve.radius, CurveRadius(750.0));
    assert_eq!(curve.cant, CantMm(45.0));
    let pitch = match &index.commands[1].kind {
        RouteCommandKind::Pitch(pitch) => pitch,
        _ => panic!("pitch expected"),
    };
    assert_eq!(pitch.permille, PitchPermille(8.0));
    let height = match &index.commands[2].kind {
        RouteCommandKind::Height(height) => height,
        _ => panic!("height expected"),
    };
    assert_eq!(height.height, Meters(2.5));
    let rail = require(index.rails.first(), "rail expected")?;
    assert_eq!(rail.x, Meters(-2.75));
    assert_eq!(rail.y, Meters(0.25));
    let free = require(index.free_objects.first(), "free object expected")?;
    assert_eq!(free.structure, StructureId(9));
    assert_eq!(free.pose.x, Meters(1.5));
    assert_eq!(free.pose.yaw, bve_core::AngleDegrees(35.0));
    let beacon = require(index.beacons.first(), "beacon expected")?;
    assert_eq!(beacon.beacon_type, BeaconType(-3));
    assert_eq!(beacon.structure, StructureId(2));
    assert_eq!(beacon.section_offset, SectionOffset(1));
    assert_eq!(beacon.payload, BeaconPayload(i32::MIN));
    assert_eq!(beacon.pose.x, Meters(1.0));
    assert_eq!(beacon.pose.y, Meters(0.5));
    assert_eq!(beacon.pose.yaw, bve_core::AngleDegrees(10.0));
    let sigf = require(index.sigfs.first(), "sigf expected")?;
    assert_eq!(sigf.signal_index, SignalIndex(6));
    assert_eq!(sigf.section_offset, SectionOffset(1));
    assert_eq!(sigf.pose.x, Meters(-1.0));
    assert_eq!(sigf.pose.roll, bve_core::AngleDegrees(2.0));

    assert!(document.set_pitch(curve_node, PitchPermille(2.0)).is_err());
    assert!(matches!(
        document.set_beacon_structure(beacon_node, StructureId(-2)),
        Err(CoreError::Syntax { .. })
    ));
    assert!(matches!(
        document.set_argument(beacon_node, 4, "1,2"),
        Err(CoreError::Syntax { .. })
    ));
    assert!(matches!(
        document.set_argument(bve_core::CstNodeId(9_999_999), 0, "1"),
        Err(CoreError::UnknownNode(_))
    ));
    Ok(())
}

#[test]
fn includes_resolve_nested_offsets_and_edits_stay_in_their_own_file() -> TestResult {
    let temp = TempDir::new("includes")?;
    let root_source = "; root\r\nWith Track\r\n$Include(sub/one.inc)\r\n$Include(sub/two.inc:1000)\r\n200, .Beacon(2; -1; 0; 7)\r\n";
    let one_source = "0, .Section(0; 2; 4)\r\n$Include(nested.inc:100)\r\n";
    let nested_source = "10, .SigF(3; 0; -3; 1)\r\n";
    let two_source = "0, .Curve(500; 80)\r\n";
    temp.write("sub/one.inc", one_source)?;
    temp.write("sub/nested.inc", nested_source)?;
    temp.write("sub/two.inc", two_source)?;
    let root_path = temp.write("root.csv", root_source)?;

    let mut document = RouteDocument::load(&root_path)?;
    assert_eq!(document.render_root(), root_source);
    assert_eq!(document.files().count(), 4);
    let index = document.index();
    assert_eq!(index.sections.len(), 1);
    assert_eq!(index.sections[0].track_pos, TrackPos(0.0));
    assert_eq!(index.sections[0].block_index, SectionIndex(0));
    assert_eq!(index.sigfs.len(), 1);
    assert_eq!(index.sigfs[0].track_pos, TrackPos(110.0));
    assert_eq!(index.beacons.len(), 1);
    assert_eq!(index.beacons[0].track_pos, TrackPos(200.0));
    assert_eq!(index.commands.len(), 4);
    let curve_node = match &index.commands[3].kind {
        RouteCommandKind::Curve(curve) => {
            assert_eq!(curve.track_pos, TrackPos(1000.0));
            curve.origin.node
        }
        _ => panic!("included curve should be last after sorting"),
    };
    let curve_file = index.commands[3].origin.span.file;
    assert_ne!(curve_file, document.root_id());

    document.set_curve_radius(curve_node, CurveRadius(700.0))?;
    assert_eq!(document.render_root(), root_source);
    let curve_file_after = require(document.file(curve_file), "curve file should exist")?;
    assert_eq!(curve_file_after.render(), "0, .Curve(700; 80)\r\n");
    assert_eq!(
        require(document.file(document.root_id()), "root should exist")?.render(),
        root_source
    );
    let curve = match &document.index().commands[3].kind {
        RouteCommandKind::Curve(curve) => curve,
        _ => panic!("curve expected"),
    };
    assert_eq!(curve.track_pos, TrackPos(1000.0));
    assert_eq!(curve.radius, CurveRadius(700.0));

    document.save_all()?;
    assert_eq!(std::fs::read_to_string(&root_path)?, root_source);
    assert_eq!(
        std::fs::read_to_string(temp.path().join("sub/two.inc"))?,
        "0, .Curve(700; 80)\r\n"
    );
    assert_eq!(
        std::fs::read_to_string(temp.path().join("sub/one.inc"))?,
        one_source
    );
    assert_eq!(
        std::fs::read_to_string(temp.path().join("sub/nested.inc"))?,
        nested_source
    );
    Ok(())
}

#[test]
fn weighted_include_validates_all_candidates_and_selects_deterministically() -> TestResult {
    let temp = TempDir::new("include-choice")?;
    let root_source = "$Include(sub/a.inc; 0.2; sub/b.inc; 0.8)\r\n;$Include(missing.inc)\r\n";
    temp.write("sub/a.inc", "0, Track.Section(0; 1)\r\n")?;
    temp.write("sub/b.inc", "0, Track.Section(5; 6)\r\n")?;
    let root_path = temp.write("root.csv", root_source)?;
    let document = RouteDocument::load(&root_path)?;
    assert_eq!(document.render_root(), root_source);
    assert_eq!(document.files().count(), 2);
    assert_eq!(document.index().sections.len(), 1);
    assert_eq!(document.index().sections[0].aspects.len(), 2);
    let selected = document.index().sections[0]
        .aspects
        .iter()
        .map(|aspect| aspect.0)
        .collect::<Vec<_>>();
    assert!(
        selected == vec![0, 1] || selected == vec![5, 6],
        "unexpected weighted branch: {selected:?}"
    );
    let again = RouteDocument::load(&root_path)?;
    assert_eq!(document.index(), again.index());

    let bad_weight = temp.write("bad-weight.csv", "$Include(a.inc; 0; b.inc; 1)\r\n")?;
    let error = match RouteDocument::load_strict(&bad_weight) {
        Ok(_) => panic!("zero include weight must fail"),
        Err(error) => error,
    };
    assert!(matches!(error, CoreError::InvalidInclude { line: 1, .. }));
    assert!(error.to_string().contains("weights"));

    let missing_alternative =
        temp.write("missing-alt.csv", "$Include(a.inc; 1; missing.inc; 1)\r\n")?;
    let error = match RouteDocument::load_strict(&missing_alternative) {
        Ok(_) => panic!("every weighted candidate must be validated"),
        Err(error) => error,
    };
    assert!(matches!(error, CoreError::IncludeIo { line: 1, .. }));
    Ok(())
}

#[test]
fn include_cycle_and_missing_include_report_the_include_location() -> TestResult {
    let temp = TempDir::new("include-errors")?;
    let root_source = "With Track\r\n$Include(a.inc)\r\n";
    let a_source = "0, Track.Section(0)\r\n$Include(root.csv)\r\n";
    temp.write("a.inc", a_source)?;
    let root_path = temp.write("root.csv", root_source)?;
    let error = match RouteDocument::load_strict(&root_path) {
        Ok(_) => panic!("cycle must fail"),
        Err(error) => error,
    };
    match &error {
        CoreError::IncludeCycle { line, chain, .. } => {
            assert_eq!(*line, 2);
            assert!(chain.contains("a.inc"));
            assert!(chain.contains("root.csv"));
        }
        other => panic!("expected IncludeCycle, got {other:?}"),
    }
    assert_eq!(error.line(), Some(2));
    assert!(require(error.path(), "cycle error should carry a path")?.ends_with("a.inc"));

    temp.write("missing-root.csv", "$Include(not-there.inc)\r\n")?;
    let missing_error = match RouteDocument::load_strict(temp.path().join("missing-root.csv")) {
        Ok(_) => panic!("missing include must fail"),
        Err(error) => error,
    };
    match &missing_error {
        CoreError::IncludeIo {
            line, include_path, ..
        } => {
            assert_eq!(*line, 1);
            assert!(include_path.ends_with("not-there.inc"));
        }
        other => panic!("expected IncludeIo, got {other:?}"),
    }
    Ok(())
}

#[test]
fn invalid_numbers_report_the_included_path_and_line() -> TestResult {
    let temp = TempDir::new("bad-number")?;
    temp.write("bad.inc", "; comment\r\n35, Track.Pitch(oops)\r\n")?;
    let root_path = temp.write("root.csv", "$Include(bad.inc)\r\n")?;
    let error = match RouteDocument::load_strict(&root_path) {
        Ok(_) => panic!("invalid pitch should fail"),
        Err(error) => error,
    };
    match &error {
        CoreError::Syntax {
            path,
            line,
            message,
        } => {
            assert_eq!(*line, 2);
            assert!(path.ends_with("bad.inc"), "unexpected path {path:?}");
            assert!(message.contains("ValueInPermille"), "{message}");
            assert!(message.contains("oops"), "{message}");
        }
        other => panic!("expected Syntax, got {other:?}"),
    }
    let rendered = error.to_string();
    assert!(rendered.contains(":2:"), "{rendered}");
    Ok(())
}

#[test]
fn preprocessor_conditionals_substitutions_rnd_and_chr_are_lossless() -> TestResult {
    let source = concat!(
        "$Sub(0) = 1\r\n",
        "With Track\r\n",
        "$If($Sub(0))\r\n",
        "0, .Section(0; 2)\r\n",
        "$Else()\r\n",
        "50, .Section(3; 4)\r\n",
        "$EndIf()\r\n",
        "$If(0)\r\n",
        "25, .Pitch(20)\r\n",
        "$ElseIf(1)\r\n",
        "25, .Pitch(5)\r\n",
        "$Else()\r\n",
        "25, .Pitch(9)\r\n",
        "$EndIf()\r\n",
        "$Sub(10) = 600\r\n",
        "$Sub(11) = $Rnd(40; 60)\r\n",
        "60, Track.Curve($Sub(10); $Sub(11))\r\n",
        "100, $If(1), Track.FreeObj(0; 1; 1; 2; 3; 4; 5), $Else(), Track.FreeObj(0; 2), $EndIf()\r\n",
        "110, $Chr(84)rack.Pitch(7)\r\n",
    );
    let document = RouteDocument::from_text("preprocessor.csv", source)?;
    assert_eq!(document.render_root(), source);
    let index = document.index();
    assert_eq!(index.sections.len(), 1);
    assert_eq!(
        index.sections[0]
            .aspects
            .iter()
            .map(|a| a.0)
            .collect::<Vec<_>>(),
        vec![0, 2]
    );
    assert_eq!(index.alignment.pitches.len(), 2);
    let pitch_at_25 = index
        .commands
        .iter()
        .find_map(|command| match &command.kind {
            RouteCommandKind::Pitch(pitch) if pitch.track_pos == TrackPos(25.0) => Some(pitch),
            _ => None,
        });
    assert_eq!(
        require(pitch_at_25, "pitch at 25 should exist")?.permille,
        PitchPermille(5.0)
    );
    let curve = index
        .commands
        .iter()
        .find_map(|command| match &command.kind {
            RouteCommandKind::Curve(curve) => Some(curve),
            _ => None,
        });
    let curve = require(curve, "curve should exist")?;
    assert_eq!(curve.radius, CurveRadius(600.0));
    assert!(
        (40.0..=60.0).contains(&curve.cant.0),
        "rnd cant {}",
        curve.cant.0
    );
    assert_eq!(index.free_objects.len(), 1);
    assert_eq!(index.free_objects[0].structure, StructureId(1));
    assert_eq!(index.free_objects[0].pose.x, Meters(1.0));
    assert_eq!(index.free_objects[0].pose.y, Meters(2.0));
    let pitch_at_110 = index
        .commands
        .iter()
        .find_map(|command| match &command.kind {
            RouteCommandKind::Pitch(pitch) if pitch.track_pos == TrackPos(110.0) => Some(pitch),
            _ => None,
        });
    assert_eq!(
        require(pitch_at_110, "pitch at 110 should exist")?.permille,
        PitchPermille(7.0)
    );

    let again = RouteDocument::from_text("preprocessor.csv", source)?;
    assert_eq!(document.index(), again.index());
    Ok(())
}

#[test]
fn malformed_conditions_and_unclosed_if_are_diagnosed() -> TestResult {
    let unmatched = match RouteDocument::from_text_strict("unmatched.csv", "$Else()\r\n") {
        Ok(_) => panic!("$Else without $If must fail"),
        Err(error) => error,
    };
    assert_eq!(unmatched.line(), Some(1));
    let unclosed =
        match RouteDocument::from_text_strict("unclosed.csv", "$If(1)\r\n0, Track.Pitch(1)\r\n") {
            Ok(_) => panic!("unclosed $If must fail"),
            Err(error) => error,
        };
    assert!(unclosed.to_string().contains("$EndIf"), "{unclosed}");
    Ok(())
}

#[test]
fn relocation_normalises_with_commands_and_inserts_in_sorted_root_blocks() -> TestResult {
    let source = "\u{feff}With Track\r\n0, .Curve(600; 50), .Pitch(10)\r\n100, .Pitch(20)\r\n200, Track.FreeObj(0; 3; 1; 2; 0; 0; 0)\r\n";
    let mut document = RouteDocument::from_text("relocate.csv", source)?;
    let curve_node = match &document.index().commands[0].kind {
        RouteCommandKind::Curve(curve) => curve.origin.node,
        _ => panic!("curve expected"),
    };
    let inserted = document.relocate_command(curve_node, TrackPos(150.0))?;
    assert_eq!(inserted.len(), 2);
    let expected_150 = concat!(
        "\u{feff}With Track\r\n",
        "0, .Pitch(10)\r\n",
        "100, .Pitch(20)\r\n",
        "150, Track.Curve(600; 50)\r\n",
        "200, Track.FreeObj(0; 3; 1; 2; 0; 0; 0)\r\n",
    );
    assert_eq!(document.render_root(), expected_150);
    let positions = document
        .index()
        .commands
        .iter()
        .map(|command| command.track_pos.0)
        .collect::<Vec<_>>();
    assert_eq!(positions, vec![0.0, 100.0, 150.0, 200.0]);
    let curve_node_150 = match &document.index().commands[2].kind {
        RouteCommandKind::Curve(curve) => {
            assert_eq!(curve.track_pos, TrackPos(150.0));
            curve.origin.node
        }
        _ => panic!("relocated curve expected"),
    };
    assert!(!document
        .index()
        .commands
        .iter()
        .any(|command| command.origin.node == curve_node));

    document.set_track_pos(curve_node_150, TrackPos(50.0))?;
    let expected_50 = concat!(
        "\u{feff}With Track\r\n",
        "0, .Pitch(10)\r\n",
        "50, Track.Curve(600; 50)\r\n",
        "100, .Pitch(20)\r\n",
        "200, Track.FreeObj(0; 3; 1; 2; 0; 0; 0)\r\n",
    );
    assert_eq!(document.render_root(), expected_50);

    let new_ids = document.insert_track_command(TrackPos(120.0), "Track.Section(0; 2; 4)")?;
    assert_eq!(new_ids.len(), 2);
    let expected_section = concat!(
        "\u{feff}With Track\r\n",
        "0, .Pitch(10)\r\n",
        "50, Track.Curve(600; 50)\r\n",
        "100, .Pitch(20)\r\n",
        "120, Track.Section(0; 2; 4)\r\n",
        "200, Track.FreeObj(0; 3; 1; 2; 0; 0; 0)\r\n",
    );
    assert_eq!(document.render_root(), expected_section);
    assert_eq!(document.index().sections.len(), 1);
    assert_eq!(document.index().sections[0].track_pos, TrackPos(120.0));
    assert_eq!(document.index().sections[0].origin.node, new_ids[1]);
    let positions = document
        .index()
        .commands
        .iter()
        .map(|command| command.track_pos.0)
        .collect::<Vec<_>>();
    assert_eq!(positions, vec![0.0, 50.0, 100.0, 120.0, 200.0]);
    Ok(())
}

#[test]
fn relocating_from_an_include_moves_a_self_contained_line_to_root() -> TestResult {
    let temp = TempDir::new("relocate-include")?;
    let root_source = "With Track\r\n$Include(inc.inc)\r\n300, Track.Pitch(30)\r\n";
    let include_source = "10, .Pitch(5)\r\n20, .Curve(400; 10)\r\n";
    temp.write("inc.inc", include_source)?;
    let root_path = temp.write("root.csv", root_source)?;
    let mut document = RouteDocument::load(&root_path)?;
    let pitch_node = document
        .index()
        .commands
        .iter()
        .find_map(|command| match &command.kind {
            RouteCommandKind::Pitch(pitch) if pitch.track_pos == TrackPos(10.0) => {
                Some(pitch.origin.node)
            }
            _ => None,
        });
    let pitch_node = require(pitch_node, "included pitch should exist")?;
    document.relocate_command(pitch_node, TrackPos(150.0))?;
    let expected_root = concat!(
        "With Track\r\n",
        "$Include(inc.inc)\r\n",
        "150, Track.Pitch(5)\r\n",
        "300, Track.Pitch(30)\r\n",
    );
    assert_eq!(document.render_root(), expected_root);
    assert_eq!(
        std::fs::read_to_string(temp.path().join("inc.inc"))?,
        include_source
    );
    assert_eq!(
        require(document.file(document.root_id()), "root exists")?.render(),
        expected_root
    );
    let positions = document
        .index()
        .commands
        .iter()
        .map(|command| command.track_pos.0)
        .collect::<Vec<_>>();
    assert_eq!(positions, vec![20.0, 150.0, 300.0]);
    let relocated = &document.index().commands[1];
    assert_eq!(relocated.origin.span.file, document.root_id());
    assert!(matches!(
        &relocated.kind,
        RouteCommandKind::Pitch(pitch) if pitch.permille == PitchPermille(5.0)
    ));
    Ok(())
}

#[test]
fn source_order_ties_and_final_newline_append_are_lossless() -> TestResult {
    let source = "With Track\r\n100, .Pitch(20)\r\n0, .Curve(600; 0)\r\n100, .Curve(300; 50)";
    let mut document = RouteDocument::from_text("ties.csv", source)?;
    assert_eq!(document.render_root(), source);
    let index = document.index();
    let order = index
        .commands
        .iter()
        .map(|command| (command.track_pos.0, command.kind.canonical_name()))
        .collect::<Vec<_>>();
    assert_eq!(
        order,
        vec![
            (0.0, "Track.Curve"),
            (100.0, "Track.Pitch"),
            (100.0, "Track.Curve")
        ]
    );
    assert_eq!(index.alignment.curves.len(), 2);
    assert_eq!(index.alignment.curves[1].radius, CurveRadius(300.0));
    assert_eq!(index.alignment.pitches[0].permille, PitchPermille(20.0));

    document.insert_track_command(TrackPos(200.0), "Track.Pitch(3)")?;
    let expected = concat!(
        "With Track\r\n",
        "100, .Pitch(20)\r\n",
        "0, .Curve(600; 0)\r\n",
        "100, .Curve(300; 50)\r\n",
        "200, Track.Pitch(3)",
    );
    assert_eq!(document.render_root(), expected);
    Ok(())
}

#[test]
fn missing_optional_arguments_are_appended_in_the_authored_call_style() -> TestResult {
    let source = "0, Track.Curve 600\r\nTrack.FreeObj 0; 2\r\n";
    let mut document = RouteDocument::from_text("missing-args.csv", source)?;
    let index = document.index();
    let curve_node = match &index.commands[0].kind {
        RouteCommandKind::Curve(curve) => curve.origin.node,
        _ => panic!("curve expected"),
    };
    let free_node = require(index.free_objects.first(), "free object expected")?
        .origin
        .node;
    assert_eq!(index.alignment.curves[0].cant.0, 0.0);
    assert_eq!(index.free_objects[0].pose, Pose6::default());

    document.set_curve_cant(curve_node, CantMm(75.0))?;
    document.set_entity_pose(
        free_node,
        Pose6 {
            x: Meters(1.0),
            y: Meters(2.0),
            yaw: bve_core::AngleDegrees(3.0),
            pitch: bve_core::AngleDegrees(4.0),
            roll: bve_core::AngleDegrees(5.0),
        },
    )?;
    assert_eq!(
        document.render_root(),
        "0, Track.Curve 600; 75\r\nTrack.FreeObj 0; 2; 1; 2; 3; 4; 5\r\n"
    );
    assert_eq!(document.index().free_objects[0].structure, StructureId(2));
    assert_eq!(document.index().free_objects[0].pose.yaw.0, 3.0);
    assert_eq!(document.index().free_objects[0].pose.roll.0, 5.0);
    Ok(())
}

#[test]
fn shared_include_expansions_patch_together_and_reject_ambiguous_relocation() -> TestResult {
    let temp = TempDir::new("shared-include")?;
    let root_source = "$Include(shared.inc:0)\r\n$Include(shared.inc:100)\r\n";
    let shared_source = "0, Track.Section(0; 2)\r\n";
    temp.write("shared.inc", shared_source)?;
    let root_path = temp.write("root.csv", root_source)?;
    let mut document = RouteDocument::load(&root_path)?;
    let index = document.index();
    assert_eq!(index.sections.len(), 2);
    assert_eq!(index.sections[0].track_pos, TrackPos(0.0));
    assert_eq!(index.sections[1].track_pos, TrackPos(100.0));
    assert_eq!(index.sections[0].origin.node, index.sections[1].origin.node);
    let node = index.sections[0].origin.node;
    document.set_argument(node, 1, "6")?;
    assert_eq!(document.index().sections.len(), 2);
    assert_eq!(document.index().sections[0].aspects[1].0, 6);
    assert_eq!(document.index().sections[1].aspects[1].0, 6);
    assert_eq!(
        require(
            document.file(document.index().sections[0].origin.span.file),
            "shared include file",
        )?
        .render(),
        "0, Track.Section(0; 6)\r\n"
    );
    let error = match document.relocate_command(node, TrackPos(50.0)) {
        Ok(_) => panic!("ambiguous source-node relocation must be rejected"),
        Err(error) => error,
    };
    assert!(matches!(error, CoreError::Syntax { .. }));
    assert!(error.to_string().contains("expanded multiple times"));
    assert_eq!(document.index().sections[0].track_pos, TrackPos(0.0));
    Ok(())
}

#[test]
fn arguments_containing_nested_rnd_semicolons_are_patched_losslessly() -> TestResult {
    let source = concat!(
        "0, Track.Curve(600; $Rnd(40; 60))\r\n",
        "10, Track.Curve 600; $Rnd(10; 20)\r\n",
    );
    let mut document = RouteDocument::from_text("nested-rnd.csv", source)?;
    let first_node = match &document.index().commands[0].kind {
        RouteCommandKind::Curve(curve) => curve.origin.node,
        _ => panic!("first curve expected"),
    };
    let second_node = match &document.index().commands[1].kind {
        RouteCommandKind::Curve(curve) => curve.origin.node,
        _ => panic!("second curve expected"),
    };
    let first_cant = match &document.index().commands[0].kind {
        RouteCommandKind::Curve(curve) => curve.cant.0,
        _ => panic!("first curve expected"),
    };
    let second_cant = match &document.index().commands[1].kind {
        RouteCommandKind::Curve(curve) => curve.cant.0,
        _ => panic!("second curve expected"),
    };
    assert!((40.0..=60.0).contains(&first_cant));
    assert!((10.0..=20.0).contains(&second_cant));

    document.set_curve_cant(first_node, CantMm(75.0))?;
    let after_first = source.replacen("$Rnd(40; 60)", "75", 1);
    assert_eq!(document.render_root(), after_first);
    document.set_curve_cant(second_node, CantMm(25.0))?;
    let after_second = after_first.replacen("$Rnd(10; 20)", "25", 1);
    assert_eq!(document.render_root(), after_second);
    let index = document.index();
    assert_eq!(index.alignment.curves.len(), 2);
    assert_eq!(index.alignment.curves[0].cant.0, 75.0);
    assert_eq!(index.alignment.curves[1].cant.0, 25.0);
    assert_eq!(index.commands.len(), 2);
    Ok(())
}

#[test]
fn failed_patches_insertions_and_relocations_leave_the_document_unchanged() -> TestResult {
    let source = "0, Track.Pitch(5)\r\n";
    let mut document = RouteDocument::from_text("atomic.csv", source)?;
    let node = match &document.index().commands[0].kind {
        RouteCommandKind::Pitch(pitch) => pitch.origin.node,
        _ => panic!("pitch expected"),
    };
    let original_index = document.index().clone();
    assert!(document.set_argument(node, 0, "oops").is_err());
    assert_eq!(document.render_root(), source);
    assert_eq!(document.index(), &original_index);
    assert!(matches!(
        document.set_pitch(node, PitchPermille(f64::NAN)),
        Err(CoreError::Syntax { .. })
    ));
    assert_eq!(document.render_root(), source);
    assert_eq!(document.index(), &original_index);
    assert!(matches!(
        document.relocate_command(node, TrackPos(f64::NAN)),
        Err(CoreError::Syntax { .. })
    ));
    assert_eq!(document.render_root(), source);
    assert_eq!(document.index(), &original_index);
    assert!(document
        .insert_track_command(TrackPos(10.0), "Track.NotARealCommand(1)")
        .is_err());
    assert_eq!(document.render_root(), source);
    assert_eq!(document.index(), &original_index);
    assert!(document
        .insert_track_command(TrackPos(10.0), "not even a command")
        .is_err());
    assert_eq!(document.render_root(), source);
    assert_eq!(document.index(), &original_index);
    assert!(document
        .insert_track_command(TrackPos(10.0), "Track.Pitch(1), Track.Bogus(2)")
        .is_err());
    assert_eq!(document.render_root(), source);
    assert_eq!(document.index(), &original_index);
    Ok(())
}

#[test]
fn rail_type_change_cannot_be_patched_as_a_lateral_offset() -> TestResult {
    let source = concat!(
        "With Track\r\n",
        "0, .RailStart(1; 2; 0; 4)\r\n",
        "50, .RailType(1; 9)\r\n",
    );
    let mut document = RouteDocument::from_text("rail-type.csv", source)?;
    let type_node = document
        .index()
        .rails
        .iter()
        .find(|rail| rail.action == bve_core::RailAction::TypeChange);
    let type_node = require(type_node, "rail type command expected")?
        .origin
        .node;
    let error = match document.set_rail_offset(type_node, Meters(2.0), Meters(1.0)) {
        Ok(_) => panic!("RailType has no X/Y arguments to patch"),
        Err(error) => error,
    };
    assert!(matches!(error, CoreError::WrongCommandKind { .. }));
    assert_eq!(document.render_root(), source);
    assert_eq!(document.index().rails.len(), 2);

    let end_source = concat!(
        "0, Track.RailStart(1; 2; 0; 4)\r\n",
        "50, Track.RailEnd(1)\r\n",
    );
    let mut end_document = RouteDocument::from_text("rail-end.csv", end_source)?;
    let end_node = end_document
        .index()
        .rails
        .iter()
        .find(|rail| rail.action == bve_core::RailAction::End);
    let end_node = require(end_node, "rail end expected")?.origin.node;
    end_document.set_rail_offset(end_node, Meters(3.0), Meters(0.5))?;
    assert_eq!(
        end_document.render_root(),
        concat!(
            "0, Track.RailStart(1; 2; 0; 4)\r\n",
            "50, Track.RailEnd(1; 3; 0.5)\r\n",
        )
    );
    let end = require(end_document.index().rails.last(), "rail end after patch")?;
    assert_eq!((end.x, end.y), (Meters(3.0), Meters(0.5)));
    Ok(())
}

#[test]
fn commas_inside_parentheses_stay_in_one_expression_and_one_include_path() -> TestResult {
    let temp = TempDir::new("paren-commas")?;
    let root_source = concat!(
        "With Track\r\n",
        "$Include(sub/route,part.inc)\r\n",
        "50, .Sta Station (A,B); 10:00; 10:01\r\n",
    );
    let section_source = "0, Track.Section(0; 2)\r\n";
    temp.write("sub/route,part.inc", section_source)?;
    let root_path = temp.write("root.csv", root_source)?;
    let document = RouteDocument::load(&root_path)?;
    assert_eq!(document.render_root(), root_source);
    assert_eq!(document.files().count(), 2);
    assert_eq!(document.index().sections.len(), 1);
    assert_eq!(document.index().stations.len(), 1);
    assert_eq!(document.index().stations[0].name, "Station (A,B)");
    assert_eq!(document.index().stations[0].track_pos, TrackPos(50.0));
    let root = require(document.file(document.root_id()), "root file")?;
    assert_eq!(root.line_count(), 3);
    assert_eq!(require(root.line(1), "include line")?.exprs().len(), 1);
    assert_eq!(
        require(root.line(1), "include line")?.exprs()[0]
            .raw()
            .trim(),
        "$Include(sub/route,part.inc)"
    );
    assert_eq!(require(root.line(2), "station line")?.exprs().len(), 2);
    Ok(())
}

#[test]
fn standard_sta_applies_openbve_defaults_clamps_and_validation() -> TestResult {
    let source = concat!(
        "With Track\r\n",
        "0, Track.Sta Minimal\r\n",
        "10, Track.Sta Clamped;;;0;;0;ATS;;3;0\r\n",
    );
    let document = RouteDocument::from_text("sta-defaults.csv", source)?;
    let stations = &document.index().stations;
    assert_eq!(stations.len(), 2);
    assert_eq!(stations[0].name, "Minimal");
    assert_eq!(stations[0].doors, "B");
    assert_eq!(
        require(stations[0].stop_duration, "default duration")?.0,
        15.0
    );
    assert_eq!(
        require(stations[0].passenger_ratio, "default ratio")?.0,
        100.0
    );
    assert_eq!(stations[1].name, "Clamped");
    assert_eq!(stations[1].doors, "B");
    assert_eq!(
        require(stations[1].stop_duration, "clamped duration")?.0,
        5.0
    );
    assert_eq!(
        require(stations[1].passenger_ratio, "explicit ratio")?.0,
        0.0
    );

    let negative_duration = RouteDocument::from_text_strict(
        "sta-bad-duration.csv",
        "0, Track.Sta Bad; 10:00; 10:01; 0; B; 0; ATS; ; -2\r\n",
    );
    assert!(matches!(
        negative_duration,
        Err(CoreError::Syntax { line: 1, .. })
    ));
    let negative_ratio = RouteDocument::from_text_strict(
        "sta-bad-ratio.csv",
        "0, Track.Sta Bad; 10:00; 10:01; 0; B; 0; ATS; ; 15; -1\r\n",
    );
    assert!(matches!(
        negative_ratio,
        Err(CoreError::Syntax { line: 1, .. })
    ));
    let negative_rail_structure =
        RouteDocument::from_text_strict("rail-bad.csv", "0, Track.RailStart(1; 2; 0; -1)\r\n");
    assert!(matches!(
        negative_rail_structure,
        Err(CoreError::Syntax { line: 1, .. })
    ));
    Ok(())
}

#[test]
fn nonfinite_and_malformed_position_expressions_are_diagnosed() -> TestResult {
    for source in [
        "1e309, Track.Pitch(0)\r\n",
        "NaN, Track.Pitch(0)\r\n",
        "1:bad, Track.Pitch(0)\r\n",
        ":30, Track.Pitch(0)\r\n",
        "abc:30, Track.Pitch(0)\r\n",
    ] {
        let error = match RouteDocument::from_text_strict("bad-position.csv", source) {
            Ok(_) => panic!("invalid position must fail: {source:?}"),
            Err(error) => error,
        };
        assert!(matches!(error, CoreError::Syntax { line: 1, .. }));
    }
    Ok(())
}
