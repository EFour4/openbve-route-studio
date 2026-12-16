//! Mandatory headless/offscreen wgpu integration test.
//!
//! Runs the real `RouteRenderer` on a synthetic multi-material route at
//! `TrackPos = 45,000 m`:
//! * opaque untextured cube (Opaque single-sided pipeline),
//! * colour-keyed MeshBuilder quad (Cutout pipeline + exact RGB key),
//! * `AddFace2` double-sided panel (CullMode::None),
//! * zero-state `.animated` object (recursive assembly),
//! * a `Track.Beacon` with `StructureIndex = -1` (procedural balise marker).
//!
//! It renders offscreen, checks zero wgpu validation errors, asserts non-background
//! pixels, and verifies pixel-ray → BVH → exact local Möller–Trumbore picking at
//! 45 km against known world-space target centres.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use bve_core::{RailIndex, RouteDocument};
use bve_editor::asset::{load_assets_blocking, AssetLibrary};
use bve_editor::camera::{track_follow_pose, TrackCameraState, TrackView};
use bve_editor::geom::Ray;
use bve_editor::headless::{analyze_frame, create_gpu_context};
use bve_editor::meshdata::PipelineClass;
use bve_editor::paths::LoadContext;
use bve_editor::picking::PickIndex;
use bve_editor::renderer::{FrameInput, RenderSettings, RouteRenderer, DEFAULT_DRAW_DISTANCE_M};
use bve_editor::scene::{EntityKind, RouteScene};
use glam::DVec3;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write_file(path: &Path, bytes: &[u8]) -> TestResult {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, bytes)?;
    Ok(())
}

