//! Regression cases for real CSVs. The optional sweep only reads user files.
mod support;

use bve_core::{
    BackgroundIndex, FormSide, IntegrationOptions, Meters, RailIndex, RouteDocument, SignalAspect,
    StructureId, StructureKind, TrackPos,
};
use std::{fs, path::PathBuf};
use support::{require, TempDir, TestResult};

#[test]
fn pole_declarations_and_run_defaults() -> TestResult {
    let doc = RouteDocument::from_text(
        "poles.csv",
        "\
With Structure
.Pole(0) single.csv
.Pole(1;).Load pair.b3d
.Pole(2,3) west.csv
.Pole 4;5 portal.csv
Options.BlockLength 20
With Track
0, .Pole 0; 0; -1; 50
40, .PoleEnd
60, .Pole
80, .Pole ;;;;
100, .PoleEnd ;ignored",
    )?;
    let index = doc.index();
    assert!(index.warnings.is_empty(), "{:?}", index.warnings);
    for (mode, id, name) in [
        (0, 0, "single.csv"),
        (1, 0, "pair.b3d"),
        (2, 3, "west.csv"),
        (4, 5, "portal.csv"),
    ] {
        let entry = require(
            index
                .assets
                .structure(StructureKind::Pole(RailIndex(mode)), StructureId(id)),
            "missing pole",
        )?;
        assert_eq!(entry.declared_path, name);
    }
    assert_eq!(index.poles.len(), 5);
    assert!(index.poles.iter().all(|p| p.rail == RailIndex::PRIMARY));
    let first = require(index.poles[0].spec, "four-argument pole")?;
    assert_eq!(first.structure, StructureId(0));
    assert_eq!(first.interval, Meters(50.));
    assert_eq!(first.location, -1.);
    assert!(index.poles[1].spec.is_none() && index.poles[4].spec.is_none());
    for p in &index.poles[2..4] {
        let spec = require(p.spec, "default pole")?;
        assert_eq!(spec.interval, Meters(20.));
        assert_eq!(spec.location, 0.);
        assert_eq!(spec.additional_rails, RailIndex(0));
        assert_eq!(spec.structure, StructureId(0));
    }
    Ok(())
}

#[test]
fn rail_type_rounds_without_changing_a_single_byte() -> TestResult {
    let dir = TempDir::new("tmldn")?;
    let raw =
        "With Track\r\n27450\t,.rail 2;1;;0.9 ,.rail 3;5.6;;1 ,,,,.Pole 0; 0; -1; 50; 4,,,,\r\n";
    let path = dir.write("TMLDN 20144.csv", raw)?;
    let mut doc = RouteDocument::load(&path)?;
    let index = doc.index();
    assert_eq!(index.rails[0].rail_type, StructureId(1));
    assert_eq!(index.rails[1].x, Meters(5.6));
    assert_eq!(index.warnings.len(), 1);
    let w = &index.warnings[0];
    assert!(w.file.ends_with("TMLDN 20144.csv"));
    assert_eq!(w.line, 2);
    assert!(w.command.eq_ignore_ascii_case("Track.Rail"));
    assert!(w.message.contains("RailType") && w.message.contains("0.9"));
    doc.reindex()?;
    assert_eq!(doc.index().warnings.len(), 1);
    assert_eq!(
        require(doc.file(doc.root_id()), "root")?.render_bytes()?,
        raw.as_bytes()
    );
    assert!(RouteDocument::load_strict(path).is_err());
    Ok(())
}

