use crate::{
    asset::{load_assets_blocking, AssetLibrary},
    camera::CameraPose,
    edits::{insert, History},
    gizmo::{Gizmo, Interaction, Pointer},
    headless::create_gpu_context,
    live,
    paths::LoadContext,
    renderer::{camera_relative_rh, FrameInput, RenderSettings, RouteRenderer},
    scene::{EntityKind, RouteScene},
    tools::Draft,
};
use anyhow::{Context, Result};
use bve_core::*;
use glam::{DMat4, DVec2, DVec3};
use std::fs;

#[test]
fn big5_history_and_first_save_backup() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("route.csv");
    let part = temp.path().join("part.csv");
    let original=encode_text("; 香港鐵路車站\r\nWith Track\r\n0,.RailStart 10002;4;0;1\r\n$Include(part.csv)\r\n75,.Beacon 1;-1;0;4\r\n100,.Section 0;1\r\n",TextEncoding::Big5)?;
    let child = encode_text(
        "; 香港鐵路\r\n25,.Rail 10002;1;;0.9\r\n50,.FreeObj 10002;1;0.10;0\r\n",
        TextEncoding::Big5,
    )?;
    fs::write(&path, &original)?;
    fs::write(&part, &child)?;
    let mut h = History::new(RouteDocument::load_with_options(
        &path,
        RouteLoadOptions::default().with_encoding(TextEncoding::Big5),
    )?);
    let free = h.doc.index().free_objects[0].origin.node;
    let beacon = h.doc.index().beacons[0].origin.node;
    let mut next = h.doc.clone();
    let mut draft = Draft::read(&next, free).context("free")?;
    draft.pose.y.0 = 1.25;
    draft.apply(&mut next)?;
    h.commit(next, Some(free))?;
    let mut next = h.doc.clone();
    next.set_beacon_payload(beacon, BeaconPayload(i32::MIN))?;
    h.commit(next, Some(beacon))?;
    assert_eq!(h.dirty.len(), 2);
    assert!(h.diff().iter().any(|v| v.contains("0.10;1.25")));
    h.step(false, Some(beacon))?;
    assert_eq!(h.dirty.len(), 1);
    h.step(true, Some(beacon))?;
    assert_eq!(h.doc.index().beacons[0].payload.0, i32::MIN);
    h.step(false, None)?;
    h.step(false, None)?;
    assert!(h.dirty.is_empty());
    for f in h.doc.files() {
        assert_eq!(f.render_bytes()?, fs::read(f.path())?);
    }
    h.step(true, None)?;
    h.step(true, None)?;
    assert_eq!(fs::read(&part)?, child);
    h.save(Some(&temp.path().join("copy")), true)?;
    assert_eq!(h.dirty.len(), 2);
    assert_eq!(
        RouteDocument::load(temp.path().join("copy/route.csv"))?
            .index()
            .free_objects[0]
            .pose
            .y
            .0,
        1.25
    );
    h.save(None, true)?;
    assert!(h.dirty.is_empty());
    assert_eq!(fs::read(temp.path().join("route.csv.bak"))?, original);
    assert_eq!(fs::read(temp.path().join("part.csv.bak"))?, child);
    assert_eq!(
        fs::read(&part)?,
        encode_text(
            "; 香港鐵路\r\n25,.Rail 10002;1;;0.9\r\n50,.FreeObj 10002;1;0.10;1.25\r\n",
            TextEncoding::Big5
        )?
    );
    h.step(false, None)?;
    h.save(None, true)?;
    assert_eq!(fs::read(temp.path().join("route.csv.bak"))?, original);
    Ok(())
}

#[test]
fn native_section_marker_and_structural_edits() -> Result<()> {
    let mut doc = RouteDocument::from_text(
        "a.csv",
        "With Track\n0,.Stop 1,.Limit 70;1,;retain\n25,.Section(0;1)\n100,.Sta END\n",
    )?;
    let stop = doc.index().stops[0].origin.node;
    let p = Pose6 {
        x: Meters(0.5),
        roll: AngleDegrees(10.),
        ..Default::default()
    };
    doc.set_entity_pose(stop, p)?;
    doc.set_track_pos(stop, TrackPos(45.25))?;
    let sec = doc.index().sections[0].origin.node;
    doc.set_aspects(sec, &[SignalAspect(0), SignalAspect(2), SignalAspect(5)])?;
    let beacon = insert(&mut doc, TrackPos(25.5), "Track.Beacon 0;-1;0;0")?;
    doc.delete_track_command(beacon)?;
    let loaded = RouteDocument::from_text("a.csv", &doc.render_root())?;
    assert!(loaded.index().beacons.is_empty());
    assert_eq!(loaded.index().limits.len(), 1);
    assert!(loaded.render_root().contains(";retain"));
    assert_eq!(loaded.index().sections[0].aspects.len(), 3);
    let stop = &loaded.index().stops[0];
    assert_eq!(loaded.marker_pose(stop.origin.node), Some(p));
    assert_eq!(stop.track_pos, TrackPos(45.25));
    Ok(())
}

