//! Optional read-only fixture checks. Set BVE_EAST, BVE_TML, BVE_KW and BVE_CBTC to
//! route files. Captures are always written into the workspace's docs directory.
use super::*;
use anyhow::ensure;
use eframe::egui_wgpu;
use std::sync::Arc;

const SIZE: [u32; 2] = [1600, 900];

fn screen() -> egui::Rect {
    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SIZE[0] as f32, SIZE[1] as f32))
}

fn capture(renderer: &RouteRenderer, name: &str) -> Result<()> {
    capture_named(renderer, &format!("m4_2_1-{name}"))
}
fn capture_named(renderer: &RouteRenderer, name: &str) -> Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs")
        .join(format!("{name}.png"));
    let data = renderer.read_target_rgba().map_err(anyhow::Error::msg)?;
    image::save_buffer(path, &data, SIZE[0], SIZE[1], image::ColorType::Rgba8)?;
    Ok(())
}

pub(super) fn draw_ui(
    output: &RouteRenderer,
    app: &mut EditorApp,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
) -> Result<Vec<(String, egui::Pos2)>> {
    let out = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(screen()),
            modifiers: events
                .iter()
                .find_map(|event| {
                    if let egui::Event::Key { modifiers, .. } = event {
                        Some(*modifiers)
                    } else {
                        None
                    }
                })
                .unwrap_or_default(),
            events,
            ..Default::default()
        },
        |ui| app.workspace_ui(ui),
    );
    let labels = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos + egui::vec2(12., 7.))),
            _ => None,
        })
        .collect();
    let jobs = ctx.tessellate(out.shapes, out.pixels_per_point);
    let state = &app.wgpu_state;
    let mut paint = state.renderer.write();
    let desc = egui_wgpu::ScreenDescriptor {
        size_in_pixels: SIZE,
        pixels_per_point: out.pixels_per_point,
    };
    for (id, tex) in out.textures_delta.set {
        paint.update_texture(&state.device, &state.queue, id, &tex)
    }
    let mut encoder = state.device.create_command_encoder(&Default::default());
    let commands = paint.update_buffers(&state.device, &state.queue, &mut encoder, &jobs, &desc);
    let view = output
        .target()
        .context("offscreen")?
        .color_texture()
        .create_view(&wgpu::TextureViewDescriptor {
            format: Some(state.target_format),
            ..Default::default()
        });
    {
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            })
            .forget_lifetime();
        paint.render(&mut pass, &jobs, &desc);
    }
    state
        .queue
        .submit(commands.into_iter().chain([encoder.finish()]));
    for id in out.textures_delta.free {
        paint.free_texture(&id)
    }
    Ok(labels)
}

fn timetable(
    output: &RouteRenderer,
    app: &mut EditorApp,
    ctx: &egui::Context,
    cbtc: bool,
) -> Result<()> {
    app.workspace(3);
    app.studio.table.page = 3;
    for _ in 0..4 {
        draw_ui(output, app, ctx, vec![])?;
    }
    if !cbtc {
        capture(output, "timetable-tfo-stops")?;
    }
    app.studio.table.page = 2;
    for _ in 0..3 {
        draw_ui(output, app, ctx, vec![])?;
    }
    let labels = draw_ui(output, app, ctx, vec![])?;
    let pos = labels
        .iter()
        .find(|(s, _)| {
            if cbtc {
                s == "全部班次"
            } else {
                s.starts_with("TT0141L · #1 [")
            }
        })
        .context("service dropdown")?
        .1;
    let click = |app: &mut EditorApp, pos| -> Result<()> {
        for pressed in [true, false] {
            draw_ui(
                output,
                app,
                ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )?;
        }
        Ok(())
    };
    click(app, pos)?;
    for _ in 0..10 {
        draw_ui(output, app, ctx, vec![])?;
    }
    let labels = draw_ui(output, app, ctx, vec![])?;
    if cbtc {
        let fourth = labels
            .iter()
            .find(|(s, _)| s.starts_with("YH0147 · #4 ["))
            .context("CBTC graph filter service #4")?
            .1;
        click(app, fourth)?;
        for _ in 0..5 {
            draw_ui(output, app, ctx, vec![])?;
        }
        let labels = draw_ui(output, app, ctx, vec![])?;
        ensure!(
            labels
                .iter()
                .filter(|(s, _)| s.starts_with("YH0147 · #4 ["))
                .count()
                == 2,
            "graph and editor must show the selected TFO name"
        );
        click(app, pos)?;
        for _ in 0..10 {
            draw_ui(output, app, ctx, vec![])?;
        }
        return capture(output, "timetable-cbtc-names");
    }
    capture(output, "timetable-tfo-selector")?;
    let second = labels
        .iter()
        .find(|(s, _)| s.starts_with("YH0143 · #2 ["))
        .context("service #2")?
        .1;
    click(app, second)?;
    ensure!(
        app.studio.table.draft.xml() == app.studio.table.services[1].2.xml(),
        "popup selection did not update the draft"
    );
    Ok(())
}