#[test]
fn numeric_prefixes_ties_whitespace_and_bounds() -> TestResult {
    let doc = RouteDocument::from_text(
        "legacy.csv",
        "With Track
0,.Rail 1.0; — 1.2e1m; .25; 2.5
25,.Rail 1;1 2;;3.5
50,.Rail 1;15;;-8.5
.FreeObj 1;472n
.Beacon 2.5;;; -3.5
.Beacon 0;;;2147483647.1
.Beacon 0;;;1e999
75,.Pitch 1.25e+1permille",
    )?;
    let index = doc.index();
    assert_eq!(index.rails[0].x, Meters(-12.));
    assert_eq!(index.rails[0].rail_type, StructureId(2));
    assert_eq!(index.rails[1].x, Meters(12.));
    assert_eq!(index.rails[1].rail_type, StructureId(4));
    assert_eq!(index.rails[2].x, Meters(15.));
    assert_eq!(index.rails[2].rail_type, StructureId(4));
    assert_eq!(index.free_objects[0].structure, StructureId(472));
    assert_eq!(index.beacons.len(), 1);
    assert_eq!(index.beacons[0].beacon_type.0, 2);
    assert_eq!(index.beacons[0].payload.0, -4);
    assert_eq!(index.alignment.pitches[0].permille.0, 12.5);
    assert!(index
        .warnings
        .iter()
        .any(|w| w.message.contains("2147483647.1")));
    Ok(())
}

#[test]
fn errors_are_local_to_the_expression_and_original_include() -> TestResult {
    let dir = TempDir::new("legacy-includes")?;
    dir.write("Config/part.csv","With Track\n.Rail 4294967296;1;2,.Pitch oops,.FutureThing 5,.Pitch 20\n$If(0)\n.Crack 0;1\n$EndIf()\n25,.Ground,.Crack 0;1\n")?;
    let path=dir.write("Config/main.csv","$Include(Config\\part.csv:100;2;missing.csv;3)\nTrack.Section 0;2;;\nTrack.SigF\n$Include(main.csv)\n150,Track.Pitch 0\n")?;
    let doc = RouteDocument::load(path)?;
    let i = doc.index();
    assert!(i.rails.is_empty());
    assert_eq!(i.alignment.pitches.len(), 2);
    assert_eq!(i.cracks.len(), 1);
    assert_eq!(i.cracks[0].track_pos, TrackPos(125.));
    assert_eq!(i.grounds[0].structure, StructureId(0));
    assert_eq!(i.sections[0].aspects, [SignalAspect(0), SignalAspect(2)]);
    assert_eq!(i.sigfs[0].section_offset.0, 0);
    assert_eq!(
        i.warnings
            .iter()
            .filter(|w| w.file.ends_with("part.csv") && w.line == 2)
            .count(),
        3
    );
    assert!(i.warnings.iter().any(|w| w.command == "Track.FutureThing"));
    assert!(i
        .warnings
        .iter()
        .any(|w| w.command == "$Include" && w.message.contains("missing.csv")));
    assert!(i.warnings.iter().any(|w| w.message.contains("cycle")));
    i.integrate(IntegrationOptions::to(i.extent()))?;
    Ok(())
}

#[test]
fn empty_and_extra_slots_keep_the_model_defaults() -> TestResult {
    let doc = RouteDocument::from_text(
        "defaults.csv",
        "Options.UnitOfLength 1;;
Options.BlockLength
Texture.Background(2).X 4.0;
With Track
0,.RailStart 1;4;;,.RailType,.Wall ;;;ignored,.Dike,.Form 0;R;;3,.Limit,.Stop,.Sta Name;;;
25,.Rail 1;;;,.Beacon,.SigF 2,.Signal,.FreeObj 1;4;;;;;;unused
50,.RailEnd 1,.WallEnd,.DikeEnd,.Pitch,.Height,.Curve",
    )?;
    let i = doc.index();
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(i.environment.repetitions[&BackgroundIndex(2)], 4);
    assert_eq!(i.options.block_length, Meters(25.));
    assert_eq!(i.rails[2].x, Meters(4.));
    assert_eq!(i.forms[0].side, Some(FormSide::Right));
    assert_eq!(i.functional_signals[0].aspects_code, -2);
    assert_eq!(i.sigfs[0].signal_index.0, 2);
    assert_eq!(i.stops[0].backward_tolerance, Meters(5.));
    assert_eq!(i.stations[0].doors, "B");
    assert_eq!(i.free_objects[0].structure, StructureId(4));
    Ok(())
}