#[test]
fn sparse_integration_scene_and_edit() -> Result<()> {
    let mut doc=RouteDocument::from_text("s.csv","With Track\n0,.RailStart 10002;3;0;1\n25,.Rail 10002;4;0;1,.FreeObj 10002;0\n75,.RailEnd 10002\n100,.Section 0;1")?;
    assert!(
        doc.index().warnings.is_empty(),
        "{:?}",
        doc.index().warnings
    );
    let mut scene = RouteScene::build(&doc)?;
    assert_eq!(scene.rail_ids(), [0, 10002]);
    assert_eq!(scene.spline.secondary_rails().spans().len(), 1);
    assert_eq!(
        scene
            .entities_of_kind(EntityKind::Rail)
            .filter(|v| v.rail == 10002)
            .count(),
        3
    );
    let old = Draft::read(&doc, doc.index().rails[1].origin.node).context("rail")?;
    let mut d = old.clone();
    if let RouteCommandKind::Rail(v) = &mut d.kind {
        v.x.0 = 6.;
    }
    live::preview(&mut scene, &doc, &old, &d, &AssetLibrary::default())?;
    let obj = scene
        .entities_of_kind(EntityKind::FreeObj)
        .next()
        .context("free")?;
    assert!((obj.bounds.center().x - 6.).abs() < 1e-8);
    d.apply(&mut doc)?;
    let obj = doc.index().free_objects[0].origin.node;
    doc.set_free_obj_rail(obj, RailIndex(0))?;
    doc.set_free_obj_rail(obj, RailIndex(10002))?;
    assert_eq!(doc.index().free_objects[0].rail, RailIndex(10002));
    assert_eq!(doc.index().rails[1].x.0, 6.);
    Ok(())
}

#[test]
fn gizmo_42km_chord_click_and_projected_drag() -> Result<()> {
    for rail in [0, 10002] {
        let text=format!("With Track\n0,.RailStart 10002;3;0\n41975,.Curve -300;100,.Pitch 30\n42000,.Rail 10002;4;1\n42012.5,.FreeObj {rail};0;1.0;2.1;12;5;-6\n42025,.Rail 10002;4.5;0.2\n42100,.Section 0;1");
        let doc = RouteDocument::from_text("a.csv", &text)?;
        let mut scene = RouteScene::build(&doc)?;
        let node = doc.index().free_objects[0].origin.node;
        let d = Draft::read(&doc, node).context("free")?;
        let world = live::world(&scene.spline, &d).context("frame")?;
        let base = scene
            .spline
            .attachment_frame(RailIndex(rail), d.pos)
            .context("base")?;
        let cam = base.transform_point3(DVec3::new(1., 2.1, -10.));
        let camera = CameraPose::from_basis(
            cam,
            base.z_axis.truncate(),
            base.y_axis.truncate(),
            1.,
            0.1,
            1000.,
        )
        .context("camera")?;
        let reflect = DMat4::from_scale(DVec3::new(1., 1., -1.));
        let restored = DMat4::from_translation(cam)
            * reflect
            * camera_relative_rh(world, cam).as_dmat4()
            * reflect;
        assert!(restored.w_axis.distance(world.w_axis) < 1e-5);
        assert!(
            restored
                .z_axis
                .truncate()
                .angle_between(world.z_axis.truncate())
                .to_degrees()
                < 1e-4
        );
        let size = DVec2::new(1280., 720.);
        let start = size * 0.5 + DVec2::X * 55.;
        let mut g = Gizmo::default();
        let mut action = |mouse, press, down| {
            g.interact(
                &mut scene,
                &doc,
                Some(&d),
                Pointer {
                    camera,
                    size,
                    mouse,
                    press,
                    down,
                },
            )
        };
        assert!(matches!(action(start, true, true), Interaction::Begin));
        let Interaction::Update(same) = action(start, false, true) else {
            anyhow::bail!("drag")
        };
        assert_eq!(*same, d);
        assert!(matches!(
            action(start, false, false),
            Interaction::Release(_)
        ));
        let mut next = doc.clone();
        same.apply(&mut next)?;
        assert_eq!(text, next.render_root());
        assert!(matches!(action(start, true, true), Interaction::Begin));
        let Interaction::Update(changed) = action(start + DVec2::X * 32., false, true) else {
            anyhow::bail!("drag")
        };
        assert!((changed.pose.x.0 - 1.49).abs() < 1e-5);
        assert!((changed.pos.0 - d.pos.0).abs() < 1e-5);
        assert_eq!(changed.pose.pitch, d.pose.pitch);
        changed.apply(&mut next)?;
        assert_eq!(next.index().free_objects[0].pose.x, changed.pose.x);
        let curve = Draft::read(
            &doc,
            doc.index()
                .commands
                .iter()
                .find(|v| matches!(v.kind, RouteCommandKind::Curve(_)))
                .context("curve")?
                .origin
                .node,
        )
        .context("curve")?;
        let time = std::time::Instant::now();
        for _ in 0..30 {
            std::hint::black_box(live::integrate(doc.index(), &curve)?);
        }
        eprintln!(
            "42 km interactive integration mean {:?}",
            time.elapsed() / 30
        );
    }
    Ok(())
}

