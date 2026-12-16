mod support;

use std::fs;
use std::path::{Path, PathBuf};

use bve_core::assets::AssetKind;
use bve_core::encoding::{decode_bytes_auto, encode_text, TextEncoding};
use bve_core::{
    BackgroundIndex, CoreError, RouteDocument, RouteLoadOptions, SignalIndex, StructureId,
    StructureKind,
};
use support::{require, TempDir, TestResult};

fn write_bytes(directory: &Path, relative: &str, bytes: &[u8]) -> TestResult<PathBuf> {
    let path = directory.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, bytes)?;
    Ok(path)
}

fn station_node(document: &RouteDocument, name: &str) -> TestResult<bve_core::CstNodeId> {
    let station = require(
        document
            .index()
            .stations
            .iter()
            .find(|station| station.name == name),
        "station should be indexed",
    )?;
    Ok(station.origin.node)
}

#[test]
fn legacy_route_and_include_encodings_round_trip_and_patch_in_original_encoding() -> TestResult {
    let temp = TempDir::new("legacy-encoding")?;
    let route_dir = temp.path().join("Railway/Route/Legacy");

    let root_text = concat!(
        "With Options\r\n",
        ".BlockLength 50\r\n",
        "With Route\r\n",
        ".Gauge 1067\r\n",
        "$Include(inc\\part.csv)\r\n",
        "With Track\r\n",
        "0, Track.Sta 香港站; 0; 0; 0; B; 0; ATS; ; 15; 100\r\n",
        "1, Track.Sta $Chr(28207)站; 0; 0; 0; B; 0; ATS; ; 15; 100\r\n",
        "; a Big5 comment with 香港 characters\r\n",
    );
    let include_text = concat!(
        "10, Track.Sta 東京駅; 0; 0; 0; B; 0; ATS; ; 15; 100\r\n",
        "; a Shift-JIS comment with 東海道 characters\r\n",
    );
    let root_bytes = encode_text(root_text, TextEncoding::Big5)?;
    let include_bytes = encode_text(include_text, TextEncoding::ShiftJis)?;
    let route_path = write_bytes(temp.path(), "Railway/Route/Legacy/route.csv", &root_bytes)?;
    let include_path = write_bytes(
        temp.path(),
        "Railway/Route/Legacy/inc/part.csv",
        &include_bytes,
    )?;
    assert!(!root_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));

    let document = RouteDocument::load(&route_path)?;
    assert_eq!(
        document
            .file(document.root_id())
            .map(|file| file.encoding()),
        Some(TextEncoding::Big5)
    );
    let include_file = require(
        document
            .files()
            .find(|file| file.path().ends_with("part.csv")),
        "include file should be loaded",
    )?;
    assert_eq!(include_file.encoding(), TextEncoding::ShiftJis);

    assert_eq!(document.index().options.block_length.0, 50.0);
    assert_eq!(document.index().options.gauge.0, 1.067);
    let names = document
        .index()
        .stations
        .iter()
        .map(|station| station.name.as_str())
        .collect::<Vec<_>>();
    assert!(names.contains(&"香港站"));
    assert!(names.contains(&"港站"), "expanded $Chr: {names:?}");
    assert!(names.contains(&"東京駅"));

    // A no-op save writes the exact original bytes for both encodings.
    document.save_all()?;
    assert_eq!(fs::read(&route_path)?, root_bytes);
    assert_eq!(fs::read(&include_path)?, include_bytes);

    // Patch a station name with a Big5-representable value and save to a new
    // path. The output stays Big5, not silently converted to UTF-8.
    let mut document = RouteDocument::load(&route_path)?;
    let station = station_node(&document, "香港站")?;
    document.set_argument(station, 0, "九龍站")?;
    let patched_path = route_dir.join("patched-big5.csv");
    document.save_file(document.root_id(), &patched_path)?;
    let patched_bytes = fs::read(&patched_path)?;
    let decoded = decode_bytes_auto(&patched_bytes);
    assert_eq!(decoded.encoding, TextEncoding::Big5);
    assert!(decoded.text.contains("九龍站"));
    assert!(!decoded.text.contains("香港站"));
    assert!(decoded.text.contains("香港 characters"));

    // An introduced emoji is not representable in Big5: the original-encoding
    // save must fail rather than corrupt data, while explicit UTF-8 export
    // succeeds.
    document.set_argument(station, 0, "九龍站🚉")?;
    let failed_path = route_dir.join("should-not-exist.csv");
    let result = document.save_file(document.root_id(), &failed_path);
    assert!(
        matches!(result, Err(CoreError::Encoding { .. })),
        "unrepresentable save should fail with an encoding diagnostic"
    );
    assert!(!failed_path.exists());

    let utf8_path = route_dir.join("export-utf8.csv");
    document.save_file_utf8(document.root_id(), &utf8_path)?;
    let utf8_bytes = fs::read(&utf8_path)?;
    assert!(!utf8_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    let utf8_text = String::from_utf8(utf8_bytes.clone())?;
    assert!(utf8_text.contains("九龍站🚉"));
    assert!(utf8_text.contains("; a Big5 comment with 香港 characters"));

    // Explicit `RouteLoadOptions` works for a non-UTF-8 route as well.
    let explicit = RouteDocument::load_with_options(
        &route_path,
        RouteLoadOptions::default().with_encoding(TextEncoding::Big5),
    )?;
    assert_eq!(
        explicit
            .file(explicit.root_id())
            .map(|file| file.encoding()),
        Some(TextEncoding::Big5)
    );
    assert_eq!(explicit.index().stations.len(), 3);

    // The include remains untouched in Shift-JIS and its file bytes round-trip.
    document.save_file(include_file.id(), route_dir.join("part-copied.csv"))?;
    assert_eq!(fs::read(route_dir.join("part-copied.csv"))?, include_bytes);
    Ok(())
}