/// Minimal uncompressed 24-bit BMP writer for the colour-key texture fixture.
fn write_checker_bmp(path: &Path, width: u32, height: u32, cell: u32) -> TestResult {
    let row_bytes = width * 3;
    let padded_row = row_bytes.div_ceil(4) * 4;
    let pixel_bytes = padded_row * height;
    let file_size = 54 + pixel_bytes;
    let mut bytes = Vec::with_capacity(file_size as usize);
    bytes.extend_from_slice(b"BM");
    bytes.extend_from_slice(&file_size.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&54_u32.to_le_bytes());
    bytes.extend_from_slice(&40_u32.to_le_bytes());
    bytes.extend_from_slice(&(width as i32).to_le_bytes());
    bytes.extend_from_slice(&(height as i32).to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&24_u16.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&pixel_bytes.to_le_bytes());
    bytes.extend_from_slice(&2835_i32.to_le_bytes());
    bytes.extend_from_slice(&2835_i32.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    // BMP rows are bottom-up; fill both orientations with the same checker so
    // the fixture is orientation-independent.
    for y in 0..height {
        let mut row = Vec::with_capacity(padded_row as usize);
        for x in 0..width {
            let magenta = ((x / cell) + (y / cell)) % 2 == 0;
            let (r, g, b) = if magenta {
                (255_u8, 0_u8, 255_u8)
            } else {
                (230_u8, 240_u8, 230_u8)
            };
            row.extend_from_slice(&[b, g, r]);
        }
        row.resize(padded_row as usize, 0);
        bytes.extend_from_slice(&row);
    }
    write_file(path, &bytes)
}

fn build_fixture(root: &Path) -> TestResult<PathBuf> {
    let opaque = concat!(
        "CreateMeshBuilder\n",
        "SetColor,245,205,90,255\n",
        "Cube,0.75,0.75,0.75\n",
    );
    write_file(&root.join("opaque.csv"), opaque.as_bytes())?;

    let animated_mesh = concat!(
        "CreateMeshBuilder\n",
        "SetColor,255,150,45,255\n",
        "Cube,0.8,0.8,0.8\n",
    );
    write_file(&root.join("anim_mesh.csv"), animated_mesh.as_bytes())?;
    write_file(
        &root.join("anim.animated"),
        b"[Object]\nPosition = 0, 0, 0\nStates = anim_mesh.csv\n",
    )?;

    let cutout = concat!(
        "CreateMeshBuilder\n",
        "LoadTexture,cutout.bmp\n",
        "SetDecalTransparentColor,255,0,255\n",
        "AddVertex,-2.5,-1.5,0\n",
        "AddVertex,-2.5,1.5,0\n",
        "AddVertex,2.5,1.5,0\n",
        "AddVertex,2.5,-1.5,0\n",
        "SetTextureCoordinates,0,0,1\n",
        "SetTextureCoordinates,1,0,0\n",
        "SetTextureCoordinates,2,1,0\n",
        "SetTextureCoordinates,3,1,1\n",
        "AddFace,0,1,2\n",
        "AddFace,0,2,3\n",
    );
    write_file(&root.join("cutout.csv"), cutout.as_bytes())?;
    write_checker_bmp(&root.join("cutout.bmp"), 32, 32, 4)?;

    let double_sided = concat!(
        "CreateMeshBuilder\n",
        "SetColor,80,160,255,255\n",
        "AddVertex,-2, -1.5, 0\n",
        "AddVertex,-2, 1.5, 0\n",
        "AddVertex,2, 1.5, 0\n",
        "AddVertex,2, -1.5, 0\n",
        "AddFace2,0,1,2,3\n",
    );
    write_file(&root.join("double.csv"), double_sided.as_bytes())?;

    // Track is straight/level for 45,002 m. Objects cluster around 45 km so a
    // cab camera at 44,988 m sees them a few metres ahead; the route origin is
    // still far away, exercising the f64 RTE path at the 45 km requirement.
    let route = concat!(
        "With Structure\n",
        ".FreeObj(0) opaque.csv\n",
        ".FreeObj(1) cutout.csv\n",
        ".FreeObj(2) double.csv\n",
        ".FreeObj(3) anim.animated\n",
        "With Track\n",
        "0\n",
        ".curve 0;0\n",
        "45000\n",
        ".freeobj 0;0;-8;2.2;;0;0;0\n",
        ".freeobj 0;1;-3.2;2.4;;0;0;0\n",
        ".freeobj 0;3;5.5;2.4;;0;0;0\n",
        ".beacon 7;-1;0;4660\n",
        "45002\n",
        ".freeobj 0;2;1.2;2.4;;0;0;0\n",
        ".curve 0;0\n",
    );
    let route_path = root.join("headless_route.csv");
    write_file(&route_path, route.as_bytes())?;
    Ok(route_path)
}

#[test]
fn headless_wgpu_multimaterial_render_and_picking_at_45km() -> TestResult {
    let tempdir = tempfile::tempdir()?;
    let route_path = build_fixture(tempdir.path())?;

    // ---- CPU scene + assets (before touching the GPU) ---------------------
    let document = RouteDocument::load(&route_path)?;
    let mut scene = RouteScene::build(&document)?;
    assert_eq!(scene.extent, 45_002.0);
    let context = LoadContext::from_document(&document);
    let results = load_assets_blocking(&scene.asset_keys, &context);
    let mut library = AssetLibrary::new();
    for result in results {
        library.insert(result);
    }
    assert_eq!(
        library.failed_count(),
        0,
        "asset load failures: {:?}",
        library.failed
    );
    let mut classes = HashSet::new();
    let mut texture_count = 0_usize;
    let mut double_sided_ranges = 0_usize;
    let mut animated_assets = 0_usize;
    for asset in library.assets.values() {
        if asset.stats.animated {
            animated_assets += 1;
        }
        texture_count += asset.textures.len();
        for part in &asset.parts {
            for submesh in &part.submeshes {
                classes.insert(submesh.material.class);
                if submesh.double_index_count > 0 {
                    double_sided_ranges += 1;
                }
            }
        }
    }
    assert!(classes.contains(&PipelineClass::Opaque));
    assert!(classes.contains(&PipelineClass::Cutout));
    assert_eq!(animated_assets, 1);
    assert!(double_sided_ranges > 0);
    assert_eq!(texture_count, 1);
    assert_eq!(library.failed_count(), 0);
    assert_eq!(library.warnings().count(), 0, "unexpected asset warnings");
    scene.refresh_bounds(&library);

    let beacon_entity = scene
        .entities_of_kind(EntityKind::Beacon)
        .next()
        .ok_or("beacon entity missing")?;
    assert_eq!(beacon_entity.track_pos, 45_000.0);
    assert_eq!(
        beacon_entity.beacon.as_ref().map(|info| info.structure),
        Some(-1)
    );
    assert!(!beacon_entity.procedural.is_empty());

    // ---- Headless GPU device (must run on this machine; skip only if no adapter)
    let gpu = match create_gpu_context() {
        Ok(gpu) => gpu,
        Err(error) => {
            eprintln!("SKIP headless GPU test: no usable wgpu adapter: {error}");
            return Ok(());
        }
    };
    println!("headless GPU adapter: {}", gpu.adapter_summary);
    let validation_scope = gpu
        .device
        .push_error_scope(eframe::wgpu::ErrorFilter::Validation);

    let mut renderer = RouteRenderer::new(&gpu.device, &gpu.queue);
    let width = 960_u32;
    let height = 540_u32;
    assert!(renderer.ensure_target(width, height));
    let upload = renderer.upload_all(&library);
    assert_eq!(upload.assets_uploaded, library.loaded_count());
    assert_eq!(renderer.failed_texture_count(), 0);
    assert!(renderer.gpu_mesh_count() >= 4);

    let pose = track_follow_pose(
        &scene.spline,
        &TrackCameraState {
            track_pos: 44_988.0,
            rail: RailIndex(0),
            view: TrackView::Cab,
        },
        60.0_f64.to_radians(),
        0.15,
        120_000.0,
    )
    .ok_or("track-follow camera failed")?;
    let settings = RenderSettings {
        draw_distance_m: DEFAULT_DRAW_DISTANCE_M,
        visibility: bve_editor::scene::VisibilitySettings {
            show_grid: false,
            ..bve_editor::scene::VisibilitySettings::default()
        },
        ..RenderSettings::default()
    };
    let input = FrameInput {
        scene: &scene,
        library: &library,
        pose: &pose,
        settings: &settings,
        selected_entity: Some(beacon_entity.id),
    };
    let stats = renderer.render(&input);
    // Only the two rail blocks around 45 km are within the camera frustum;
    // earlier blocks are behind the cab camera. The full-route alignment line
    // remains visible regardless of draw distance.
    assert!(
        stats.visible_instances >= 6,
        "too few visible instances: {stats:?}"
    );
    assert!(
        stats.rail_fallbacks >= 2,
        "rail fallback ribbons missing: {stats:?}"
    );
    assert!(stats.draw_calls > 0);
    assert!(stats.visible_placements >= 4);
    let rgba = renderer
        .read_target_rgba()
        .map_err(|error| format!("readback failed: {error}"))?;
    let gpu_error = pollster::block_on(validation_scope.pop());
    assert!(gpu_error.is_none(), "wgpu validation error: {gpu_error:?}");

    let pixels = analyze_frame(&rgba, width, height, settings.clear_color);
    assert!(
        pixels.has_content(),
        "frame has too little content: {pixels:?}"
    );
    assert!(
        pixels.coverage > 0.02,
        "expected substantial on-screen geometry, coverage {}",
        pixels.coverage
    );
    assert!(
        pixels.distinct_buckets >= 5,
        "expected multiple material colors, got {} buckets",
        pixels.distinct_buckets
    );
    let expected_bg = bve_editor::headless::expected_clear_bytes(settings.clear_color);
    let mid = ((height as usize / 2) * width as usize + width as usize / 2) * 4;
    assert_ne!(
        &rgba[mid..mid + 3],
        &expected_bg[..3],
        "center pixel should be covered by geometry or overlays"
    );

    // ---- f64 two-level ray picking at 45 km --------------------------------
    let pick_index = PickIndex::build(&scene, &library);
    assert!(!pick_index.is_empty());
    let viewport = glam::DVec2::new(f64::from(width), f64::from(height));
    let camera = pose.position;
    let max_distance = 120_000.0;

    // 1. Pixel ray through the known AddFace2 panel centre.
    let double_target = DVec3::new(1.2, 2.4, 45_002.0);
    let pixel = pose
        .world_point_to_pixel(double_target, viewport)
        .ok_or("double panel target was not projectable")?;
    let ray = pose.pixel_ray(pixel, viewport).ok_or("pixel ray failed")?;
    let hit = pick_index
        .pick(&ray, &scene, &library, &settings.visibility, max_distance)
        .ok_or("pixel ray did not pick the AddFace2 panel")?;
    let hit_label = &scene
        .entity(hit.entity)
        .ok_or("picked entity missing")?
        .label;
    assert!(
        hit_label.contains("FreeObj #2"),
        "expected AddFace2 panel, picked {hit_label}"
    );
    assert!(
        (hit.point - double_target).length() < 2.0e-3,
        "45 km hit point error {} m at {:.1} km",
        (hit.point - double_target).length(),
        camera.z / 1000.0
    );
    let expected_distance = (double_target - camera).length();
    assert!(
        (hit.distance - expected_distance).abs() < 2.0e-3,
        "distance mismatch: {} vs {expected_distance}",
        hit.distance
    );

    // 2. Direct world ray to the opaque cube ahead; allow a little slack because
    // the target is its centre, behind the front face.
    let opaque_center = DVec3::new(-8.0, 2.2, 45_000.0);
    let opaque_ray = Ray::new(camera, opaque_center - camera).ok_or("opaque ray failed")?;
    let opaque_hit = pick_index
        .pick(
            &opaque_ray,
            &scene,
            &library,
            &settings.visibility,
            max_distance,
        )
        .ok_or("opaque ray did not pick the cube")?;
    let opaque_entity = scene
        .entity(opaque_hit.entity)
        .ok_or("opaque entity missing")?;
    assert!(
        opaque_entity.label.contains("FreeObj #0"),
        "expected opaque cube, picked {}",
        opaque_entity.label
    );
    assert!(opaque_hit.distance <= (opaque_center - camera).length() + 1.0e-6);
    assert!(
        (opaque_hit.point - opaque_center).length() < 1.2,
        "opaque hit should be on the cube front: {:?}",
        opaque_hit.point
    );

    // 3. Animated assembly mesh picking (same world anchor, transformed part).
    let animated_center = DVec3::new(5.5, 2.4, 45_000.0);
    let animated_ray = Ray::new(camera, animated_center - camera).ok_or("animated ray failed")?;
    let animated_hit = pick_index
        .pick(
            &animated_ray,
            &scene,
            &library,
            &settings.visibility,
            max_distance,
        )
        .ok_or("animated ray did not pick the animated cube")?;
    let animated_entity = scene
        .entity(animated_hit.entity)
        .ok_or("animated entity missing")?;
    assert!(
        animated_entity.label.contains("FreeObj #3"),
        "expected animated object, picked {}",
        animated_entity.label
    );
    assert_eq!(
        animated_hit.hit_kind,
        bve_editor::picking::PickHitKind::Asset
    );

    // 4. Procedural beacon balise at exactly 45,000 m (StructureIndex = -1).
    let beacon_target = DVec3::new(0.0, 0.12, 45_000.0);
    let beacon_ray = Ray::new(camera, beacon_target - camera).ok_or("beacon ray failed")?;
    let beacon_hit = pick_index
        .pick(
            &beacon_ray,
            &scene,
            &library,
            &settings.visibility,
            max_distance,
        )
        .ok_or("beacon ray did not pick the procedural balise")?;
    let picked_beacon = scene
        .entity(beacon_hit.entity)
        .ok_or("picked beacon entity missing")?;
    assert_eq!(picked_beacon.kind, EntityKind::Beacon);
    assert_eq!(
        beacon_hit.hit_kind,
        bve_editor::picking::PickHitKind::Marker
    );
    assert_eq!(picked_beacon.track_pos, 45_000.0);
    assert!(
        (beacon_hit.point - beacon_target).length() < 1.0,
        "beacon marker hit far from target: {:?}",
        beacon_hit.point
    );

    // 5. A miss ray must return None rather than a false positive.
    let miss_ray =
        Ray::new(camera, DVec3::new(0.0, 40.0, 45_000.0) - camera).ok_or("miss ray failed")?;
    assert!(pick_index
        .pick(
            &miss_ray,
            &scene,
            &library,
            &settings.visibility,
            max_distance
        )
        .is_none());

    Ok(())
}

#[test]
fn gamma_daylight_modulates_even_white_emission() -> TestResult {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    write_checker_bmp(&root.join("panel.bmp"), 2, 2, 2)?;
    for (id, emission) in [0, 255].iter().enumerate() {
        fs::write(
            root.join(format!("{id}.csv")),
            format!(
                "CreateMeshBuilder
AddVertex,-1,-1,0
AddVertex,1,-1,0
AddVertex,1,1,0
AddVertex,-1,1,0
AddFace2,0,1,2,3
LoadTexture,panel.bmp
SetColor,128,255,96
SetEmissiveColor,{emission},{emission},{emission}"
            ),
        )?;
    }
    let path = root.join("light.csv");
    fs::write(
        &path,
        "Light.Ambient 160;160;160
Light.Diffuse 0;0;0
With Structure
.FreeObj(0) 0.csv
.FreeObj(1) 1.csv
With Track
0
5
.FreeObj 0;0;-1;3
.FreeObj 0;1;1;3
25",
    )?;
    let doc = RouteDocument::load(path)?;
    let scene = RouteScene::build(&doc)?;
    let mut library = AssetLibrary::new();
    for asset in load_assets_blocking(&scene.asset_keys, &LoadContext::from_document(&doc)) {
        library.insert(asset);
    }
    let gpu = create_gpu_context()?;
    let mut renderer = RouteRenderer::new(&gpu.device, &gpu.queue);
    renderer.upload_all(&library);
    renderer.ensure_target(128, 64);
    let pose = bve_editor::camera::CameraPose::from_basis(
        DVec3::Y * 3.,
        DVec3::Z,
        DVec3::Y,
        0.7,
        0.1,
        500.,
    )
    .ok_or("camera")?;
    for (exposure, fullbright, expected) in [(1., false, 80), (1., true, 128), (0.5, false, 40)] {
        let settings = RenderSettings {
            alignment: false,
            exposure,
            fullbright,
            ..Default::default()
        };
        let _ = renderer.render(&FrameInput {
            scene: &scene,
            library: &library,
            pose: &pose,
            settings: &settings,
            selected_entity: None,
        });
        let rgba = renderer.read_target_rgba()?;
        for (x, red) in [(46, expected), (82, (128. * exposure) as u8)] {
            let i = (32 * 128 + x) * 4;
            assert!(
                rgba[i].abs_diff(red) <= 1 && rgba[i + 1] == 0,
                "expected {red}, got {:?}",
                &rgba[i..i + 4]
            );
        }
    }
    Ok(())
}

/// A cutout rail apron extends over another rail's slab. Both surfaces are
/// exactly coplanar, with the higher-index apron submitted last. Exercise
/// the production fragment shaders with a non-discarded ballast texel.
#[test]
fn slab_and_steel_win_coplanar_ballast_at_near_and_far_depths() -> TestResult {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    write_checker_bmp(&root.join("ballast.bmp"), 2, 2, 2)?;
    let quad = |left: f64, right: f64, y: f64, material: &str| {
        format!(
            "CreateMeshBuilder
AddVertex,{left},{y},0
AddVertex,{right},{y},0
AddVertex,{right},{y},25
AddVertex,{left},{y},25
AddFace2,0,1,2,3
{material}
"
        )
    };
    let gravel = "LoadTexture,ballast.bmp\nSetDecalTransparentColor,0,255,0";
    let steel = "SetColor,10,40,235";
    // Reusing the steel material after the slab must not pull the last
    // builder ahead of it. The left strip is coplanar, the right is raised.
    let slab = quad(-1., 1., -0.1, steel)
        + &quad(-1.6, 1.6, 0., "SetColor,140,140,140")
        + &quad(-0.85, -0.65, 0., steel)
        + &quad(0.65, 0.85, 0.05, steel);
    fs::write(root.join("slab.csv"), slab)?;
    fs::write(root.join("apron.csv"), quad(-6., 1., 0., gravel))?;
    fs::write(root.join("fill.csv"), quad(1.65, 1.85, 0., gravel))?;
    fs::write(root.join("dike.csv"), quad(-2., 2., 0., gravel))?;
    let path = root.join("test.csv");
    fs::write(
        &path,
        "With Structure
.Rail(0) slab.csv
.Rail(1) apron.csv
.CrackR(1) fill.csv
.DikeR(1) dike.csv
With Track
0, .RailType 0;0, .Rail 1;4;0;1, .Dike 0;1;1, .Crack 0;1;1
25, .RailEnd 1",
    )?;
    let doc = RouteDocument::load(path)?;
    let scene = RouteScene::build(&doc)?;
    let mut library = AssetLibrary::new();
    for asset in load_assets_blocking(&scene.asset_keys, &LoadContext::from_document(&doc)) {
        library.insert(asset);
    }
    let mesh = |kind, rail| {
        let p = scene.placements.iter().find(|p| {
            let e = &scene.entities[p.entity];
            e.kind == kind && e.rail == rail
        })?;
        library.get(&p.asset)?.parts.first()?.submeshes.first()
    };
    assert_eq!(
        mesh(EntityKind::Rail, 0).ok_or("slab")?.material.class,
        PipelineClass::Opaque
    );
    assert_eq!(
        mesh(EntityKind::Rail, 1).ok_or("apron")?.material.class,
        PipelineClass::Cutout
    );
    let strip = mesh(EntityKind::Crack, 0).ok_or("crack")?;
    assert!((strip.bounds.min.x - 1.65).abs() < 1e-9 && (strip.bounds.max.x - 2.35).abs() < 1e-9);

    let gpu = create_gpu_context()?;
    let mut renderer = RouteRenderer::new(&gpu.device, &gpu.queue);
    renderer.upload_all(&library);
    renderer.ensure_target(256, 128);
    let settings = RenderSettings {
        fullbright: true,
        alignment: false,
        draw_distance_m: 3000.,
        ..Default::default()
    };
    for distance in [10_f64, 100., 1000., 3000.] {
        // Keep the footprint constant so both steel strips remain resolvable.
        let pose = bve_editor::camera::CameraPose::from_basis(
            DVec3::new(0., distance, 12.5),
            -DVec3::Y,
            DVec3::Z,
            2. * (1.6 / distance).atan(),
            0.08,
            120_000.,
        )
        .ok_or("camera")?;
        let _ = renderer.render(&FrameInput {
            scene: &scene,
            library: &library,
            pose: &pose,
            settings: &settings,
            selected_entity: None,
        });
        let rgba = renderer.read_target_rgba()?;
        for y in 4..124 {
            for x in 52..204 {
                let i = (y * 256 + x) * 4;
                let rgb = &rgba[i..i + 3];
                let offset = ((x as f64 + 0.5 - 128.) / 40.).abs();
                if (offset - 0.75).abs() < 0.08 {
                    assert_eq!(rgb, [10, 40, 235], "steel at {distance}m ({x},{y})");
                } else if offset < 1.55 && (offset - 0.75).abs() > 0.12 {
                    assert_eq!(rgb, [140, 140, 140], "slab at {distance}m ({x},{y})");
                } else if offset > 1.67 {
                    assert_eq!(rgb, [255, 0, 255], "ballast at {distance}m ({x},{y})");
                }
            }
        }
    }
    // Oblique views exercise depth interpolation over different triangles.
    // Aim the centre scanline at the middle of the slab and check every
    // interior texel away from the two raised rails.
    for distance in [12_f64, 150., 1500., 3000.] {
        let forward = DVec3::new(0., -0.35, 1.).normalize();
        let pose = bve_editor::camera::CameraPose::from_basis(
            DVec3::Z * 12.5 - forward * distance,
            forward,
            DVec3::Y,
            2. * (1.6 / distance).atan(),
            0.08,
            120_000.,
        )
        .ok_or("oblique camera")?;
        let _ = renderer.render(&FrameInput {
            scene: &scene,
            library: &library,
            pose: &pose,
            settings: &settings,
            selected_entity: None,
        });
        let rgba = renderer.read_target_rgba()?;
        for y in 60..68 {
            for x in 68..188 {
                let i = (y * 256 + x) * 4;
                let offset = ((x as f64 + 0.5 - 128.) / 40.).abs();
                if (offset - 0.75).abs() > 0.17 {
                    assert_eq!(
                        &rgba[i..i + 3],
                        [140, 140, 140],
                        "oblique {distance}m ({x},{y})"
                    );
                }
            }
        }
    }
    Ok(())
}
