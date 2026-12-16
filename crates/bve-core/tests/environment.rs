use bve_core::{BackgroundIndex, RailIndex, RouteDocument, StructureId, StructureKind, TrackPos};
#[test]
fn pole_keys_and_lighting() -> Result<(), Box<dyn std::error::Error>> {
    let d = RouteDocument::from_text(
        "sample.csv",
        "With Structure
.Pole(0;3).Load simple.b3d
.Pole 2;3 portal.csv
.Pole(1; 3) span.b3d
With Texture
.Background(2) sky.bmp
.Background(2).X 4
.Background(2).Aspect 1
Light.Ambient(100;200;50)
Light.Diffuse 150;200;180
Light.Direction 90;0
With Track
0
.Back(2)
.Pole(0;0;1;50;3)
100
.PoleEnd 0",
    )?;
    let index = d.index();
    for (mode, file) in ["simple.b3d", "span.b3d", "portal.csv"].iter().enumerate() {
        assert_eq!(
            index
                .assets
                .structure(StructureKind::Pole(RailIndex(mode as u32)), StructureId(3))
                .ok_or("pole")?
                .declared_path,
            *file
        );
    }
    let env = &index.environment;
    assert_eq!(env.ambient, [100, 200, 50]);
    assert_eq!(env.diffuse, [150, 200, 180]);
    assert!(env.sun().distance(glam::DVec3::Y) < 1e-12);
    assert_eq!(env.backgrounds, [(TrackPos(0.), BackgroundIndex(2))]);
    assert_eq!(env.repetitions[&BackgroundIndex(2)], 4);
    assert!(env.preserve_aspect[&BackgroundIndex(2)]);
    let p = index.poles[0].spec.ok_or("spec")?;
    assert!(p.mirrored() && p.occurs_at(TrackPos(50.)) && !p.occurs_at(TrackPos(25.)));
    assert!(index.poles[1].spec.is_none());
    Ok(())
}
