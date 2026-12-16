//! Preview metadata only. Original mesh vertices, pick geometry and source files stay rigid.
use crate::{
    geom::Aabb,
    scene::{Entity, EntityKind, RouteScene},
};
use bve_core::TrackPos;
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct OriginalCurves(HashMap<u64, f64>);

impl OriginalCurves {
    pub fn capture(scene: &RouteScene) -> Self {
        Self(
            scene
                .spline
                .samples()
                .iter()
                .map(|sample| (sample.track_pos.0.to_bits(), sample.radius.0))
                .collect(),
        )
    }

    // Only preview changed blocks. Reverting an edit or undoing it restores rigid placement.
    pub fn preview(&self, scene: &RouteScene, entity: &Entity, bounds: Aabb) -> [f32; 2] {
        if entity.kind != EntityKind::Rail
            || entity.rail != 0
            || bounds.min.x >= 0.
            || (bounds.min.x + bounds.max.x).abs() > 0.001
            || bounds.min.z.abs() > 0.01
            || (bounds.max.z - scene.block_length).abs() > 0.01
        {
            return [0.; 2];
        }
        let Some(sample) = scene.spline.follow(TrackPos(entity.track_pos)) else {
            return [0.; 2];
        };
        if sample.curvature == 0.
            || self.0.is_empty()
            || self.0.get(&entity.track_pos.to_bits()) == Some(&sample.radius.0)
        {
            return [0.; 2];
        }
        [sample.curvature as f32, scene.block_length as f32]
    }
}

#[test]
fn rigid_jobs_and_signed_shader_midpoints() -> anyhow::Result<()> {
    use anyhow::Context;
    use glam::DVec3;
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("rail.b3d"), "[MeshBuilder]\n")?;
    let scene = |r: f64| -> anyhow::Result<_> {
        let doc = bve_core::RouteDocument::from_text(dir.path().join("route.csv"),
        &format!("With Structure\n.Rail(0) rail.b3d\n.WallL(0) rail.b3d\n.DikeR(0) rail.b3d\nWith Track\n0,.Rail 2;4;0;0,.Wall 0;-1;0,.Dike 0;1;0,.Curve {r},.Pitch 32\n25,.Curve {}\n50,.Curve {r}\n100,.Curve 0", -r))?;
        RouteScene::build(&doc)
    };
    let original = OriginalCurves::capture(&scene(0.)?);
    let bounds = Aabb::from_corners(DVec3::NEG_X, DVec3::new(1., 1., 25.));
    for r in [-300., 300.] {
        let scene = scene(r)?;
        assert_eq!(scene.asset_keys.len(), 1);
        assert!(scene.placements.len() >= 12);
        let unchanged = OriginalCurves::capture(&scene);
        for p in &scene.placements {
            let e = &scene.entities[p.entity];
            assert_eq!(unchanged.preview(&scene, e, bounds), [0.; 2]);
            let [k, length] = original.preview(&scene, e, bounds);
            if e.kind != EntityKind::Rail || e.rail != 0 {
                assert_eq!(k, 0.);
                continue;
            }
            if e.track_pos >= 100. {
                continue;
            }
            let midpoint = scene
                .spline
                .follow(TrackPos(e.track_pos + 12.5))
                .context("midpoint")?;
            let half = (p.world.z_axis.x.hypot(p.world.z_axis.z) as f32) * length * 0.5;
            let x = -k * half * half / (1. + (1. - (half * k).powi(2)).sqrt());
            assert!(x as f64 * midpoint.radius.0 < 0.);
            assert!(
                p.world
                    .transform_point3(DVec3::new(x as f64, 0., 12.5))
                    .distance(midpoint.world_position)
                    < 0.001
            );
            assert_eq!(
                original.preview(&scene, e, bounds.expanded(DVec3::X * 1.1)),
                [0.; 2]
            );
        }
    }
    Ok(())
}