#[test]
fn animated_signal_gpu_aspect_and_uv() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for (name, color) in [("red", "255,0,0"), ("green", "0,255,0")] {
        fs::write(dir.path().join(format!("{name}.csv")),format!("CreateMeshBuilder\nAddVertex,-1,-1,0\nAddVertex,1,-1,0\nAddVertex,1,1,0\nAddVertex,-1,1,0\nAddFace2,0,1,2,3\nSetColor,{color}"))?;
    }
    fs::write(dir.path().join("lamp.animated"),"[Object]\nStates=red.csv,green.csv\nStateFunction=if[section <= 0, 0, 1]\nTranslateXFunction=section * 0.1\nTextureShiftYFunction=section * 0.25\n")?;
    let path = dir.path().join("demo.csv");
    fs::write(&path,"Signal(1).Load lamp.animated\nWith Track\n0,.RailStart 10002;4;0\n5,.SigF 1;0;0;3\n25,.Section 0;1\n30,.SigF 1;0;0;3\n50,.Section 0;1\n")?;
    let doc = RouteDocument::load(path)?;
    let mut scene = RouteScene::build(&doc)?;
    let mut library = AssetLibrary::new();
    let gpu = create_gpu_context()?;
    eprintln!("{}", gpu.adapter_summary);
    let scope = gpu
        .device
        .push_error_scope(eframe::wgpu::ErrorFilter::Validation);
    let mut renderer = RouteRenderer::new(&gpu.device, &gpu.queue);
    renderer.ensure_target(160, 90);
    let camera = CameraPose::from_basis(DVec3::Y * 3., DVec3::Z, DVec3::Y, 0.7, 0.1, 500.)
        .context("camera")?;
    let settings = RenderSettings {
        alignment: false,
        fullbright: true,
        ..Default::default()
    };
    for value in [0, 1, 0] {
        let keys = live::aspect(&mut scene, doc.index(), SectionIndex(0), value);
        assert_eq!(keys.len(), 1, "{:?}", doc.index().warnings);
        for result in load_assets_blocking(&keys, &LoadContext::from_document(&doc)) {
            library.insert(result);
        }
        let part = &library.get(&keys[0]).context("lamp")?.parts[0];
        assert_eq!(part.uv_shift[1], f64::from(value) * 0.25);
        assert!((part.local.w_axis.x - f64::from(value) * 0.1).abs() < 1e-6);
        renderer.upload_all(&library);
        scene.refresh_bounds(&library);
        scene.overlays.clear();
        live::links(&mut scene, &doc, None, true, true);
        let _ = renderer.render(&FrameInput {
            scene: &scene,
            library: &library,
            pose: &camera,
            settings: &settings,
            selected_entity: None,
        });
        let rgba = renderer.read_target_rgba().map_err(anyhow::Error::msg)?;
        let i = (45 * 160 + 80) * 4;
        assert_eq!(
            &rgba[i..i + 3],
            if value == 0 {
                &[255, 0, 0]
            } else {
                &[0, 255, 0]
            }
        );
        if value == 1 {
            assert_ne!(scene.placements[0].asset, scene.placements[1].asset);
            // An opaque signal must also draw through the placement ghost path.
            let input = FrameInput {
                scene: &scene,
                library: &library,
                pose: &camera,
                settings: &settings,
                selected_entity: None,
            };
            renderer
                .hidden
                .extend(scene.placements.iter().map(|p| p.entity));
            let _ = renderer.render(&input);
            let background = renderer.read_target_rgba().map_err(anyhow::Error::msg)?;
            renderer.extras.push(crate::renderer::Extra {
                key: Some(keys[0].clone()),
                world: scene.placements[0].world,
                uv: [0.; 2],
                tint: [1., 1., 1., 0.5],
            });
            let _ = renderer.render(&input);
            let ghost = renderer.read_target_rgba().map_err(anyhow::Error::msg)?;
            assert!(
                ghost[i + 1] > background[i + 1] && ghost[i + 1] < 255,
                "green channel {} -> {}",
                background[i + 1],
                ghost[i + 1]
            );
            renderer.hidden.clear();
            renderer.extras.clear();
        }
    }
    let error = pollster::block_on(scope.pop());
    assert!(error.is_none(), "{error:?}");
    Ok(())
}

