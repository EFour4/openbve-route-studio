use bve_core::{rw, FormSide, IntegrationOptions, RouteDocument, StructureId, TrackPos};
use std::error::Error;

#[test]
fn legacy_route_is_editable_without_rewriting_native_syntax() -> Result<(), Box<dyn Error>> {
    let raw = "測試,標題\r\n[Train]\r\nFile=test\r\nGauge=1435\r\n[Object]\r\nRail(0)=test.b3d\r\nPole(1,0)=pole.b3d\r\n[Railway]\r\n0\t@Sta(Foo,12.0000,12.0100)@Curve(100, 50)@FreeObj(0, 4)@Form(0,-9,0); keep @text\r\n25 @Form(1,9,1)@Form(1,9X,1)@Stop(0)\r\n100 @Pitch(0)";
    let mut doc = RouteDocument::from_text("track.rw", raw)?;
    assert_eq!(doc.render_root(), raw);
    let file = doc.file(doc.root_id()).ok_or("root")?;
    assert_eq!(file.rendered_len(), raw.len());
    for (_, _, e) in file.iter_exprs() {
        assert_eq!(&raw[e.span().start..e.span().end], e.raw());
    }
    assert_eq!(doc.index().stations[0].departure_time, "12.0100");
    assert_eq!(doc.index().forms.len(), 3);
    assert_eq!(doc.index().forms[0].side, Some(FormSide::Left));
    assert_eq!(doc.index().forms[1].side, Some(FormSide::Right));
    assert_eq!(doc.index().forms[2].rail2.0, 9);
    assert_eq!(doc.index().assets.entries().len(), 2);
    let id = doc.index().free_objects[0].origin.node;
    doc.set_free_obj_structure(id, StructureId(6))?;
    doc.set_argument(id, 3, "2")?;
    assert_eq!(
        doc.render_root(),
        raw.replace("FreeObj(0, 4)", "FreeObj(0, 6, , 2)")
    );
    doc.relocate_command(id, TrackPos(15.))?;
    doc.insert_track_command(TrackPos(30.), "Track.FreeObj 0;8;3")?;
    assert!(doc.render_root().contains("30\t@FreeObj(0,8,3)"));
    assert_eq!(doc.index().free_objects.len(), 2);
    let csv = rw::to_csv(&doc.render_root());
    let next = RouteDocument::from_text("converted.csv", &csv)?;
    assert_eq!(next.index().free_objects.len(), 2);
    assert_eq!(next.index().stations.len(), 1);
    assert_eq!(next.index().traffic[0].values[0], "test");
    assert_eq!(next.index().assets.entries().len(), 2);
    assert_eq!(next.index().forms.len(), 3);
    assert_eq!(next.index().extent(), TrackPos(100.));
    Ok(())
}

#[test]
#[ignore = "Set BVE_KCR_RW to a read-only KCR-EastRail-V2.5.rw"]
fn kcr_east_rail_legacy_round_trip() -> Result<(), Box<dyn Error>> {
    let path = std::path::PathBuf::from(std::env::var_os("BVE_KCR_RW").ok_or("BVE_KCR_RW")?);
    let bytes = std::fs::read(&path)?;
    let mut rw = RouteDocument::load(&path)?;
    let file = rw.file(rw.root_id()).ok_or("root")?;
    assert_eq!(file.render_bytes()?, bytes);
    let csv = RouteDocument::from_text(path.with_extension("csv"), &rw::to_csv(&rw.render_root()))?;
    for doc in [&rw, &csv] {
        let idx = doc.index();
        eprintln!("{:?} assets={} stations={} stops={} rails={} forms={} free={} announcements={} walls={} warnings={} extent={:?}",doc.file(doc.root_id()).map(|f|f.encoding()),idx.assets.entries().len(),idx.stations.len(),idx.stops.len(),idx.rails.len(),idx.forms.len(),idx.free_objects.len(),idx.traffic.iter().filter(|d|d.is_announcement()).count(),idx.walls.len(),idx.warnings.len(),idx.extent());
        for w in idx
            .warnings
            .iter()
            .filter(|w| !w.message.contains("Unsupported"))
            .take(8)
        {
            eprintln!("{w:?}");
        }
        assert_eq!(idx.extent(), TrackPos(33150.));
        assert_eq!(idx.stations.len(), 12);
        assert_eq!(idx.stations[4].name, "Sha Tin");
        assert_eq!(idx.stops.len(), 12);
        assert_eq!(idx.forms.len(), 272);
        assert_eq!(idx.free_objects.len(), 169);
        assert_eq!(
            idx.traffic.iter().filter(|d| d.is_announcement()).count(),
            92
        );
        assert_eq!(idx.assets.entries().len(), 133);
        idx.integrate(IntegrationOptions::to(idx.extent()))?;
    }
    let id = rw.index().free_objects[0].origin.node;
    rw.set_free_obj_structure(id, StructureId(7))?;
    assert!(rw.render_root().contains("@FreeObj(0,7)"));
    assert_eq!(std::fs::read(&path)?, bytes);
    Ok(())
}