pub(super) fn setup_ui(gpu: &headless::GpuContext) -> (RouteRenderer, EditorApp, egui::Context) {
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let painter = egui_wgpu::Renderer::new(&gpu.device, format, Default::default());
    let state = egui_wgpu::RenderState {
        adapter: gpu.adapter.clone(),
        available_adapters: vec![],
        device: gpu.device.clone(),
        queue: gpu.queue.clone(),
        target_format: format,
        renderer: Arc::new(egui::epaint::mutex::RwLock::new(painter)),
        surface_config: egui_wgpu::SurfaceConfig::HIGH_THROUGHPUT,
    };
    let ctx = egui::Context::default();
    install_cjk(&ctx);
    ctx.set_visuals(egui::Visuals::dark());
    studio::typography(&ctx, 1.);
    let mut output = RouteRenderer::new(&state.device, &state.queue);
    output.ensure_target(SIZE[0], SIZE[1]);
    let mut app = EditorApp::with_renderer(state);
    app.studio.rate = 1.;
    app.studio.distance = 5.;
    app.locale = Locale::ZhHantHk;
    app.locale.select(&ctx);
    (output, app, ctx)
}

#[test]
#[ignore = "requires local route packs and a GPU"]
fn capture_real() -> Result<()> {
    let logs = tempfile::tempdir()?;
    logging::init(Some(logs.path().join("capture.log")), Level::Info)?;
    let gpu = headless::create_gpu_context()?;
    println!("{}", gpu.adapter_summary);
    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let (output, mut app, ctx) = setup_ui(&gpu);
    let raw_ctx = egui::Context::default();
    for var in ["BVE_EAST", "BVE_TML", "BVE_KW", "BVE_CBTC"] {
        let Some(path) = std::env::var_os(var) else {
            continue;
        };
        let start = Instant::now();
        app.load_route(Path::new(&path), false)?;
        app.workspace(0);
        while app.streaming {
            std::thread::sleep(std::time::Duration::from_millis(15));
            app.poll_stream();
            app.upload_pending();
            ensure!(start.elapsed().as_secs() < 120, "stream timeout");
        }
        let r = app.route.as_ref().context("route")?;
        app.renderer.upload_all(&r.library);
        println!(
            "{var} {}/{} jobs, {} services, {} GPU meshes, load {:.2}s",
            app.asset_events,
            app.planned_jobs,
            app.studio.table.services.len(),
            app.renderer.gpu_mesh_count(),
            start.elapsed().as_secs_f64()
        );
        ensure!(app.asset_events == app.planned_jobs && r.library.failed_count() == 0);
        app.settings.alignment = false;
        ensure!(app.renderer.uploaded_asset_count() == r.library.loaded_count());
        if var == "BVE_CBTC" {
            ensure!(app.studio.table.services.len() == 22);
            timetable(&output, &mut app, &ctx, true)?;
            continue;
        }
        let views = match var {
            "BVE_EAST" => vec![
                ("ver2022-sht-textures", 27047., -3.55, 3.15, 0.055),
                ("ver2022-lmc", 340., -2., 3.2, -0.06),
            ],
            "BVE_TML" => vec![
                ("tmldn-taw", 46850., -1., 3.3, -0.07),
                ("tmldn-smooth-viaduct", 47000., -1., 3.3, -0.07),
                ("tmldn-river", 47250., -1., 6., -0.13),
            ],
            _ => vec![("kwun-tong", 840., 0., 2.6, -0.06)],
        };
        for (name, at, x, y, grade) in views {
            let f = app
                .route
                .as_ref()
                .context("route")?
                .scene
                .spline
                .follow(TrackPos(at))
                .context("position")?;
            let pose = CameraPose::from_basis(
                f.world_position + f.side * x + DVec3::Y * y,
                f.direction + DVec3::Y * grade,
                DVec3::Y,
                0.92,
                0.1,
                120000.,
            )
            .context("pose")?;
            app.renderer.ensure_target(SIZE[0], SIZE[1]);
            if let Some(id) = app.texture_id.take() {
                app.wgpu_state.renderer.write().free_texture(&id);
            }
            let mut elapsed = Instant::now();
            let mut cpu = 0.;
            // Give lazy animation programs time to compile before sampling.
            const WARM: usize = 90;
            const FRAMES: usize = 120;
            for i in 0..WARM + FRAMES {
                if i == WARM {
                    gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
                    elapsed = Instant::now()
                }
                let _ = raw_ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen()),
                        ..Default::default()
                    },
                    |ui| {
                        let res = ui.allocate_rect(screen(), egui::Sense::hover());
                        app.update_extras(ui, &res, screen(), pose);
                    },
                );
                let r = app.route.as_ref().context("route")?;
                app.renderer.upload_all(&r.library);
                app.last_stats = app.renderer.render(&FrameInput {
                    scene: &r.scene,
                    library: &r.library,
                    pose: &pose,
                    settings: &app.settings,
                    selected_entity: None,
                });
                if i >= WARM {
                    cpu += app.last_stats.total_ms;
                }
            }
            gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
            let stats = &app.last_stats;
            let fps = FRAMES as f64 / elapsed.elapsed().as_secs_f64();
            println!(
                "{name} full redraw {fps:.1} FPS, {:.2} ms mean CPU, {} draws, {} visible, {} checker draws, {} texture failures",
                cpu / FRAMES as f64, stats.draw_calls,stats.visible_instances,stats.checker_draws,app.renderer.failed_texture_count()
            );
            capture(&app.renderer, name)?;
            if var == "BVE_EAST" {
                ensure!(stats.checker_draws == 0 && app.renderer.failed_texture_count() == 0);
            }
            app.mode = CameraMode::FreeFly;
            app.fly = free_from_pose(&pose);
            app.track_pos = at;
            for _ in 0..12 {
                draw_ui(&output, &mut app, &ctx, vec![])?;
            }
            gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
            let start = Instant::now();
            for _ in 0..60 {
                draw_ui(&output, &mut app, &ctx, vec![])?;
            }
            gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
            println!(
                "{name} paused workspace {:.1} FPS",
                60. / start.elapsed().as_secs_f64()
            );
            if matches!(name, "tmldn-smooth-viaduct" | "ver2022-sht-textures") {
                let saved_time = app.studio.time;
                app.studio.play = true;
                app.mode = CameraMode::TrackFollow;
                let mut start = Instant::now();
                for frame in 0..150 {
                    if frame == 30 {
                        gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
                        start = Instant::now();
                    }
                    app.track_pos = at + f64::from(frame) * 0.35;
                    app.studio.time = saved_time + f64::from(frame) / 60.;
                    draw_ui(&output, &mut app, &ctx, vec![])?;
                }
                gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
                println!(
                    "{name} moving workspace with playback {:.1} FPS",
                    120. / start.elapsed().as_secs_f64()
                );
                app.studio.play = false;
                app.studio.time = saved_time;
                app.mode = CameraMode::FreeFly;
            }
        }
        if var == "BVE_EAST" {
            ensure!(app.studio.table.services.len() == 19);
            timetable(&output, &mut app, &ctx, false)?;
            // Verify the studio console through its public shortcut.
            let modifiers = egui::Modifiers {
                ctrl: true,
                shift: true,
                ..Default::default()
            };
            let keys = [true, false].map(|pressed| egui::Event::Key {
                key: egui::Key::L,
                physical_key: Some(egui::Key::L),
                modifiers,
                pressed,
                repeat: false,
            });
            let labels = draw_ui(&output, &mut app, &ctx, keys.to_vec())?;
            ensure!(app.console.open);
            ensure!(!labels.iter().any(|(s, _)| s.contains("4.2.1")));
            let bridge = mcp::Bridge::start(19527).or_else(|_| mcp::Bridge::start(0))?;
            let port = bridge.port;
            app.bridge = Some(bridge);
            let client = std::thread::spawn(move || -> Result<()> {
                use serde_json::json;
                for (tool, args) in [
                    ("get_editor_status", json!({})),
                    ("stations", json!({})),
                    ("query_track_frame", json!({"track_pos":27000})),
                    ("teleport_camera", json!({"track_pos":27000})),
                    (
                        "inspect_block_entities",
                        json!({"start_m":27000,"end_m":27025}),
                    ),
                ] {
                    mcp::forward(port, tool, &args)?;
                }
                Ok(())
            });
            let start = Instant::now();
            while !client.is_finished() {
                draw_ui(&output, &mut app, &ctx, vec![])?;
                ensure!(start.elapsed().as_secs() < 20, "GUI timeout");
            }
            client.join().map_err(|_| anyhow!("bridge client"))??;
            ensure!(app.track_pos == 27000.);
            for _ in 0..6 {
                draw_ui(&output, &mut app, &ctx, vec![])?;
            }
            capture(&output, "terminal-mcp-timetable")?;
            app.console.open = false;
            app.bridge = None;
        }
    }
    ensure!(pollster::block_on(scope.pop()).is_none());
    Ok(())
}