#[test]
fn inherited_positions_and_non_metric_lengths_survive_slide() -> Result<()> {
    let mut doc = RouteDocument::from_text(
        "units.csv",
        "Options.UnitOfLength 0.5\nWith Track\n0\n.FreeObj 0;1;4;2\n200\n; next\n.Section 0;1\n",
    )?;
    let mut draft = Draft::read(&doc, doc.index().free_objects[0].origin.node).context("obj")?;
    draft.pos = TrackPos(25.25);
    draft.pose.x = Meters(1.5);
    draft.apply(&mut doc)?;
    assert_eq!(doc.index().sections[0].track_pos, TrackPos(100.));
    assert_eq!(doc.index().free_objects[0].track_pos, draft.pos);
    assert_eq!(doc.index().free_objects[0].pose, draft.pose);
    assert!(doc.render_root().contains("200\n; next\n.Section"));
    Ok(())
}

#[test]
fn synthetic_ring_and_slide_commit_one_step() -> Result<()> {
    use crate::gizmo::Mode;
    let doc = RouteDocument::from_text(
        "angle.csv",
        "With Track\n10,.Beacon 1;-1;0;3;0;2\n100,.Section 0;1",
    )?;
    let mut scene = RouteScene::build(&doc)?;
    let node = doc.index().beacons[0].origin.node;
    let d = Draft::read(&doc, node).context("beacon")?;
    let size = DVec2::new(1000., 800.);
    let center = size * 0.5;
    let origin = DVec3::new(0., 2., 10.);
    let camera = CameraPose::from_basis(origin - DVec3::Z * 10., DVec3::Z, DVec3::Y, 1., 0.1, 500.)
        .context("camera")?;
    let mut g = Gizmo::default();
    g.mode = Mode::Rotate;
    let radial = |a: f64| center + DVec2::new(a.cos(), -a.sin()) * 86.;
    let from = Pointer {
        camera,
        size,
        mouse: radial(0.5),
        press: true,
        down: true,
    };
    let to = Pointer {
        camera,
        size,
        mouse: radial(0.5 + std::f64::consts::FRAC_PI_2),
        press: false,
        down: false,
    };
    assert!(matches!(
        g.interact(&mut scene, &doc, Some(&d), from),
        Interaction::Begin
    ));
    let Interaction::Release(rotated) = g.interact(&mut scene, &doc, Some(&d), to) else {
        anyhow::bail!("rotation")
    };
    assert!((rotated.pose.roll.0 + 90.).abs() < 1e-4);
    g.mode = Mode::Slide;
    let camera = CameraPose::from_basis(origin - DVec3::X * 10., DVec3::X, DVec3::Y, 1., 0.1, 500.)
        .context("camera")?;
    let mut current = d.clone();
    let mut h = History::new(doc);
    let mut events = |current: &Draft, x: f64, press: bool, down: bool| {
        g.interact(
            &mut scene,
            &h.doc,
            Some(current),
            Pointer {
                camera,
                size,
                mouse: center - DVec2::X * x,
                press,
                down,
            },
        )
    };
    assert!(matches!(
        events(&current, 30., true, true),
        Interaction::Begin
    ));
    for x in 31..65 {
        let Interaction::Update(next) = events(&current, x.into(), false, true) else {
            anyhow::bail!("slide")
        };
        current = *next;
    }
    let Interaction::Release(finished) = events(&current, 65., false, false) else {
        anyhow::bail!("release")
    };
    assert!((finished.pos.0 - 10.48).abs() < 1e-6);
    let mut next = h.doc.clone();
    finished.apply(&mut next)?;
    h.commit(next, Some(node))?;
    assert!(h.step(false, None)?.is_some());
    assert!(h.step(false, None)?.is_none());
    assert!(h.dirty.is_empty());
    Ok(())
}