#[test]
fn turn_rotates_one_block_heading_and_preserves_position() -> Result<(), Box<dyn Error>> {
    let raw = "[Track]\n0 @Pitch(0)\n25 @Turn(1)\n75 @Turn(-1)\n100 @Pitch(0)";
    for doc in [
        RouteDocument::from_text("turn.rw", raw)?,
        RouteDocument::from_text("turn.csv", &rw::to_csv(raw))?,
    ] {
        let idx = doc.index();
        let spline = idx.integrate(IntegrationOptions::to(idx.extent()))?;
        let first = spline.follow(TrackPos(25.)).ok_or("first")?;
        assert_eq!(first.world_position.x, 0.);
        assert!((first.yaw.0 - std::f64::consts::FRAC_PI_4).abs() < 1e-9);
        let end = spline.follow(TrackPos(100.)).ok_or("end")?;
        assert!(end.yaw.0.abs() < 1e-9);
        assert!((end.world_position.x - 50. * std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-8);
    }
    Ok(())
}

#[test]
fn batch_global_insertion_stays_inside_rw_sections() -> Result<(), Box<dyn Error>> {
    use bve_core::traffic::Patch;
    let raw = "[Train]\nGauge=1435\n[Railway]\n0 @Sta(Test)@Stop(0)\n100 @Pitch(0)";
    let mut doc = RouteDocument::from_text("insert.RW", raw)?;
    let gauge = doc.index().settings[0].1.node;
    doc.batch(&[
        Patch::Set(gauge, 0, "1067".into()),
        Patch::Insert(None, "Structure.FreeObj(3) test.b3d".into()),
        Patch::Insert(Some(TrackPos(15.)), "Track.FreeObj 0;3".into()),
    ])?;
    let output = doc.render_root();
    assert!(
        output.contains("Gauge=1067\n[Object]\nFreeObj(3)=test.b3d\n[Railway]"),
        "{output}"
    );
    assert!(output.contains("15\t@FreeObj(0,3)"));
    assert_eq!(doc.index().free_objects.len(), 1);
    assert_eq!(doc.index().assets.entries().len(), 1);
    Ok(())
}

#[test]
fn rw_height_is_measured_from_the_ballast_bed() -> Result<(), Box<dyn Error>> {
    let raw =
        "[Object]\nGround(0)=grass.b3d\n[Railway]\n0 @Pitch(0)\n25 @Height(1)\n100 @Ground(2)";
    let mut doc = RouteDocument::from_text("rail.rw", raw)?;
    let csv = rw::to_csv(raw);
    assert!(csv.contains("\n0, .Height 0.3, .Ground 0\n"));
    let converted = RouteDocument::from_text("rail.csv", &csv)?;
    assert_eq!(
        doc.index().alignment.heights,
        converted.index().alignment.heights
    );
    assert_eq!(doc.index().alignment.heights[0].height.0, 0.3);
    assert_eq!(doc.index().alignment.heights[1].height.0, 1.3);
    let id = doc.index().commands[1].origin.node;
    doc.set_height(id, bve_core::Meters(2.3))?;
    assert_eq!(doc.index().alignment.heights[1].height.0, 2.3);
    assert!(!rw::to_csv(&raw.replace("@Pitch(0)", "@Ground(1)@Height(2)")).contains(".Ground 0"));
    Ok(())
}