#[test]
fn shift_jis_root_autodetection_and_chr_scalar_decoding() -> TestResult {
    let temp = TempDir::new("sjis-route")?;
    let text = concat!(
        "With Track\r\n",
        "0, Track.Sta 新大阪駅$Chr(12414)$Chr(12391); 0; 0; 0; B; 0; ATS; ; 15; 100\r\n",
    );
    let bytes = encode_text(text, TextEncoding::ShiftJis)?;
    let path = write_bytes(temp.path(), "Railway/Route/Sjis/route.csv", &bytes)?;
    let document = RouteDocument::load(&path)?;
    assert_eq!(
        document
            .file(document.root_id())
            .map(|file| file.encoding()),
        Some(TextEncoding::ShiftJis)
    );
    assert_eq!(
        document
            .index()
            .stations
            .first()
            .map(|station| station.name.as_str()),
        Some("新大阪駅まで")
    );
    let encoded = document.encode_file(document.root_id(), TextEncoding::ShiftJis)?;
    assert_eq!(encoded, bytes);
    Ok(())
}

const STRUCTURE_CASES: &[(StructureKind, u32, &str, &str)] = &[
    (StructureKind::Rail, 0, "rail\\Track.b3d", "Rail/Track.B3D"),
    (
        StructureKind::FreeObj,
        1,
        "free/Objects/sign.csv",
        "free/objects/Sign.CSV",
    ),
    (StructureKind::WallL, 2, "wall/Left.b3d", "wall/left.B3D"),
    (StructureKind::WallR, 3, "wall/Right.b3d", "wall/right.B3D"),
    (StructureKind::DikeL, 4, "dike/Left.b3d", "dike/left.B3D"),
    (StructureKind::DikeR, 5, "dike/Right.b3d", "dike/right.B3D"),
    (StructureKind::FormL, 6, "form/Left.b3d", "form/left.B3D"),
    (StructureKind::FormR, 7, "form/Right.b3d", "form/right.B3D"),
    (
        StructureKind::FormCL,
        8,
        "form/CenterL.b3d",
        "form/centerl.B3D",
    ),
    (
        StructureKind::FormCR,
        9,
        "form/CenterR.b3d",
        "form/centerr.B3D",
    ),
    (StructureKind::RoofL, 10, "roof/Left.b3d", "roof/left.B3D"),
    (StructureKind::RoofR, 11, "roof/Right.b3d", "roof/right.B3D"),
    (
        StructureKind::RoofCL,
        12,
        "roof/CenterL.b3d",
        "roof/centerl.B3D",
    ),
    (
        StructureKind::RoofCR,
        13,
        "roof/CenterR.b3d",
        "roof/centerr.B3D",
    ),
    (
        StructureKind::CrackL,
        14,
        "crack/Left.b3d",
        "crack/left.B3D",
    ),
    (
        StructureKind::CrackR,
        15,
        "crack/Right.b3d",
        "crack/right.B3D",
    ),
    (
        StructureKind::Ground,
        16,
        "ground/Grass.b3d",
        "ground/grass.B3D",
    ),
    (
        StructureKind::Beacon,
        17,
        "beacon/Transponder.b3d",
        "beacon/transponder.B3D",
    ),
];

