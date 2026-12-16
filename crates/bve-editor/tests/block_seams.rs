//! Check the same LH matrices used for GPU instances and CPU picking.
use std::{env, fs};

use anyhow::{Context, Result};
use bve_core::{IntegrationOptions, RailIndex, RouteDocument, TrackPos};
use bve_editor::scene::{EntityKind, RouteScene};
use glam::{DMat3, DMat4, DVec3};

fn placement(scene: &RouteScene, kind: EntityKind, rail: u32, pos: f64) -> Result<DMat4> {
    scene
        .placements
        .iter()
        .find_map(|placement| {
            let e = &scene.entities[placement.entity];
            (e.kind == kind && e.rail == rail && e.track_pos == pos).then_some(placement.world)
        })
        .with_context(|| format!("missing {kind:?} on rail {rail} at {pos}"))
}

fn joint(scene: &RouteScene, rail: u32, pos: f64) -> Result<f64> {
    let a = placement(scene, EntityKind::Rail, rail, pos)?;
    let b = placement(scene, EntityKind::Rail, rail, pos + 25.0)?;
    let end = a.transform_point3(DVec3::Z * 25.0);
    let error = end.distance(b.w_axis.truncate());
    assert!(error < 1e-6, "rail {rail} at {pos}: {error} m");
    let expected = scene
        .spline
        .secondary_rail_at(RailIndex(rail), TrackPos(pos + 25.0))
        .context("missing joint sample")?;
    assert!(end.distance(expected.world_position) < 1e-6);
    Ok(error)
}

#[test]
fn curved_pitched_and_diverging_blocks_meet_at_nominal_mesh_end() -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(
        dir.path().join("span.csv"),
        "CreateMeshBuilder\nAddVertex,0,0,0\nAddVertex,0,0,25\n",
    )?;
    let path = dir.path().join("route.csv");
    fs::write(
        &path,
        "With Structure
.Rail(0) span.csv
.WallL(0) span.csv
.DikeR(0) span.csv
.FormL(1) span.csv
.RoofL(1) span.csv
.CrackL(1) span.csv
.Ground(0) span.csv
.FreeObj(1) span.csv
Signal(1).Load span.csv
With Track
0
.curve 300;100
.pitch 30
.height 3
.ground 0
.rail 1;4;1;0
.wall 1;-1;0
.dike 1;1;0
.form 1;0;1;1
.crack 1;0;1
12.5
.freeobj 1;1;0;0;30;20;10
.sigf 1;0;0;0;30;20;10
25
.pitch 45
.rail 1;4.5;0.2;0
50
.rail 1;5;-0.6;0
75
.railend 1;5.5;-1.4
",
    )?;
    let scene = RouteScene::build(&RouteDocument::load(path)?)?;
    let theta = 25.0 / (300.0 * (1.0 + 0.03_f64.powi(2)).sqrt());
    let primary_end = DVec3::new(
        300.0 * (1.0 - theta.cos()),
        300.0 * theta * 0.03,
        300.0 * theta.sin(),
    );
    let right = |yaw: f64| DVec3::new(yaw.cos(), 0.0, -yaw.sin());
    let next_theta = 25.0 / (300.0 * (1.0 + 0.045_f64.powi(2)).sqrt());
    let secondary_end = primary_end + right(theta + 0.5 * next_theta) * 4.5 + DVec3::Y * 0.2;
    for (rail, expected) in [(0, primary_end), (1, secondary_end)] {
        joint(&scene, rail, 0.0)?;
        joint(&scene, rail, 25.0)?;
        let block = scene
            .spline
            .rail_block(RailIndex(rail), TrackPos(0.0))
            .context("block")?;
        assert!((block.basis.transpose() * block.basis).abs_diff_eq(DMat3::IDENTITY, 1e-12));
        assert!(block.basis.x_axis.y < 0.0);
        assert!(
            (block.start + block.basis.z_axis * block.start.distance(expected)).distance(expected)
                < 1e-6
        );
        let world = placement(&scene, EntityKind::Rail, rail, 0.0)?;
        assert!(world.transform_point3(DVec3::Z * 25.0).distance(expected) < 1e-6);
        let ribbon = scene
            .entities_of_kind(EntityKind::Rail)
            .find(|e| e.rail == rail && e.track_pos == 0.0)
            .context("rail")?
            .procedural
            .first()
            .context("ribbon")?;
        assert!(
            ribbon
                .world
                .transform_point3(DVec3::Z * 25.0)
                .distance(expected)
                < 1e-6
        );
    }
    // The -0.8 m change in relative height exceeds the first block's rise.
    // On the steeper second block both rails climb, at different rates.
    let first = placement(&scene, EntityKind::Rail, 1, 0.0)?;
    let second = placement(&scene, EntityKind::Rail, 1, 25.0)?;
    let main = placement(&scene, EntityKind::Rail, 0, 25.0)?;
    assert!(first.z_axis.y < 0.0 && second.z_axis.y > 0.0);
    assert!(((main.z_axis.y - second.z_axis.y) * 25.0 - 0.8).abs() < 1e-10);
    for kind in [
        EntityKind::Wall,
        EntityKind::Dike,
        EntityKind::Form,
        EntityKind::Roof,
        EntityKind::Crack,
    ] {
        let world = placement(&scene, kind, 1, 0.0)?;
        assert!(
            world
                .transform_point3(DVec3::Z * 25.0)
                .distance(secondary_end)
                < 1e-6
        );
    }
    let ground = placement(&scene, EntityKind::Ground, 0, 0.0)?;
    assert_eq!(ground.y_axis.truncate(), DVec3::Y);
    assert!(
        ground
            .transform_point3(DVec3::Z * 25.0)
            .distance(primary_end.with_y(-3.0))
            < 1e-6
    );
    for (kind, rail) in [(EntityKind::FreeObj, 1), (EntityKind::SigF, 0)] {
        let world = placement(&scene, kind, rail, 12.5)?;
        let sample = scene
            .spline
            .secondary_rail_at(RailIndex(rail), TrackPos(12.5))
            .context("sample")?;
        if rail == 1 {
            assert!((sample.offset.x.0 - 4.25).abs() < 1e-12);
            assert!((sample.offset.y.0 - 0.6).abs() < 1e-12);
        }

        // Independent intrinsic yaw, nose-up pitch and clockwise roll.
        let (sy, cy) = 30_f64.to_radians().sin_cos();
        let (sp, cp) = 20_f64.to_radians().sin_cos();
        let (sr, cr) = 10_f64.to_radians().sin_cos();
        let forward = DVec3::new(sy * cp, sp, cy * cp);
        let side = DVec3::new(cy, 0.0, -sy);
        let z = if rail == 0 {
            DVec3::new((0.5 * theta).sin(), 0.03, (0.5 * theta).cos()).normalize()
        } else {
            placement(&scene, EntityKind::Rail, rail, 0.0)?
                .z_axis
                .truncate()
                .normalize()
        };
        let start = placement(&scene, EntityKind::Rail, rail, 0.)?
            .w_axis
            .truncate();
        assert!(world.w_axis.truncate().distance(start + z * 12.5) < 1e-9);
        assert!(world.w_axis.truncate().distance(sample.world_position) > 0.1);
        let x = DVec3::Y.cross(z).normalize();
        let basis = DMat3::from_cols(x, z.cross(x), z);
        assert!(world.z_axis.truncate().distance(basis * forward) < 1e-10);
        assert!(
            world
                .x_axis
                .truncate()
                .distance(basis * (side * cr - forward.cross(side) * sr))
                < 1e-10
        );
    }
    Ok(())
}