#[test]
#[ignore = "requires GPU and BVE_EAST pointing at East Rail ver2022 R"]
fn capture_m5() -> Result<()> {
    let path = std::env::var_os("BVE_EAST").context("Set BVE_EAST to the East Rail route CSV")?;
    let logs = tempfile::tempdir()?;
    logging::init(Some(logs.path().join("capture-m5.log")), Level::Info)?;
    let gpu = headless::create_gpu_context()?;
    println!("{}", gpu.adapter_summary);
    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let (output, mut app, ctx) = setup_ui(&gpu);
    let start = Instant::now();
    app.load_route(Path::new(&path), false)?;
    app.workspace(0);
    while app.streaming {
        std::thread::sleep(std::time::Duration::from_millis(15));
        app.poll_stream();
        app.upload_pending();
        ensure!(start.elapsed().as_secs() < 120, "stream timeout");
    }
    app.renderer
        .upload_all(&app.route.as_ref().context("route")?.library);
    app.track_pos = 27000.;
    app.mode = CameraMode::TrackFollow;
    for animated in [false, true] {
        let name = if animated {
            "P3_9SHT.animated"
        } else {
            "sht_name1.b3d"
        };
        let r = app.route.as_ref().context("route")?;
        let placement = r
            .scene
            .placements
            .iter()
            .find(|p| {
                p.asset
                    .path()
                    .file_name()
                    .is_some_and(|s| s.eq_ignore_ascii_case(name))
            })
            .context(name)?;
        let source = placement.asset.path().to_owned();
        let original = std::fs::read(&source)?;
        let world = placement.world;
        app.selected = Some(placement.entity);
        app.open_local(None);
        ensure!(app.local.is_some(), "open {name}: {:?}", app.last_error);
        let (target, yaw, pitch, distance) = if animated {
            (DVec3::new(-3.6, 4.12, 0.), 2.88, -0.12, 1.36)
        } else {
            let rot = DMat4::from_rotation_y((-70_f64).to_radians());
            (
                rot.transform_point3(DVec3::new(0., 1.1, 2.5)) + DVec3::new(-1.5, 1., 0.),
                2.24,
                0.13,
                2.92,
            )
        };
        let forward = world.z_axis.truncate();
        app.orbit = OrbitState {
            target: world.transform_point3(target),
            yaw: yaw + forward.x.atan2(forward.z),
            pitch,
            distance,
        };
        app.cached_pose = app.current_pose();
        for _ in 0..5 {
            draw_ui(&output, &mut app, &ctx, vec![])?;
        }
        if animated {
            for part in ["P3C3.csv", "#2", "0.0"] {
                let labels = draw_ui(&output, &mut app, &ctx, vec![])?;
                let point = labels
                    .iter()
                    .find(|(s, _)| {
                        if part.starts_with('#') || part == "0.0" {
                            s == part
                        } else {
                            s.contains(part)
                        }
                    })
                    .with_context(|| format!("missing {part}: {labels:?}"))?
                    .1;
                for pressed in [true, false] {
                    draw_ui(
                        &output,
                        &mut app,
                        &ctx,
                        vec![
                            egui::Event::PointerMoved(point),
                            egui::Event::PointerButton {
                                pos: point,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                    )?;
                }
                if part == "0.0" {
                    // 10:23:04 gives timetable page two, also visible on the PIDS clock.
                    draw_ui(
                        &output,
                        &mut app,
                        &ctx,
                        vec![egui::Event::Text("37384".into())],
                    )?;
                    draw_ui(
                        &output,
                        &mut app,
                        &ctx,
                        vec![egui::Event::Key {
                            key: egui::Key::Enter,
                            physical_key: Some(egui::Key::Enter),
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }],
                    )?;
                }
                draw_ui(&output, &mut app, &ctx, vec![egui::Event::PointerGone])?;
            }
            let status = app.inspect_asset_mesh(&serde_json::json!({}))?;
            ensure!(
                status["selected"] == 2 && status["preview_state"] == 2 && status["time"] == 37384.,
                "state selection or clock failed: {:?}",
                status["time"]
            );
        }
        for _ in 0..8 {
            draw_ui(&output, &mut app, &ctx, vec![])?;
        }
        ensure!(
            app.last_stats.checker_draws == 0,
            "{name} fallback material"
        );
        capture_named(
            &output,
            if animated {
                "m5-animated-formula-editor"
            } else {
                "m5-tab-mesh-uv-editor"
            },
        )?;
        println!(
            "{name} · {} draws · {} checker",
            app.last_stats.draw_calls, app.last_stats.checker_draws
        );
        app.leave_local();
        ensure!(std::fs::read(&source)? == original, "source was modified");
    }
    if let Some(err) = pollster::block_on(scope.pop()) {
        anyhow::bail!("GPU validation: {err}");
    }
    Ok(())
}

#[test]
#[ignore = "Set BVE_KCR_RW to the KCR-EastRail-V2.5.rw route"]
fn capture_legacy_workspace() -> Result<()> {
    let path = PathBuf::from(std::env::var_os("BVE_KCR_RW").context("KCR RW")?);
    let original = std::fs::read(&path)?;
    let gpu = headless::create_gpu_context()?;
    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let (output, mut app, ctx) = setup_ui(&gpu);
    let labels = draw_ui(&output, &mut app, &ctx, vec![])?;
    ensure!(labels.iter().any(|(label, _)| label == "使用教學    F1"));
    app.load_route(&path, false)?;
    app.workspace(0);
    app.studio.shelf = true;
    let start = Instant::now();
    while app.streaming {
        std::thread::sleep(std::time::Duration::from_millis(10));
        app.poll_stream();
        app.upload_pending();
        ensure!(start.elapsed().as_secs() < 90, "streaming timeout");
    }
    let r = app.route.as_ref().context("route")?;
    app.renderer.upload_all(&r.library);
    let count = r.scene.entities.len();
    ensure!(r.scene.station_jumps.len() == 12 && count > 400);
    app.track_pos = 9700.;
    app.mode = CameraMode::TrackFollow;
    app.outliner_tab = OutlinerTab::All;
    ensure!(app.outliner_rows().len() == count);
    app.outliner_tab = OutlinerTab::Rails;
    ensure!(app.outliner_rows().len() > 400);
    app.outliner_tab = OutlinerTab::Objects;
    ensure!(app.outliner_rows().len() == 169);
    let paint = |app: &mut EditorApp, name: &str| -> Result<()> {
        for _ in 0..4 {
            draw_ui(&output, app, &ctx, vec![])?;
        }
        capture_named(&output, name)
    };
    app.studio.prefs.icon_only = true;
    app.open_converter();
    paint(&mut app, "legacy-route")?;
    app.studio.converter = None;
    let key = |app: &mut EditorApp, key, modifiers| -> Result<()> {
        for pressed in [true, false] {
            draw_ui(
                &output,
                app,
                &ctx,
                vec![egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed,
                    repeat: false,
                    modifiers,
                }],
            )?;
        }
        Ok(())
    };
    let click = |app: &mut EditorApp, name: &str| -> Result<()> {
        let labels = draw_ui(&output, app, &ctx, vec![])?;
        let pos = labels
            .iter()
            .find(|(s, _)| s == name)
            .with_context(|| format!("missing {name}"))?
            .1;
        for pressed in [true, false] {
            draw_ui(
                &output,
                app,
                &ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )?;
        }
        draw_ui(&output, app, &ctx, vec![egui::Event::PointerGone])?;
        Ok(())
    };
    key(&mut app, egui::Key::F1, egui::Modifiers::NONE)?;
    ensure!(app.studio.tutorial.open);
    click(&mut app, "下一課")?;
    paint(&mut app, "tutorial")?;
    let labels = draw_ui(&output, &mut app, &ctx, vec![])?;
    ensure!(labels.iter().any(|(label, _)| label == "移動物件及復原"));
    key(&mut app, egui::Key::Comma, egui::Modifiers::COMMAND)?;
    ensure!(app.studio.settings);
    paint(&mut app, "../target/preferences-zh")?;
    click(&mut app, "目前工具")?;
    click(&mut app, "停靠右側")?;
    ensure!(app.studio.prefs.dock_preferences);
    paint(&mut app, "../target/tutorial-dock")?;
    click(&mut app, "浮動視窗")?;
    ensure!(!app.studio.prefs.dock_preferences);
    key(&mut app, egui::Key::F1, egui::Modifiers::NONE)?;
    ensure!(!app.studio.tutorial.open && app.selected.is_none());
    app.workspace(5);
    app.studio.objects.import = true;
    app.studio.settings = true;
    app.locale = Locale::En;
    app.locale.select(&ctx);
    app.studio.prefs.icon_only = false;
    app.studio.prefs.english = true;
    app.mode = CameraMode::FreeFly;
    app.fly_speed = 99.6035217857833;
    app.studio.preview = app
        .route
        .as_ref()
        .and_then(|r| r.scene.placements.first())
        .map(|p| p.asset.clone());
    paint(&mut app, "workspace-docks")?;
    let labels = draw_ui(&output, &mut app, &ctx, vec![])?;
    for name in ["Inspector", "Dock right", "Apply & save preferences"] {
        ensure!(
            labels.iter().any(|(label, _)| label == name),
            "missing {name}"
        );
    }
    key(&mut app, egui::Key::F1, egui::Modifiers::NONE)?;
    paint(&mut app, "../target/tutorial-en")?;
    let labels = draw_ui(&output, &mut app, &ctx, vec![])?;
    ensure!(labels
        .iter()
        .any(|(label, _)| label == "Arrange your workspace"));
    app.browser.open = true;
    key(&mut app, egui::Key::F1, egui::Modifiers::NONE)?;
    ensure!(!app.browser.open && app.studio.tutorial.open);
    let labels = draw_ui(&output, &mut app, &ctx, vec![])?;
    ensure!(labels
        .iter()
        .any(|(label, _)| label == "Open your first route"));
    key(&mut app, egui::Key::F1, egui::Modifiers::NONE)?;
    app.workspace(4);
    app.studio.settings = false;
    paint(&mut app, "../target/spline-dock")?;
    app.workspace(5);
    paint(&mut app, "../target/asset-dock")?;
    app.workspace(0);
    app.selected = app
        .route
        .as_ref()
        .and_then(|r| r.scene.placements.first())
        .map(|p| p.entity);
    key(&mut app, egui::Key::Tab, egui::Modifiers::NONE)?;
    ensure!(
        app.local.is_some(),
        "mesh did not open: {:?}",
        app.last_error
    );
    key(&mut app, egui::Key::F1, egui::Modifiers::NONE)?;
    click(&mut app, "Current tool")?;
    let labels = draw_ui(&output, &mut app, &ctx, vec![])?;
    ensure!(labels
        .iter()
        .any(|(label, _)| label == "Edit a mesh and its UVs"));
    key(&mut app, egui::Key::Tab, egui::Modifiers::NONE)?;
    ensure!(app.local.is_none() && app.studio.tutorial.open);
    ensure!(!app.is_dirty());
    ensure!(std::fs::read(&path)? == original);
    gpu.device.poll(wgpu::PollType::wait_indefinitely())?;
    ensure!(
        pollster::block_on(scope.pop()).is_none(),
        "validation error"
    );
    Ok(())
}

#[test]
#[ignore = "Set BVE_KCR_RW. With dlss, requires the NGX runtime and RTX Vulkan."]
fn capture_graphics() -> Result<()> {
    use bve_core::traffic::Waypoint;
    use graphics::Upscale;
    let path = PathBuf::from(std::env::var_os("BVE_KCR_RW").context("KCR RW")?);
    let original = std::fs::read(&path)?;
    #[cfg(all(
        feature = "dlss",
        target_arch = "x86_64",
        any(target_os = "windows", target_os = "linux")
    ))]
    let (gpu, sdk) = {
        let egui_wgpu::WgpuSetup::CreateNew(create) =
            egui_wgpu::WgpuSetup::without_display_handle()
        else {
            anyhow::bail!("Expected device setup");
        };
        let (g, sdk) = graphics::ngx::setup(&create)?;
        (
            headless::GpuContext {
                instance: g.instance,
                adapter: g.adapter,
                device: g.device,
                queue: g.queue,
                adapter_summary: String::new(),
                is_fallback: false,
            },
            sdk,
        )
    };
    #[cfg(not(all(
        feature = "dlss",
        target_arch = "x86_64",
        any(target_os = "windows", target_os = "linux")
    )))]
    let gpu = headless::create_gpu_context()?;
    eprintln!("Adapter {:?}", gpu.adapter.get_info());
    let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let (output, mut app, ctx) = setup_ui(&gpu);
    #[cfg(all(
        feature = "dlss",
        target_arch = "x86_64",
        any(target_os = "windows", target_os = "linux")
    ))]
    {
        app.graphics.sdk = Some(sdk);
    }
    app.load_route(&path, false)?;
    app.workspace(0);
    app.studio.shelf = true;
    app.track_pos = 9700.;
    app.studio.prefs.graphics = Default::default();
    let start = Instant::now();
    while app.streaming {
        std::thread::sleep(std::time::Duration::from_millis(10));
        app.poll_stream();
        app.upload_pending();
        ensure!(start.elapsed().as_secs() < 90);
    }
    let route = app.route.as_ref().context("route")?;
    app.renderer.upload_all(&route.library);
    if let Ok(start) = std::env::var("BVE_GRAPHICS_BENCH_M") {
        benchmark_viewport(&mut app, start.parse()?)?;
        ensure!(original == std::fs::read(path)?);
        if let Some(e) = pollster::block_on(scope.pop()) {
            anyhow::bail!("GPU validation: {e}");
        }
        return Ok(());
    }
    let draw = |app: &mut EditorApp| draw_ui(&output, app, &ctx, vec![]);
    let paint = |app: &mut EditorApp, name: &str| -> Result<()> {
        for _ in 0..4 {
            draw(app)?;
        }
        capture_named(&output, &format!("../target/{name}"))
    };
    // Compare the central route area only. Exclude sidebars and the changing FPS label.
    let luminance = || -> Result<f64> {
        let pixels = output.read_target_rgba().map_err(anyhow::Error::msg)?;
        let mut sum = 0_u64;
        let mut count = 0_u64;
        for row in pixels
            .chunks_exact(SIZE[0] as usize * 4)
            .skip(200)
            .take(540)
        {
            for pixel in row[500 * 4..1100 * 4].chunks_exact(4) {
                sum += u64::from(pixel[0]) + 2 * u64::from(pixel[1]) + u64::from(pixel[2]);
                count += 4;
            }
        }
        Ok(sum as f64 / count as f64)
    };
    paint(&mut app, "native14")?;
    let reference = luminance()?;
    ensure!(reference > 20., "empty viewport");
    let check_gamma = || -> Result<()> {
        let level = luminance()?;
        ensure!(
            (level - reference).abs() < 25.,
            "viewport brightness changed from {reference} to {level}"
        );
        Ok(())
    };
    let native = app.last_stats.width;
    app.studio.prefs.graphics.upscale = Upscale::Fsr;
    app.studio.prefs.graphics.generate = true;
    paint(&mut app, "fsr14")?;
    check_gamma()?;
    ensure!(
        app.graphics.active() && app.last_stats.width < native,
        "{:?}",
        app.graphics.error
    );
    app.track_pos += 0.2;
    draw(&mut app)?;
    ensure!(app.graphics.generated(), "optical flow interpolation");
    capture_named(&output, "../target/generated14")?;
    check_gamma()?;
    draw(&mut app)?;
    ensure!(!app.graphics.generated());
    app.track_pos += 20.;
    draw(&mut app)?;
    ensure!(!app.graphics.generated());
    for (l, lang) in [(Locale::ZhHantHk, "zh"), (Locale::En, "en")] {
        app.locale = l;
        app.locale.select(&ctx);
        app.studio.prefs.english = l == Locale::En;
        app.studio.settings = true;
        app.studio.category = 8;
        paint(&mut app, &format!("graphics-{lang}"))?;
        app.studio.settings = false;
        for (tab, what) in [(true, "track"), (false, "route")] {
            app.command_tab = Some(tab);
            paint(&mut app, &format!("{what}-{lang}"))?;
        }
        let sample = tempfile::tempdir()?;
        let file = sample.path().join("station.xml");
        std::fs::write(&file,"<openBVE><Station><Name>Sha Tin</Name><ArrivalTime>10:01:00</ArrivalTime><Doors>Left</Doors><RequestStop><Probability>50</Probability></RequestStop></Station></openBVE>")?;
        app.companion.load_test(file)?;
        paint(&mut app, &format!("companion-{lang}"))?;
        app.companion.open = false;
        app.workspace(3);
        let t = &mut app.studio.table;
        t.page = 2;
        t.draft.directory = "EMU".into();
        t.draft.stops = vec![
            Waypoint::default(),
            Waypoint {
                point: true,
                pos: TrackPos(100.),
                ..Default::default()
            },
            Waypoint {
                pos: TrackPos(200.),
                ..Default::default()
            },
        ];
        paint(&mut app, &format!("tfo-{lang}"))?;
        app.workspace(0);
    }
    #[cfg(all(
        feature = "dlss",
        target_arch = "x86_64",
        any(target_os = "windows", target_os = "linux")
    ))]
    {
        // The English inspector can have a different width. Measure the
        // native viewport again before switching without moving the camera.
        app.studio.prefs.graphics = Default::default();
        draw(&mut app)?;
        draw(&mut app)?;
        let native = app.last_stats.width;
        app.studio.prefs.graphics.upscale = Upscale::Dlss;
        draw(&mut app)?;
        capture_named(&output, "../target/dlss-first")?;
        ensure!(
            app.last_stats.width.abs_diff(native * 2 / 3) < 3,
            "DLSS Quality input width"
        );
        check_gamma()?;
        draw(&mut app)?;
        check_gamma()?;
        for quality in [
            graphics::Quality::Performance,
            graphics::Quality::Balanced,
            graphics::Quality::High,
        ] {
            app.studio.prefs.graphics.quality = quality;
            draw(&mut app)?;
            check_gamma()?;
            ensure!(app.graphics.active(), "{:?}", app.graphics.error);
        }
        check_gamma()?;
        for _ in 0..12 {
            app.track_pos += 0.05;
            draw(&mut app)?;
        }
        paint(&mut app, "dlss14")?;
        check_gamma()?;
        ensure!(
            app.graphics.active() && app.last_stats.width < native,
            "DLSS inactive"
        );
    }
    app.studio.prefs.graphics = Default::default();
    paint(&mut app, "restore14")?;
    check_gamma()?;
    ensure!(
        !app.graphics.active()
            && app.last_stats.width == app.renderer.target().context("target")?.width()
            && app.last_stats.width > native * 9 / 10
    );
    ensure!(original == std::fs::read(path)?);
    if let Some(e) = pollster::block_on(scope.pop()) {
        anyhow::bail!("GPU validation: {e}");
    }
    Ok(())
}