#[test]
fn refit_updates_sparse_secondary_bvh_and_crack() -> Result<()> {
    use crate::{geom::Ray, picking::PickIndex, scene::VisibilitySettings};
    let doc = RouteDocument::from_text(
        "gap.csv",
        "With Track\n0,.RailStart 10002;4;0,.Crack 0;10002;1\n25,.Rail 10002;4;0\n50,.Section 0;1",
    )?;
    let mut scene = RouteScene::build(&doc)?;
    let lib = AssetLibrary::new();
    let mut picks = PickIndex::build(&scene, &lib);
    let old = Draft::read(&doc, doc.index().rails[0].origin.node).context("node")?;
    let mut d = old.clone();
    if let RouteCommandKind::Rail(v) = &mut d.kind {
        v.x.0 = 8.;
    }
    live::preview(&mut scene, &doc, &old, &d, &lib)?;
    picks.refit(&scene, &lib);
    let slab = scene
        .entities_of_kind(EntityKind::Crack)
        .next()
        .context("crack")?;
    assert_eq!(slab.procedural[0].world.x_axis.x, 8.);
    let mut visible = VisibilitySettings::default();
    visible.layers.scenery = false;
    let obj = scene
        .entities_of_kind(EntityKind::Rail)
        .find(|r| r.rail == 10002)
        .context("rail")?;
    let data = crate::procedural::procedural_mesh(obj.procedural[0].mesh);
    let indices = data.native_triangles[0];
    let [a, b, c] = indices.map(|i| {
        obj.procedural[0]
            .world
            .transform_point3(data.native_positions[i as usize])
    });
    let n = (a - b).cross(c - b).normalize();
    let ray = Ray::new((a + b + c) / 3. + n, -n).context("ray")?;
    let hit = picks
        .pick(&ray, &scene, &lib, &visible, 5.)
        .context("no pick after drag")?;
    assert_eq!(hit.entity, obj.id);
    Ok(())
}

#[test]
fn inspector_is_passive_in_both_locales() -> Result<()> {
    use crate::locale::Locale;
    let doc = RouteDocument::from_text(
        "test.csv",
        "With Track\n0,.Beacon 7;-1;0;-1,.Curve 500;100,.Rail 10002;1;2\n25,.Section 0;1\n",
    )?;
    let ctx = eframe::egui::Context::default();
    let mut decoder = crate::payload::Decoder::default();
    for lang in [Locale::ZhHantHk, Locale::En] {
        lang.select(&ctx);
        for cmd in &doc.index().commands {
            let mut d = Draft::read(&doc, cmd.origin.node).context("draft")?;
            let original = d.clone();
            let _ = ctx.run_ui(Default::default(), |ui| {
                assert_eq!(Locale::current(ui), lang);
                if lang == Locale::ZhHantHk {
                    for key in [
                        "W Move",
                        "E Rotate",
                        "T Slide",
                        "Pick rail · Esc cancel",
                        "Review changes",
                        "Asset palette",
                        "Live signal aspect",
                        "Beacon payload decoder",
                    ] {
                        assert_ne!(lang.tr(key), key);
                    }
                }
                assert!(!d.inspector(ui, &mut decoder));
            });
            assert_eq!(d, original);
        }
    }
    Ok(())
}

#[test]
fn external_changes_abort_before_writing_either_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("main.csv");
    let child = dir.path().join("child.csv");
    let original = encode_text(
        "With Track\n0,.Pitch 0\n$Include(child.csv)\n",
        TextEncoding::Utf8Bom,
    )?;
    fs::write(&root, &original)?;
    fs::write(
        &child,
        encode_text(";東京の電車\n50,.Beacon 3;0;0;1\n", TextEncoding::ShiftJis)?,
    )?;
    let mut h = History::new(RouteDocument::load(&root)?);
    let mut doc = h.doc.clone();
    doc.set_pitch(doc.index().commands[0].origin.node, PitchPermille(5.))?;
    doc.set_beacon_payload(doc.index().beacons[0].origin.node, BeaconPayload(-3))?;
    h.commit(doc, None)?;
    fs::write(&child, "external edit")?;
    assert!(h.save(None, true).is_err());
    assert_eq!(fs::read(&root)?, original);
    assert!(!dir.path().join("main.csv.bak").exists());
    assert_eq!(fs::read_to_string(&child)?, "external edit");
    Ok(())
}