#[test]
fn sparse_controls_and_same_joint_restart_keep_separate_endpoints() -> Result<()> {
    let doc = RouteDocument::from_text(
        "restart.csv",
        "With Track
0, .rail 1;2;0
55, .rail 1;4;1
75, .railend 1;5;2, .railstart 1;-7;0
100, .rail 1;-8;0
",
    )?;
    let spline = doc
        .index()
        .integrate(IntegrationOptions::to(TrackPos(100.0)))?;
    for (pos, x, y) in [
        (12.5, 2.0, 0.0),
        (37.5, 3.0, 0.5),
        (62.5, 4.5, 1.5),
        (75.0, -7.0, 0.0),
    ] {
        let sample = spline
            .secondary_rail_at(RailIndex(1), TrackPos(pos))
            .context("offset")?;
        assert_eq!(sample.world_position, DVec3::new(x, y, pos));
    }
    let block = spline
        .rail_block(RailIndex(1), TrackPos(50.0))
        .context("incoming")?;
    assert_eq!(block.end, DVec3::new(5.0, 2.0, 75.0));
    Ok(())
}

#[test]
fn east_rail_scene_joints() -> Result<()> {
    let Some(path) = env::var_os("BVE_EAST_RAIL_ROUTE") else {
        eprintln!("Set BVE_EAST_RAIL_ROUTE to enable the local East Rail check");
        return Ok(());
    };
    let scene = RouteScene::build(&RouteDocument::load(path)?)?;
    // LOW's first primary curve is beyond the station anchor. The third
    // reference image also shows the curved MKK platform at 34,625 m.
    for (start, end, rails) in [
        (4200, 4350, &[0][..]),
        (4275, 4350, &[1, 5]),
        (4450, 4625, &[0, 1, 5]),
        (28500, 28650, &[0, 1, 10, 11]),
        (34550, 34700, &[0, 1, 2]),
        (36950, 37100, &[0, 1, 15]),
        (36950, 36975, &[2]),
    ] {
        let mut max = 0.0_f64;
        for pos in (start..end).step_by(25) {
            for &rail in rails {
                max = max.max(joint(&scene, rail, f64::from(pos))?);
            }
        }
        eprintln!("{start}..{end} rails {rails:?}, max joint error {max:e} m");
    }
    // LOW's 541..555 and UNI's 641..655 are consecutive whole-block
    // modules. Select by structure ID so a sign cannot satisfy the check.
    for (start, id) in [(4275, 541), (22600, 641)] {
        let mut chain = Vec::new();
        for i in 0..15 {
            let pos = f64::from(start + i * 25);
            let module = scene
                .placements
                .iter()
                .find(|p| {
                    let e = &scene.entities[p.entity];
                    e.kind == EntityKind::FreeObj
                        && e.rail == 0
                        && e.track_pos == pos
                        && e.asset.as_ref().and_then(|a| a.index) == Some(id + i)
                })
                .with_context(|| format!("platform {pos}"))?;
            chain.push(module.world);
        }
        check_platform(&chain);
    }
    // Rail 7 reaches grade at 7425. No right-hand dike spans the trough.
    for (pos, y) in [
        (7300., -3.0625),
        (7325., -2.375),
        (7350., -1.6875),
        (7375., -1.),
        (7400., -0.3125),
        (7425., 0.),
        (7450., 0.),
    ] {
        let track = placement(&scene, EntityKind::Rail, 7, pos)?;
        assert!((track.w_axis.y - y).abs() < 1e-9);
        if pos < 7425. {
            joint(&scene, 7, pos)?;
            let sides: Vec<_> = scene
                .entities_of_kind(EntityKind::Dike)
                .filter(|e| e.track_pos == pos)
                .map(|e| (e.rail, e.label.starts_with("DikeL")))
                .collect();
            assert_eq!(sides, [(0, true)]);
        }
    }
    for (kind, rail, pos) in [
        (EntityKind::Wall, 0, 36975.0),
        (EntityKind::Wall, 1, 37000.0),
        (EntityKind::Dike, 1, 28500.0),
        (EntityKind::Crack, 0, 28550.0),
    ] {
        let span = placement(&scene, kind, rail, pos)?;
        let next = placement(&scene, EntityKind::Rail, rail, pos + 25.0)?;
        assert!(
            span.transform_point3(DVec3::Z * 25.0)
                .distance(next.w_axis.truncate())
                < 1e-6
        );
    }
    assert!(!scene
        .entities_of_kind(EntityKind::Crack)
        .any(|e| (36950.0..=37100.0).contains(&e.track_pos)));
    Ok(())
}

