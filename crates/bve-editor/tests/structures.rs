use bve_core::RouteDocument;
use bve_editor::{
    asset::{load_assets_blocking, AssetLibrary},
    paths::LoadContext,
    scene::{EntityKind, RouteScene},
};
use glam::DVec3;
use std::fs;

#[test]
fn diverging_fillers_and_mirrored_cantilevers() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::write(
        root.join("quad.csv"),
        "CreateMeshBuilder
AddVertex,0,0,0
AddVertex,1,0,0
AddVertex,1,0,25
AddVertex,0,0,25
AddVertex,1,0,12.5
AddFace,0,1,4
AddFace,0,4,2,3",
    )?;
    let path = root.join("route.csv");
    fs::write(
        &path,
        "With Structure
.Pole(0;1).Load quad.csv
.CrackR(1) quad.csv
.FormCR(1) quad.csv
With Track
0
.Curve 300;100
.Pitch 30
.Rail 1;4;0
.Crack 0;1;1
.Form 0;1;0;1
.Pole 0;0;-1;50;1
25
.Rail 1;5;0.5
.Pole 0;0;1;50;1
75
.PoleEnd 0
125",
    )?;
    let doc = RouteDocument::load(path)?;
    let scene = RouteScene::build(&doc)?;
    let mut lib = AssetLibrary::new();
    for a in load_assets_blocking(&scene.asset_keys, &LoadContext::from_document(&doc)) {
        lib.insert(a);
    }
    let entities = &scene.entities;
    let of_kind = |kind| {
        scene
            .placements
            .iter()
            .filter(move |p| entities[p.entity].kind == kind)
    };
    let poles = of_kind(EntityKind::Pole).collect::<Vec<_>>();
    assert_eq!(poles.len(), 2);
    assert_eq!(scene.entities[poles[1].entity].track_pos, 50.);
    assert!(poles[0].world.z_axis.y > 0. && poles[0].world.x_axis.y == 0.);
    let mesh = |p: &bve_editor::scene::Placement| {
        lib.get(&p.asset)
            .map(|a| &a.parts[0].submeshes[0])
            .ok_or_else(|| anyhow::anyhow!("missing part"))
    };
    let left = mesh(poles[0])?;
    let right = mesh(poles[1])?;
    assert_eq!(left.native_positions[1].x, -right.native_positions[1].x);
    assert_eq!(left.native_triangles[0], [0, 1, 4]);
    assert_eq!(right.native_triangles[0], [4, 1, 0]);
    for kind in [EntityKind::Crack, EntityKind::Form] {
        let mut items = of_kind(kind);
        let p = items.next().ok_or_else(|| anyhow::anyhow!("span"))?;
        assert!(items.next().is_none());
        let vertices = &mesh(p)?.native_positions;
        // Signed spacing changes from 4 to 5 metres. Only X moves,
        // even when the adjacent rail is both curved and climbing.
        assert_eq!(vertices[0], DVec3::ZERO);
        assert_eq!(vertices[1], DVec3::new(4., 0., 0.));
        assert_eq!(vertices[2], DVec3::new(5., 0., 25.));
        assert_eq!(vertices[4], DVec3::new(4.5, 0., 12.5));
    }
    Ok(())
}

#[test]
fn multi_track_poles_use_absolute_phase_and_main_horizontal_side() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("route.csv");
    fs::write(dir.path().join("portal.csv"), "CreateMeshBuilder")?;
    fs::write(
        &path,
        "With Structure
.Pole(1;2) portal.csv
With Track
0
.Pitch 30
.Rail 1;5;1
25
.Pole 1;1;1;49.98;2
50
.Rail 1;6;1
75
.Rail 1;7;2
100
.PoleEnd 1
125",
    )?;
    let doc = RouteDocument::load(path)?;
    let scene = RouteScene::build(&doc)?;
    let mut poles = scene
        .placements
        .iter()
        .filter(|p| scene.entities[p.entity].kind == EntityKind::Pole);
    let pole = poles
        .next()
        .ok_or_else(|| anyhow::anyhow!("missing portal"))?;
    assert!(poles.next().is_none());
    assert_eq!(scene.entities[pole.entity].track_pos, 50.);
    let rail = scene
        .spline
        .rail_block(bve_core::RailIndex(1), bve_core::TrackPos(50.))
        .ok_or_else(|| anyhow::anyhow!("missing rail"))?;
    let expected = rail.start - DVec3::X * 3.8 + rail.basis.z_axis * (50. / 49.98 - 1.);
    assert!(pole.world.w_axis.truncate().distance(expected) < 1e-9);
    assert!(pole.world.z_axis.truncate().distance(rail.basis.z_axis) < 1e-9);
    assert!(!doc.index().poles[0]
        .spec
        .ok_or_else(|| anyhow::anyhow!("missing pole spec"))?
        .mirrored());
    Ok(())
}