/// Set BVE_ROUTE_LIBRARY to the exact Railway/Route directory to include local content.
#[test]
fn read_only_route_library() -> TestResult {
    let Some(root) = std::env::var_os("BVE_ROUTE_LIBRARY") else {
        return Ok(());
    };
    let root = PathBuf::from(root);
    let objects = fs::canonicalize(require(root.parent(), "Railway parent")?.join("Object"))?;
    let mut pending = vec![root];
    let mut count = 0;
    let mut warnings = 0;
    let mut files = 0;
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let ty = entry.file_type()?;
            let path = entry.path();
            if ty.is_dir() {
                pending.push(path);
                continue;
            }
            if !ty.is_file()
                || !path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"))
            {
                continue;
            }
            let doc = RouteDocument::load(&path)?;
            let index = doc.index();
            index.integrate(IntegrationOptions::to(index.extent()))?;
            assert!(
                doc.asset_roots()
                    .object_roots()
                    .iter()
                    .any(|p| fs::canonicalize(p).is_ok_and(|q| q == objects)),
                "{}",
                path.display()
            );
            for file in doc.files() {
                let bytes = file.render_bytes()?;
                assert!(
                    bytes == fs::read(file.path())?,
                    "round-trip mismatch in {}",
                    file.path().display()
                );
                files += 1;
            }
            println!(
                "{}\t{}\t{}\t{}",
                path.display(),
                index.extent().0,
                index.commands.len(),
                index.warnings.len()
            );
            count += 1;
            warnings += index.warnings.len();
        }
    }
    assert!(count > 0);
    println!("{count} CSVs loaded and integrated, {files} byte-exact file checks, {warnings} route warnings");
    Ok(())
}

#[test]
fn isolated_fragment_and_wide_delimiters_preserve_authored_bytes() -> TestResult {
    let raw="25;;DIH,.freeobj 0;1;0;0;31.3；0.68\n.sta Kennedy Town;;;0;2;2\n$If(bad)\n.Pitch 100\n$Else()\n.Pitch 15\n$EndIf()\n";
    let mut doc = RouteDocument::from_text("fragment.csv", raw)?;
    assert_eq!(doc.render_root(), raw);
    let i = doc.index();
    assert_eq!(i.stations.len(), 1);
    assert!(!i.stations[0].forced_red_signal);
    assert_eq!(i.alignment.pitches.len(), 1);
    assert_eq!(i.alignment.pitches[0].permille.0, 15.);
    assert_eq!(i.free_objects[0].track_pos, TrackPos(25.));
    assert_eq!(i.free_objects[0].pose.pitch.0, 0.68);
    let node = i.free_objects[0].origin.node;
    doc.set_argument(node, 5, "0.7")?;
    assert_eq!(doc.render_root(), raw.replace("0.68", "0.7"));
    Ok(())
}

#[test]
fn invalid_options_or_asset_declarations_do_not_hide_later_commands() -> TestResult {
    let doc = RouteDocument::from_text(
        "invalid.csv",
        "Options.BlockLength -1
Structure.Pole(-1) invalid.csv
Structure.Rail(1.0) track.csv
Texture.Background(nope) invalid.png
Cycle.Ground(4) bad
With Track
0,.Pole 4294967296,.Beacon 1
25,.FreeObj 0;3
50,.RailType 0;1",
    )?;
    let i = doc.index();
    assert_eq!(i.warnings.len(), 5, "{:?}", i.warnings);
    assert_eq!(i.assets.entries().len(), 1);
    assert_eq!(i.beacons.len(), 1);
    assert_eq!(i.free_objects.len(), 1);
    assert_eq!(i.extent(), TrackPos(50.));
    i.integrate(IntegrationOptions::to(i.extent()))?;
    Ok(())
}