// A rigid 25 m straight module overhangs a 300 m arc's chord by 7.23 mm.
// Measure both the lateral step and the longitudinal overlap independently.
fn check_platform(chain: &[DMat4]) {
    let mut max_step = 0.0_f64;
    for pair in chain.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let gap = a.transform_point3(DVec3::Z * 25.) - b.w_axis.truncate();
        let step = gap.dot(a.x_axis.truncate()).abs();
        max_step = max_step.max(step);
        assert!(a.x_axis.y.abs() < 1e-12);
        assert!(step < 1e-6 && gap.length() < 0.008, "platform gap {gap:?}");
    }
    assert!(chain
        .windows(2)
        .any(|p| p[0].z_axis.distance(p[1].z_axis) > 0.01));
    eprintln!(
        "{} platform joints, max lateral step {max_step:e} m",
        chain.len() - 1
    );
}

#[test]
fn rigid_platform_modules_and_interior_sign_follow_the_same_chord() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let route = dir.path().join("platform.csv");
    fs::write(
        dir.path().join("deck.csv"),
        "CreateMeshBuilder\nAddVertex,0,0,0\nAddVertex,0,0,25\nAddVertex,2,0,25\nAddFace2,0,1,2",
    )?;
    for radius in [-300, 300] {
        fs::write(
            &route,
            format!(
                "With Structure
.FreeObj(1) deck.csv
With Track
0, .Curve {radius};100, .FreeObj 0;1
6, .FreeObj 0;1;2;1
25, .FreeObj 0;1
50, .FreeObj 0;1
75"
            ),
        )?;
        let scene = RouteScene::build(&RouteDocument::load(&route)?)?;
        let module = |pos| placement(&scene, EntityKind::FreeObj, 0, pos);
        let deck = module(0.)?;
        check_platform(&[deck, module(25.)?, module(50.)?]);
        assert!((deck.z_axis.z - (12.5 / f64::from(radius)).cos()).abs() < 1e-10);
        assert!(module(6.)?.abs_diff_eq(
            deck * DMat4::from_translation(DVec3::new(2., 1., 6.)),
            1e-10
        ));
    }
    Ok(())
}