#[test]
fn gpu_rail_midpoint_tracks_the_spline_and_invalidates_paused_views() -> anyhow::Result<()> {
    use crate::{
        asset::{load_assets_blocking, AssetLibrary},
        camera::CameraPose,
        paths::LoadContext,
        renderer::{FrameInput, RenderSettings, RouteRenderer},
    };
    use anyhow::Context;
    use glam::DVec3;
    let dir = tempfile::tempdir()?;
    // The red centre marker is 4 cm wide. The two end markers establish
    // the full block's bounds, outside the top-down camera's field of view.
    let mut mesh = String::from("CreateMeshBuilder\nSetColor,255,0,0\n");
    for (i, z) in [0., 12.48, 24.96].into_iter().enumerate() {
        for (x, dz) in [(-0.02, 0.), (0.02, 0.), (0.02, 0.04), (-0.02, 0.04)] {
            mesh.push_str(&format!("AddVertex,{x},0,{}\n", z + dz));
        }
        let n = i * 4;
        mesh.push_str(&format!("AddFace2,{n},{},{},{}\n", n + 1, n + 2, n + 3));
    }
    std::fs::write(dir.path().join("marker.csv"), mesh)?;
    let doc = |radius: i32| {
        bve_core::RouteDocument::from_text(
        dir.path().join("route.csv"),
        &format!("With Structure\n.Rail(0) marker.csv\nWith Track\n0,.Curve {radius}\n25,.Curve 0\n50")
    )
    };
    let original = doc(0)?;
    let baseline = RouteScene::build(&original)?;
    let gpu = crate::headless::create_gpu_context()?;
    let mut renderer = RouteRenderer::new(&gpu.device, &gpu.queue);
    renderer.original_curves = OriginalCurves::capture(&baseline);
    let mut library = AssetLibrary::new();
    for result in load_assets_blocking(&baseline.asset_keys, &LoadContext::from_document(&original))
    {
        library.insert(result);
    }
    renderer.upload_all(&library);
    renderer.ensure_target(1536, 768);
    for radius in [-300, 300] {
        let mut scene = RouteScene::build(&doc(radius)?)?;
        scene.refresh_bounds(&library);
        let world = scene.placements.first().context("primary rail")?.world;
        let centre = world.transform_point3(DVec3::Z * 12.5);
        let pose = CameraPose::from_basis(
            centre + DVec3::Y,
            DVec3::NEG_Y,
            world.z_axis.truncate(),
            0.7,
            0.1,
            100.,
        )
        .context("camera")?;
        let midpoint = scene
            .spline
            .follow(TrackPos(12.5))
            .context("spline")?
            .world_position;
        renderer.invalidate_view();
        for enabled in [false, true] {
            let settings = RenderSettings {
                smooth_straight: enabled,
                alignment: false,
                fullbright: true,
                sky: false,
                ..Default::default()
            };
            let input = FrameInput {
                scene: &scene,
                library: &library,
                pose: &pose,
                settings: &settings,
                selected_entity: None,
            };
            assert!(renderer.paused_frame(&input).is_some());
            assert!(renderer.paused_frame(&input).is_none());
            let data = renderer.read_target_rgba().map_err(anyhow::Error::msg)?;
            let mut sum = 0.;
            let mut count = 0.;
            for (i, rgba) in data.chunks_exact(4).enumerate() {
                if rgba[0] > 200 && rgba[1] < 20 && rgba[2] < 20 {
                    sum += (i % 1536) as f64 + 0.5;
                    count += 1.;
                }
            }
            assert!(count > 100.);
            let x = (sum / count - 768.) * (0.35_f64).tan() / 384.;
            let expected = if enabled {
                (midpoint - centre).dot(pose.right)
            } else {
                0.
            };
            assert!(
                (x - expected).abs() < 0.001,
                "radius {radius}, enabled {enabled}: {x} vs {expected}"
            );
        }
    }
    Ok(())
}