// Reproducible offscreen throughput, including scene submission and post-processing.
// A sample is one output frame. Interpolation renders the even endpoints only.
// Synchronize at batch boundaries, with no file I/O or readbacks in the timer.
fn benchmark_viewport(app: &mut EditorApp, start: f64) -> Result<()> {
    use graphics::Upscale::*;
    let route = app.route.as_ref().context("route")?;
    let state = &app.wgpu_state;
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    let sync = || -> Result<()> {
        state.device.poll(wgpu::PollType::wait_indefinitely())?;
        Ok(())
    };
    let size = [1911, 1236];
    let pose_at = |n: i32| {
        track_follow_pose(
            &route.scene.spline,
            &TrackCameraState {
                track_pos: start + 0.15 * n as f64,
                rail: RailIndex(0),
                view: TrackView::Cab,
            },
            DEFAULT_FOV_Y_RAD,
            DEFAULT_NEAR,
            DEFAULT_FAR,
        )
        .context("track")
    };
    let render =
        |graphics: &mut graphics::Viewport, renderer: &mut RouteRenderer, n: i32| -> Result<bool> {
            let pose = pose_at(n)?;
            let input = FrameInput {
                scene: &route.scene,
                library: &route.library,
                settings: &app.settings,
                pose: &pose,
                selected_entity: None,
            };
            let real = graphics
                .draw(state, renderer, &input, false, true)
                .is_some();
            ensure!(graphics.error.is_none(), "{:?}", graphics.error);
            Ok(real)
        };
    let snapshot =
        |graphics: &graphics::Viewport, renderer: &RouteRenderer, name: &str| -> Result<Vec<u8>> {
            let view = graphics.view(renderer.target().context("target")?);
            let mut data = renderer
                .read_rgba(view.texture())
                .map_err(anyhow::Error::msg)?;
            // NGX and frame interpolation return RGB with unspecified alpha.
            // The viewport is opaque. Compare RGB and preserve it in PNG viewers.
            for pixel in data.chunks_exact_mut(4) {
                pixel[3] = 255;
            }
            let t = view.texture();
            image::save_buffer(
                base.join(format!("compare-{name}.png")),
                &data,
                t.width(),
                t.height(),
                image::ColorType::Rgba8,
            )?;
            ensure!(
                data.chunks_exact(4).any(|p| p[1] > 64),
                "black frame {name}"
            );
            Ok(data)
        };
    let g = &mut app.graphics;
    let r = &mut app.renderer;
    let mut options = graphics::Options::default();
    g.prepare(state, r, options, size.map(|n| 2 * n));
    for n in [0, 1] {
        render(g, r, n)?;
        snapshot(g, r, &format!("reference-{n}"))?;
    }
    for (mode, fg, name) in [
        (Native, false, "native"),
        (Spatial, false, "fsr1"),
        (Fsr, false, "fsr31"),
        (Dlss, false, "dlss"),
        (Native, true, "native-fg"),
        (Fsr, true, "fsr31-fg"),
        (Dlss, true, "dlss-fg"),
    ] {
        if mode == Dlss && !g.available() {
            continue;
        }
        options.upscale = mode;
        options.generate = fg;
        g.prepare(state, r, options, size);
        ensure!(g.error.is_none(), "{name} {:?}", g.error);
        for n in (-40..=0).step_by(if fg { 2 } else { 1 }) {
            ensure!(render(g, r, n)?);
            if g.generated() {
                ensure!(!render(g, r, n)?);
            }
        }
        let first = snapshot(g, r, name)?;
        if fg {
            ensure!(render(g, r, 2)? && g.generated());
            let mid = snapshot(g, r, &format!("{name}-mid"))?;
            ensure!(!render(g, r, 2)? && !g.generated());
            let last = snapshot(g, r, &format!("{name}-end"))?;
            ensure!(mid != first && mid != last, "duplicate frame {name}");
        }
        let t = r.target().context("target")?;
        eprintln!(
            "{name} input {}x{} → {}x{}",
            t.width(),
            t.height(),
            size[0],
            size[1]
        );
        for _ in 0..3 {
            for n in [-4, -2, 0] {
                render(g, r, n)?;
                if g.generated() {
                    render(g, r, n)?;
                }
            }
            sync()?;
            let mut real = 0;
            let mut midpoints = 0;
            let begin = Instant::now();
            for n in 1..=120 {
                let at = if fg { n + n % 2 } else { n };
                real += usize::from(render(g, r, at)?);
                midpoints += usize::from(g.generated());
            }
            sync()?;
            let elapsed = begin.elapsed().as_secs_f64();
            ensure!(
                real + midpoints == 120 && midpoints == if fg { 60 } else { 0 },
                "{name}: {real}+{midpoints}"
            );
            eprintln!(
                "BENCH {name} {:.2} rendered/s {:.2} output/s",
                real as f64 / elapsed,
                120. / elapsed
            );
        }
    }
    Ok(())
}
