//! Announcement authoring shares one validated batch between the UI and MCP.
mod support;

use bve_core::{
    traffic::{announcement_patches, announcement_position, Patch},
    Meters, RouteDocument, SpeedKph, TrackPos,
};
use support::{require, TempDir, TestResult};

#[test]
fn edits_are_lossless_and_moves_preserve_neighbours_and_units() -> TestResult {
    let original = concat!(
        "Options.UnitOfLength 2\r\nOptions.UnitOfSpeed 1.5\r\nWith Track\r\n",
        ";.announce eal(south)\\mlrtrain\\shs.wav\r\n",
        "$If(0)\r\n5,.announce hidden.wav\r\n$EndIf()\r\n",
        "10, .Curve 600, .AnnounceAll( old.wav ; 02.00 ; extra ), ; untouched\r\n",
        "15, .announce tml\\sih.wav\r\n",
        "40, .Sta SHT\r\n",
    );
    let mut doc = RouteDocument::from_text("demo.csv", original)?;
    assert_eq!(doc.index().traffic.len(), 2);
    let first = &doc.index().traffic[0];
    let id = first.origin.node;
    assert_eq!(first.position, TrackPos(20.));
    assert_eq!(first.announcement_speed(&doc), Some(SpeedKph(3.)));
    assert_eq!(
        doc.index().traffic[1].announcement_speed(&doc),
        Some(SpeedKph(0.))
    );
    let path = r"eal(south)\mlrtrain\沙田.wav";
    let patch = announcement_patches(&doc, Some(id), first.position, path, SpeedKph(3.), true)?;
    assert_eq!(patch.len(), 1);
    doc.batch(&patch)?;
    assert_eq!(doc.render_root(), original.replace("old.wav", path));
    let before_move = doc.clone();
    let to = announcement_position(TrackPos(80.), Meters(30.))?;
    doc.batch(&announcement_patches(
        &doc,
        Some(id),
        to,
        path,
        SpeedKph(9.),
        true,
    )?)?;
    let moved = &doc.index().traffic[1];
    assert_eq!(moved.position, to);
    assert_eq!(moved.values, [path, "6", "extra"]);
    assert_eq!(moved.announcement_speed(&doc), Some(SpeedKph(9.)));
    assert!(doc
        .render_root()
        .contains("10, .Curve 600, ; untouched\r\n"));
    assert!(doc.render_root().contains(&format!(
        "25, Track.AnnounceAll( {path} ; 6 ; extra )\r\n40,"
    )));
    assert_eq!(before_move.render_root(), original.replace("old.wav", path));
    let moved_id = moved.origin.node;
    doc.batch(&[Patch::Delete(moved_id)])?;
    assert_eq!(doc.index().traffic.len(), 1);
    assert!(doc
        .render_root()
        .contains(";.announce eal(south)\\mlrtrain\\shs.wav"));
    Ok(())
}

#[test]
fn insert_then_move_before_a_deleted_anchor_and_set_omitted_speed() -> TestResult {
    let mut doc = RouteDocument::from_text(
        "demo.csv",
        "With Track\n50,.Announce b.wav\n70,.PreTrain 12.00\n",
    )?;
    doc.batch(&announcement_patches(
        &doc,
        None,
        TrackPos(40.),
        "a.wav",
        SpeedKph(0.),
        false,
    )?)?;
    let id = doc.index().traffic[0].origin.node;
    doc.batch(&announcement_patches(
        &doc,
        Some(id),
        TrackPos(40.),
        "a.wav",
        SpeedKph(10.),
        false,
    )?)?;
    assert!(doc
        .render_root()
        .contains("40, Track.Announce a.wav; 10\n50,"));
    doc.batch(&announcement_patches(
        &doc,
        Some(id),
        TrackPos(20.),
        "a.wav",
        SpeedKph(10.),
        false,
    )?)?;
    assert_eq!(
        doc.index()
            .traffic
            .iter()
            .map(|d| d.position.0)
            .collect::<Vec<_>>(),
        [20., 50., 70.]
    );
    Ok(())
}

#[test]
fn rejects_injection_invalid_positions_speeds_and_repeated_includes() -> TestResult {
    let dir = TempDir::new("repeated_announcement")?;
    dir.write("a.inc", "10,.Announce a.wav\n")?;
    let raw = "With Track\n$Include(a.inc:20)\n$Include(a.inc:40)\n";
    let mut doc = RouteDocument::load(dir.write("d.csv", raw)?)?;
    let first = &doc.index().traffic[0];
    assert_eq!(first.position, TrackPos(30.));
    let id = first.origin.node;
    assert!(
        announcement_patches(&doc, Some(id), TrackPos(30.), "b.wav", SpeedKph(0.), false).is_err()
    );
    assert!(doc.batch(&[Patch::Delete(id)]).is_err());
    for bad in [
        "",
        r"..\a.wav",
        "a/../b.wav",
        r"C:\x.wav",
        "/x.wav",
        "bad\n",
        "x,.Sta A",
        "x;1",
        "x$Sub(1)",
        "x(y.wav",
    ] {
        assert!(
            announcement_patches(&doc, None, TrackPos(20.), bad, SpeedKph(0.), false).is_err(),
            "{bad}"
        );
    }
    for bad in [-1., f64::INFINITY, f64::NAN] {
        assert!(announcement_position(TrackPos(20.), Meters(bad)).is_err());
        assert!(
            announcement_patches(&doc, None, TrackPos(bad), "a.wav", SpeedKph(0.), false).is_err()
        );
        assert!(
            announcement_patches(&doc, None, TrackPos(20.), "a.wav", SpeedKph(bad), false).is_err()
        );
    }
    assert!(announcement_position(TrackPos(20.), Meters(21.)).is_err());
    assert_eq!(doc.render_root(), raw);
    Ok(())
}

#[test]
fn included_station_cue_edits_its_own_file_and_keeps_adjacent_beacons() -> TestResult {
    let dir = TempDir::new("announcement_source")?;
    let include =
        "With Track\r\n900.1\r\n,.announce eal(south)\\2023\\shs.wav\r\n.beacon 80;;;2\r\n";
    dir.write("config/info.csv", include)?;
    let raw = "With Track\r\n10000,.Sta SHS\r\n$Include(config/info.csv:100)\r\n";
    let mut doc = RouteDocument::load(dir.write("route.csv", raw)?)?;
    let cue = &doc.index().traffic[0];
    let source = cue.origin.span.file;
    let station = doc.index().stations[0].track_pos;
    let pos = announcement_position(station, Meters(station.0 - cue.position.0))?;
    let patches = announcement_patches(
        &doc,
        Some(cue.origin.node),
        pos,
        r"eal(south)\2023\sht.wav",
        SpeedKph(0.),
        false,
    )?;
    assert!(matches!(patches.as_slice(), [Patch::Set(_, 0, _)]));
    doc.batch(&patches)?;
    assert_eq!(doc.render_root(), raw);
    assert_eq!(
        require(doc.file(source), "source")?.render(),
        include.replace("shs.wav", "sht.wav")
    );
    assert_eq!(doc.index().beacons[0].track_pos, TrackPos(1000.1));
    Ok(())
}
