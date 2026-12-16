use super::super::captures::{draw_ui, setup_ui};
use super::*;
use bve_mesh_ops as ops;

fn key(key: Key, command: bool) -> Vec<egui::Event> {
    let modifiers = if command {
        egui::Modifiers::CTRL | egui::Modifiers::COMMAND
    } else {
        egui::Modifiers::NONE
    };
    [true, false]
        .map(|pressed| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        })
        .to_vec()
}
fn pointer(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

fn current(app: &mut EditorApp) -> Result<&mut MeshEditor> {
    let Some(Document::Mesh(m)) = app.local.as_mut().map(|ed| &mut ed.doc) else {
        bail!("expected local mesh, {:?}", app.last_error)
    };
    Ok(m)
}

#[test]
fn tab_mesh_gpu_preview_undo_save_reload_and_replace() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("Railway/Object");
    let route = temp.path().join("Railway/Route/local.csv");
    fs::create_dir_all(&dir)?;
    fs::create_dir_all(route.parent().context("route dir")?)?;
    let src = dir.join("panel.csv");
    let text="CreateMeshBuilder\nAddVertex,-1,-1,0\nAddVertex,1,-1,0\nAddVertex,1,1,0\nAddVertex,-1,1,0\nAddFace,0,1,2,3\nLoadTexture,blue.png\n";
    fs::write(&src, text)?;
    image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 255, 255])).save(dir.join("blue.png"))?;
    let route_text="Structure.FreeObj(3) panel.csv\nWith Track\n0,.FreeObj 0;3;0;2\n20,.FreeObj 0;3;0;2\n50,\n";
    fs::write(&route, route_text)?;
    let gpu = headless::create_gpu_context()?;
    println!("{}", gpu.adapter_summary);
    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let (output, mut app, ctx) = setup_ui(&gpu);
    app.load_route(&route, false)?;
    app.workspace(0);
    let start = Instant::now();
    while app.streaming {
        app.poll_stream();
        app.upload_pending();
        ensure!(start.elapsed().as_secs() < 20, "streaming timeout");
        std::thread::yield_now();
    }
    let r = app.route.as_ref().context("route")?;
    app.renderer.upload_all(&r.library);
    let placement = r
        .scene
        .placements
        .iter()
        .find(|p| p.asset.path().ends_with("panel.csv"))
        .context("missing panel")?;
    let source_key = placement.asset.clone();
    let selected = placement.entity;
    app.selected = Some(placement.entity);
    draw_ui(&output, &mut app, &ctx, vec![])?;
    draw_ui(&output, &mut app, &ctx, key(Key::Tab, false))?;
    draw_ui(&output, &mut app, &ctx, vec![])?;
    assert_eq!(app.local.as_ref().context("Tab")?.copies, 2);
    let n = app.renderer.gpu_mesh_count();
    let m = current(&mut app)?;
    let original = m.mesh.clone();
    // Exercise the actual egui axis handles, including cancellation and
    // coalescing multiple pointer moves to a single mesh history entry.
    for tool in [Key::W, Key::E, Key::R] {
        let labels = draw_ui(&output, &mut app, &ctx, key(tool, false))?;
        let y = labels
            .iter()
            .find(|(s, p)| s == "Y" && p.x > 300. && p.x < 950.)
            .context("Y handle")?
            .1;
        let start = y + egui::vec2(-8., 42.);
        let end = start - egui::vec2(0., 36.);
        for cancel in [true, false] {
            draw_ui(&output, &mut app, &ctx, pointer(start, true))?;
            draw_ui(
                &output,
                &mut app,
                &ctx,
                vec![egui::Event::PointerMoved(start.lerp(end, 0.5))],
            )?;
            draw_ui(
                &output,
                &mut app,
                &ctx,
                vec![egui::Event::PointerMoved(end)],
            )?;
            ensure!(
                current(&mut app)?.mesh != original,
                "{tool:?} did not move vertices"
            );
            if cancel {
                draw_ui(&output, &mut app, &ctx, key(Key::Escape, false))?;
            }
            draw_ui(&output, &mut app, &ctx, pointer(end, false))?;
            if !cancel {
                assert!(current(&mut app)?.dirty());
                draw_ui(&output, &mut app, &ctx, key(Key::Z, true))?;
            }
            assert_eq!(current(&mut app)?.mesh, original);
            assert!(!current(&mut app)?.dirty());
        }
    }
    let m = current(&mut app)?;
    let before = m.mesh.clone();
    ops::flip_faces(&mut m.mesh, &m.selection)?;
    ops::toggle_double_sided(&mut m.mesh, &m.selection)?;
    ops::project_box_uv(&mut m.mesh, &m.selection, DVec2::ONE, DVec2::ZERO)?;
    m.commit(before);
    draw_ui(&output, &mut app, &ctx, vec![])?;
    let blue = app
        .renderer
        .read_target_rgba()
        .map_err(anyhow::Error::msg)?;
    // Sample the centre of the UV card in the 1600 × 900 test workspace.
    let pixel = egui::pos2(1380., 305.);
    for pressed in [true, false] {
        draw_ui(&output, &mut app, &ctx, pointer(pixel, pressed))?;
    }
    let edited = current(&mut app)?.mesh.clone();
    assert_eq!(
        edited.submeshes[0].material.transparent_color,
        Some([0, 0, 255])
    );
    draw_ui(&output, &mut app, &ctx, vec![])?;
    let transparent = app
        .renderer
        .read_target_rgba()
        .map_err(anyhow::Error::msg)?;
    assert!(blue != transparent, "GPU did not apply the color key");
    let live = app.operation("inspect_asset_mesh", &json!({}))?;
    assert_eq!(live["dirty"], true);
    assert_eq!(live["submeshes"][0]["color_key"], json!([0, 0, 255]));
    assert_eq!(live["submeshes"][0]["double_sided"], 1);
    draw_ui(&output, &mut app, &ctx, key(Key::Z, true))?;
    assert_eq!(
        current(&mut app)?.mesh.submeshes[0]
            .material
            .transparent_color,
        None
    );
    assert!(
        blue == app
            .renderer
            .read_target_rgba()
            .map_err(anyhow::Error::msg)?
    );
    draw_ui(&output, &mut app, &ctx, key(Key::Z, true))?;
    assert_eq!(current(&mut app)?.mesh, original);
    for _ in 0..2 {
        draw_ui(&output, &mut app, &ctx, key(Key::Y, true))?;
    }
    assert_eq!(current(&mut app)?.mesh, edited);
    assert_eq!(
        n,
        app.renderer.gpu_mesh_count(),
        "leaked transient GPU buffers"
    );
    assert_eq!(fs::read_to_string(&src)?, text);
    for path in [src.canonicalize()?, dir.join("copy.b3d")] {
        app.local
            .as_mut()
            .context("local")?
            .review(path.clone(), false)?;
        app.save_local(false)?;
        let saved = asset::editable_mesh(&path)?;
        assert_eq!(
            saved.submeshes[0].material.transparent_color,
            Some([0, 0, 255])
        );
        assert!(saved.submeshes[0].faces[0].double_sided);
        assert_eq!(
            saved.submeshes[0].faces[0].indices,
            edited.submeshes[0].faces[0].indices
        );
        assert_eq!(
            saved.submeshes[0].vertices[0].uv,
            edited.submeshes[0].vertices[0].uv
        );
    }
    assert_eq!(app.operation("asset_reload", &json!({}))?["revision"], 2);
    assert_eq!(fs::read_to_string(dir.join("panel.csv.bak"))?, text);
    let source = app
        .route
        .as_ref()
        .context("route")?
        .library
        .assets
        .get(&source_key)
        .context("active GPU placement")?;
    assert_eq!(
        source.parts[0].submeshes[0].material.class,
        crate::meshdata::PipelineClass::Cutout
    );
    draw_ui(&output, &mut app, &ctx, key(Key::Tab, false))?;
    assert!(app.local.is_none());
    app.selected = None;
    app.begin_local(Some(src.clone()))?;
    let ed = app.local.as_mut().context("palette")?;
    assert!(ed.entity.is_none());
    let unselected = dir.join("unselected.b3d");
    ed.review(unselected.clone(), true)?;
    assert!(app.save_local(false).is_err() && !unselected.exists());
    app.leave_local();
    app.selected = Some(selected);
    draw_ui(&output, &mut app, &ctx, key(Key::Tab, false))?;
    let dst = dir.join("replacement.b3d");
    app.local
        .as_mut()
        .context("local")?
        .review(dst.clone(), true)?;
    app.save_local(false)?;
    assert!(app.local.is_none() && dst.is_file());
    assert!(app.is_dirty());
    app.history_step(false)?;
    assert!(!app.is_dirty());
    assert_eq!(fs::read_to_string(route)?, route_text);
    gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
    ensure!(pollster::block_on(scope.pop()).is_none(), "wgpu validation");
    Ok(())
}

#[test]
fn tab_ignores_auto_repeat_and_focus_navigation() {
    for (modifiers, repeat, expected) in [
        (egui::Modifiers::NONE, false, true),
        (egui::Modifiers::NONE, true, false),
        (egui::Modifiers::SHIFT, false, false),
    ] {
        let ctx = egui::Context::default();
        let mut pressed = false;
        let event = egui::Event::Key {
            key: Key::Tab,
            physical_key: Some(Key::Tab),
            modifiers,
            repeat,
            pressed: true,
        };
        // egui derives repeat from key-down state across frames.
        if repeat {
            let _ = ctx.run_ui(
                egui::RawInput {
                    events: vec![event.clone()],
                    ..Default::default()
                },
                |_| {},
            );
        }
        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![event],
                ..Default::default()
            },
            |ui| {
                pressed |= ui
                    .ctx()
                    .input_mut(|i| consume_shortcut(i, egui::Modifiers::NONE, Key::Tab));
            },
        );
        assert_eq!(pressed, expected);
    }
}