#[test]
fn wall_and_dike_updates_replace_direction_and_expire_with_the_rail() -> anyhow::Result<()> {
    let doc = RouteDocument::from_text(
        "runs.csv",
        "With Track
0, .Rail 4;5, .Dike 4;1;0, .Wall 4;0;0, .Dike 0;0;0, .Wall 0;0;0
25, .Dike 0;-1;0, .Wall 0;1;0, .RailEnd 4
50, .RailStart 4;7
75, .DikeEnd 0, .WallEnd 0
100, .RailEnd 4",
    )?;
    let scene = RouteScene::build(&doc)?;
    for (kind, side, initial) in [
        (EntityKind::Dike, "DikeL", 3),
        (EntityKind::Wall, "WallR", 4),
    ] {
        let entries = scene.entities_of_kind(kind).collect::<Vec<_>>();
        assert_eq!(entries.len(), initial + 2);
        for (e, pos) in entries[initial..].iter().zip([25., 50.]) {
            assert_eq!((e.rail, e.track_pos), (0, pos));
            assert!(e.label.starts_with(side));
        }
    }
    Ok(())
}

#[test]
fn left_filler_uses_first_quad_even_with_a_wider_secondary_builder() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::write(
        root.join("strip.csv"),
        "CreateMeshBuilder
AddVertex,-1.5,0.25,0
AddVertex,-2,0.25,0.05
AddVertex,-2,0.5,24.95
AddVertex,-1.5,0.5,25
AddFace2,0,1,2,3
CreateMeshBuilder
AddVertex,-1,0,0
AddVertex,-3,0,0
AddVertex,-3,0,25
AddVertex,-1,0,25
AddFace2,0,1,2,3",
    )?;
    let path = root.join("route.csv");
    fs::write(
        &path,
        "With Structure
.CrackL(1) strip.csv
With Track
0, .Curve -300;100, .Rail 1;-5;0, .Crack 0;1;1
25, .RailEnd 1;-6;-1, .RailStart 1;9;1
50, .RailEnd 1",
    )?;
    let doc = RouteDocument::load(path)?;
    let scene = RouteScene::build(&doc)?;
    let mut library = AssetLibrary::new();
    for asset in load_assets_blocking(&scene.asset_keys, &LoadContext::from_document(&doc)) {
        library.insert(asset);
    }
    let p = scene
        .placements
        .iter()
        .find(|p| scene.entities[p.entity].kind == EntityKind::Crack)
        .ok_or_else(|| anyhow::anyhow!("left filler"))?;
    let asset = library
        .get(&p.asset)
        .ok_or_else(|| anyhow::anyhow!("missing strip"))?;
    let points = &asset.parts[0].submeshes[0].native_positions;
    // Incoming signed spacing is -5 to -6, with a 1.5 m inset on each side.
    // The bevel and Y offsets stay exactly as authored in the local frame.
    assert_eq!(points[0], DVec3::new(-1.5, 0.25, 0.));
    assert!(points[1].abs_diff_eq(DVec3::new(-3.502, 0.25, 0.05), 1e-12));
    assert!(points[2].abs_diff_eq(DVec3::new(-4.498, 0.5, 24.95), 1e-12));
    assert_eq!(points[3], DVec3::new(-1.5, 0.5, 25.));
    Ok(())
}

#[test]
fn legacy_cycles_respect_rail_resets_and_absolute_ground_phase() -> anyhow::Result<()> {
    let doc = RouteDocument::from_text(
        "cycles.csv",
        "With Cycle
.Rail(7) 3;4;
.Ground(8) 5;6;
With Track
25,.RailStart 1;5;;7,.Ground 8
50,.Rail 1;6
75,.Rail 1;7
100,.RailType 1;7
125,.RailEnd 1",
    )?;
    assert!(doc.index().warnings.is_empty());
    let scene = RouteScene::build(&doc)?;
    let ids = |kind, rail| {
        scene
            .entities
            .iter()
            .filter(|e| e.kind == kind && e.rail == rail)
            .filter_map(|e| e.asset.as_ref()?.index)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(EntityKind::Rail, 1), [3, 4, 3, 3]);
    assert_eq!(ids(EntityKind::Ground, 0), [6, 5, 6, 5]);
    Ok(())
}