#[test]
fn asset_dictionaries_expose_all_structure_background_and_signal_entries() -> TestResult {
    let temp = TempDir::new("asset-dict")?;
    let route_dir = temp.path().join("Railway/Route/Assets");
    let object_root = temp.path().join("Railway/Object");
    let mut route_text = String::from("With Structure\r\n");

    for (kind, index, declared, actual) in STRUCTURE_CASES {
        route_text.push_str(&format!(
            ".{}({index})  {declared}\r\n",
            kind.command_suffix()
        ));
        write_bytes(&object_root, actual, b"model")?;
    }
    // A canonical `Structure.*.Load` form and an extensionless path exercise
    // both the modern syntax and `.b3d`/`.csv`/`.animated` fallback.
    route_text.push_str("Structure.Ground(20).Load ground\\EXTENSIONLESS\r\n");
    write_bytes(&object_root, "ground/Extensionless.b3d", b"model")?;
    // Route-directory fallback: this file is not in Railway/Object.
    route_text.push_str(".Beacon(21) local/LocalBeacon.b3d\r\n");
    write_bytes(&route_dir, "local/LocalBeacon.b3d", b"model")?;
    // Deliberately missing asset remains in the dictionary with exists=false.
    route_text.push_str(".Ground(99) ground\\Missing.b3d\r\n");
    route_text.push_str("Texture.Background(0) backgrounds\\Sky.PNG\r\n");
    write_bytes(&object_root, "backgrounds/Sky.PNG", b"image")?;
    route_text.push_str("Structure.Background(1).Load backgrounds\\Night.PNG\r\n");
    write_bytes(&object_root, "backgrounds/Night.PNG", b"image")?;
    route_text.push_str("Track.Back(2).Load backgrounds\\Dawn.PNG\r\n");
    write_bytes(&object_root, "backgrounds/Dawn.PNG", b"image")?;
    route_text.push_str("Track.Back 0\r\n");
    route_text.push_str("Signal(1).Load Signals\\Animated.animated\r\n");
    write_bytes(&object_root, "signals/Animated.Animated", b"animated")?;
    route_text.push_str("Signal(2).Load signals\\Legacy; signals\\LegacyGlow\r\n");
    write_bytes(&object_root, "signals/Legacy.b3d", b"model")?;
    write_bytes(&object_root, "signals/LegacyGlow.b3d", b"model")?;
    route_text.push_str("Signal(3).Load signals\\NoGlow.b3d\r\n");
    write_bytes(&object_root, "signals/NoGlow.b3d", b"model")?;

    let route_path = write_bytes(
        temp.path(),
        "Railway/Route/Assets/route.csv",
        route_text.as_bytes(),
    )?;
    let document = RouteDocument::load(&route_path)?;
    let assets = &document.index().assets;

    for (kind, index, _, actual) in STRUCTURE_CASES {
        let entry = require(
            assets.structure(*kind, StructureId(i32::try_from(*index)?)),
            "structure entry should exist",
        )?;
        assert!(entry.exists, "{kind:?} should resolve");
        assert_eq!(entry.kind, AssetKind::Structure(*kind));
        assert!(
            entry.resolved_path.ends_with(Path::new(actual)),
            "{kind:?} resolved to {:?}, expected suffix {actual}",
            entry.resolved_path
        );
        let resolved = require(
            document
                .index()
                .resolve_structure(*kind, StructureId(i32::try_from(*index)?)),
            "existing structure should resolve",
        )?;
        assert_eq!(resolved, entry.resolved_path);
    }

    let extensionless = require(
        assets.structure(StructureKind::Ground, StructureId(20)),
        "extensionless ground",
    )?;
    assert!(extensionless.exists);
    assert!(extensionless
        .resolved_path
        .ends_with(Path::new("ground/Extensionless.b3d")));

    let local = require(
        assets.structure(StructureKind::Beacon, StructureId(21)),
        "route-relative beacon",
    )?;
    assert!(local.exists);
    assert!(local
        .resolved_path
        .ends_with(Path::new("local/LocalBeacon.b3d")));
    assert_eq!(
        local.resolved_path,
        std::fs::canonicalize(route_dir.join("local/LocalBeacon.b3d"))?
    );

    let missing = require(
        assets.structure(StructureKind::Ground, StructureId(99)),
        "missing ground remains listed",
    )?;
    assert!(!missing.exists);
    assert!(missing
        .resolved_path
        .starts_with(std::fs::canonicalize(&object_root)?));

    for index in 0..=2_u32 {
        let entry = require(
            assets.background(BackgroundIndex(index)),
            "background entry",
        )?;
        assert!(entry.exists, "background {index} should resolve");
        assert_eq!(entry.kind, AssetKind::Background);
    }
    assert_eq!(assets.entries().len(), 18 + 3 + 3 + 3);
    assert!(document
        .index()
        .resolve_background(BackgroundIndex(1))
        .is_some());

    let animated = require(assets.signal(SignalIndex(1)), "animated signal")?;
    assert!(animated.exists);
    assert_eq!(
        animated.signal_form,
        Some(bve_core::SignalAssetForm::AnimatedObject)
    );
    assert!(animated
        .resolved_path
        .ends_with(Path::new("signals/Animated.Animated")));

    let legacy = require(assets.signal(SignalIndex(2)), "legacy signal")?;
    assert!(legacy.exists);
    assert_eq!(
        legacy.signal_form,
        Some(bve_core::SignalAssetForm::LegacyLampTextures)
    );
    assert!(legacy
        .resolved_path
        .ends_with(Path::new("signals/Legacy.b3d")));
    assert_eq!(legacy.glow_exists, Some(true));
    assert!(legacy
        .glow_resolved_path
        .as_deref()
        .is_some_and(|path| path.ends_with(Path::new("signals/LegacyGlow.b3d"))));

    let no_glow = require(assets.signal(SignalIndex(3)), "lamp signal")?;
    assert_eq!(
        no_glow.signal_form,
        Some(bve_core::SignalAssetForm::LegacyLampTextures)
    );
    assert_eq!(no_glow.glow_declared_path, None);
    assert!(document.index().resolve_signal(SignalIndex(2)).is_some());

    assert!(document.asset_roots().object_roots().iter().any(|root| {
        root.to_string_lossy()
            .to_ascii_lowercase()
            .ends_with("railway\\object")
    }));

    // Explicit object-root override is respected and takes resolution priority.
    let explicit_root = temp.path().join("Railway/Object");
    let document = RouteDocument::load_with_options(
        &route_path,
        RouteLoadOptions::default().with_object_root(&explicit_root),
    )?;
    assert!(document
        .index()
        .resolve_structure(StructureKind::Rail, StructureId(0))
        .is_some());

    // No spurious entries from `Track.Back 0` selection or `.X` commands.
    assert!(document
        .index()
        .assets
        .entries()
        .iter()
        .all(|entry| !entry.declared_path.contains(".X")));
    Ok(())
}

#[test]
fn asset_declaration_errors_carry_file_and_line() -> TestResult {
    let temp = TempDir::new("asset-error")?;
    let path = write_bytes(
        temp.path(),
        "Railway/Route/Bad/route.csv",
        b"With Structure\r\n.Rail(0)\r\n",
    )?;
    let result = RouteDocument::load_strict(&path);
    match result {
        Err(CoreError::Syntax { path, line, .. }) => {
            assert_eq!(line, 2);
            assert!(path.ends_with("route.csv"));
        }
        other => {
            return Err(
                std::io::Error::other(format!("expected syntax error, got {other:?}")).into(),
            );
        }
    }
    Ok(())
}
