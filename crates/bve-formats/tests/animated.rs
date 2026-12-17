//! Integration tests for the lossless `.animated` document model.

use std::fs;
use std::path::{Path, PathBuf};

use bve_core::encoding::{encode_text, TextEncoding};
use bve_formats::animated::{
    parse_animated, read_animated, read_animated_with_encoding, AnimatedBlock, AnimatedDocument,
    AnimatedSectionKind, FunctionKey,
};
use bve_formats::function::FunctionContext;
use bve_formats::FormatError;
use tempfile::tempdir;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// The physical lines of the main synthetic fixture (without terminators).
///
/// Line numbers used throughout these tests are one-based indices into this
/// list, so `SAMPLE_LINES[12]` is line 13.
fn sample_lines() -> Vec<&'static str> {
    vec![
        "; Animated assembly header comment",
        "; second comment line",
        "",
        "[Include]",
        "; placed depot props",
        "Position = 10.5, -2.25, 30",
        "depot/building.csv",
        "depot/sign.csv ; inline note",
        "UnknownKey = keep-me",
        "",
        "[Object]",
        "; first animated object",
        "  PoSiTiOn  =  1, 2, 3   ; first object position",
        "States = states/off.csv, states/on.csv ; two states",
        "statefunction = if[doors > 0.5, 1, 0] ; state formula",
        "TranslateXFunction = if[currentState == 1, 0.25 * value, -0.25 * value]",
        "TranslateYFunction = Value + Delta * 2",
        "TranslateZFunction = trackDistance / 2",
        "RotateXFunction = value + delta * speed[0]",
        "RotateYFunction = Min[value, 1] * Max[0.5, speed] + 2",
        "RotateZFunction = 1.5",
        "TextureShiftXFunction = Mod[value + 2.5, 1]",
        "TextureShiftYFunction = Floor[value * 2]",
        "TrackFollowerFunction = 0.5 * trackDistance + 1.25",
        "RefreshRate = 0.25",
        "TranslateXDirection = 1, 0, 0",
        "RotateZDamping = 2, 0.7",
        "TranslateXFunctionRPN = value 0.25 *",
        "StateFunctionRPN = doors 0.5 > 1 0 ?",
        "SomeUnknownKey = preserved text with = sign",
        "; trailing comment in block",
        "",
        "[Object]",
        "Position = 0, 0, 0",
        "States = one.csv",
        "StateFunction = 0",
        "RotateXFunction = -value",
        "RefreshRate = 0",
        "",
        "[Object]",
        "States = a.csv, b.csv",
        "StateFunction = Round[value]",
        "; object with missing Position and RefreshRate",
        "",
        "[Sound]",
        "FileName = sounds/click.wav",
        "Position = 0, 0, 0",
        "VolumeFunction = value * 0.5",
        "StateFunction = totally not validated as infix !!!",
        "",
        "[StateChangeSound]",
        "FileNames = a.wav, b.wav",
        "PlayOnShow = true",
        "",
        "[CustomSection]",
        "Key = value",
        "[AnotherUnknown]",
        "garbage without equals",
    ]
}

/// Joins lines with `ending`, optionally terminating the last line too.
fn join_lines(lines: &[&str], ending: &str, trailing: bool) -> String {
    let mut text = lines.join(ending);
    if trailing {
        text.push_str(ending);
    }
    text
}

/// The canonical LF fixture, with a final newline.
fn sample_lf() -> String {
    join_lines(&sample_lines(), "\n", true)
}

/// The LF fixture with all terminators converted to `ending`.
fn sample_with(ending: &str) -> String {
    join_lines(&sample_lines(), ending, true)
}

/// The raw text (with LF terminators) of a one-based inclusive line range.
fn sample_raw(first_line: usize, last_line: usize) -> String {
    let lines = sample_lines();
    let mut raw = lines[first_line - 1..last_line].join("\n");
    raw.push('\n');
    raw
}

/// Parses the canonical fixture, naming it `sample.animated`.
fn sample_document() -> Result<AnimatedDocument, Box<dyn std::error::Error>> {
    Ok(parse_animated(&sample_lf(), Path::new("sample.animated"))?)
}

/// Asserts that exactly one physical line changed and it changed as expected.
fn assert_only_line_changed(
    before: &str,
    after: &str,
    one_based_line: usize,
    old: &str,
    new: &str,
) {
    let before_lines: Vec<&str> = before.split_inclusive('\n').collect();
    let after_lines: Vec<&str> = after.split_inclusive('\n').collect();
    assert_eq!(
        before_lines.len(),
        after_lines.len(),
        "the patch changed the number of lines"
    );
    let changed: Vec<usize> = before_lines
        .iter()
        .zip(after_lines.iter())
        .enumerate()
        .filter_map(|(index, (old_line, new_line))| {
            if old_line == new_line {
                None
            } else {
                Some(index + 1)
            }
        })
        .collect();
    assert_eq!(
        changed,
        vec![one_based_line],
        "unexpected set of changed lines"
    );
    assert_eq!(before_lines[one_based_line - 1], old);
    assert_eq!(after_lines[one_based_line - 1], new);
}

/// Requires a patch result to be a `FormatError::Parse` at `expected_line`.
fn assert_patch_parse_error(
    result: bve_formats::Result<()>,
    source_path: &Path,
    expected_line: usize,
    fragment: &str,
) -> TestResult {
    match result {
        Ok(()) => Err(format!("expected a parse error containing `{fragment}`").into()),
        Err(FormatError::Parse {
            path,
            line,
            message,
        }) => {
            assert_eq!(path, source_path);
            assert_eq!(
                line, expected_line,
                "unexpected line for message: {message}"
            );
            assert!(
                message.contains(fragment),
                "message `{message}` does not contain `{fragment}`"
            );
            Ok(())
        }
        Err(other) => Err(format!("expected a Parse error, got {other:?}").into()),
    }
}

/// Requires a document parse to fail with `FormatError::Parse` at a line.
fn assert_parse_error(
    text: &str,
    source_path: &Path,
    expected_line: usize,
    fragment: &str,
) -> TestResult {
    match parse_animated(text, source_path) {
        Ok(_) => Err(format!("expected a parse error containing `{fragment}`").into()),
        Err(FormatError::Parse {
            path,
            line,
            message,
        }) => {
            assert_eq!(path, source_path);
            assert_eq!(
                line, expected_line,
                "unexpected line for message: {message}"
            );
            assert!(
                message.contains(fragment),
                "message `{message}` does not contain `{fragment}`"
            );
            Ok(())
        }
        Err(other) => Err(format!("expected a Parse error, got {other:?}").into()),
    }
}

/// Asserts approximate floating-point equality.
fn assert_close(actual: f64, expected: f64) {
    let tolerance = 1e-9 * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected}, got {actual}"
    );
}

/// Requires an operation to fail with `FormatError::InvalidData`.
fn assert_invalid_data<T: std::fmt::Debug>(
    result: std::result::Result<T, FormatError>,
    fragment: &str,
) -> TestResult {
    match result {
        Ok(value) => Err(format!("expected InvalidData, got {value:?}").into()),
        Err(FormatError::InvalidData { message }) => {
            assert!(
                message.contains(fragment),
                "message `{message}` does not contain `{fragment}`"
            );
            Ok(())
        }
        Err(other) => Err(format!("expected InvalidData, got {other:?}").into()),
    }
}

#[test]
fn unmodified_round_trip_is_exact() -> TestResult {
    let text = sample_lf();
    let document = parse_animated(&text, Path::new("sample.animated"))?;
    assert_eq!(document.source_path(), Path::new("sample.animated"));
    assert_eq!(document.encoding(), TextEncoding::Utf8);
    assert_eq!(document.render(), text);
    assert_eq!(document.render_bytes()?, text.as_bytes());
    assert_eq!(document.object_count(), 3);
    assert_eq!(document.include_count(), 1);

    // Reading through the filesystem retains the original bytes too.
    let directory = tempdir()?;
    let path = directory.path().join("sample.animated");
    fs::write(&path, text.as_bytes())?;
    let loaded = read_animated(&path)?;
    assert_eq!(loaded.encoding(), TextEncoding::Utf8);
    assert_eq!(loaded.render(), text);
    assert_eq!(loaded.render_bytes()?, text.as_bytes());
    assert_eq!(loaded.source_path(), path.as_path());
    let copy = directory.path().join("copy.animated");
    loaded.save_original(&copy)?;
    assert_eq!(fs::read(&copy)?, text.as_bytes());
    let copy2 = directory.path().join("copy2.animated");
    loaded.save(&copy2)?;
    assert_eq!(fs::read(&copy2)?, text.as_bytes());
    Ok(())
}

#[test]
fn sample_parses_into_full_structure() -> TestResult {
    let document = sample_document()?;
    let blocks = document.blocks()?;
    assert_eq!(blocks.len(), 9);

    let kinds: Vec<AnimatedSectionKind> = blocks.iter().map(AnimatedBlock::kind).collect();
    assert_eq!(
        kinds,
        vec![
            AnimatedSectionKind::Unknown,
            AnimatedSectionKind::Include,
            AnimatedSectionKind::Object,
            AnimatedSectionKind::Object,
            AnimatedSectionKind::Object,
            AnimatedSectionKind::Sound,
            AnimatedSectionKind::StateChangeSound,
            AnimatedSectionKind::Unknown,
            AnimatedSectionKind::Unknown,
        ]
    );
    let lines: Vec<usize> = blocks.iter().map(AnimatedBlock::line).collect();
    assert_eq!(lines, vec![1, 4, 11, 33, 40, 45, 51, 55, 57]);

    // Leading comments are exposed as an Unknown preserved block at line 1.
    let preamble = blocks[0]
        .as_preserved()
        .ok_or("preamble should be preserved")?;
    assert_eq!(preamble.kind, AnimatedSectionKind::Unknown);
    assert_eq!(preamble.line, 1);
    assert_eq!(preamble.raw, sample_raw(1, 3));

    let include = blocks[1]
        .as_include()
        .ok_or("block 1 should be [Include]")?;
    assert_eq!(include.line, 4);
    assert_eq!(include.position, [10.5, -2.25, 30.0]);
    assert_eq!(include.files, vec!["depot/building.csv", "depot/sign.csv"]);

    let first = blocks[2].as_object().ok_or("block 2 should be [Object]")?;
    assert_eq!(first.line, 11);
    assert_eq!(first.position, [1.0, 2.0, 3.0]);
    assert_eq!(first.states, vec!["states/off.csv", "states/on.csv"]);
    assert_eq!(first.refresh_rate, 0.25);
    for key in FunctionKey::ALL {
        if matches!(
            key,
            FunctionKey::ScaleX | FunctionKey::ScaleY | FunctionKey::ScaleZ
        ) {
            assert!(first.function(key).is_none());
            continue;
        }
        assert!(
            first.function(key).is_some(),
            "first object should define {}",
            key.key_name()
        );
        assert!(
            first.function_source(key).is_some(),
            "first object should have source for {}",
            key.key_name()
        );
        assert_eq!(
            first.function(key),
            match key {
                FunctionKey::State => first.state_function.as_ref(),
                FunctionKey::TranslateX => first.translate_x_function.as_ref(),
                FunctionKey::TranslateY => first.translate_y_function.as_ref(),
                FunctionKey::TranslateZ => first.translate_z_function.as_ref(),
                FunctionKey::RotateX => first.rotate_x_function.as_ref(),
                FunctionKey::RotateY => first.rotate_y_function.as_ref(),
                FunctionKey::RotateZ => first.rotate_z_function.as_ref(),
                FunctionKey::TextureShiftX => first.texture_shift_x_function.as_ref(),
                FunctionKey::TextureShiftY => first.texture_shift_y_function.as_ref(),
                FunctionKey::ScaleX => first.scale_functions[0].as_ref(),
                FunctionKey::ScaleY => first.scale_functions[1].as_ref(),
                FunctionKey::ScaleZ => first.scale_functions[2].as_ref(),
                FunctionKey::TrackFollower => first.track_follower_function.as_ref(),
            }
        );
    }
    assert_eq!(
        first.function_source(FunctionKey::State),
        Some("if[doors > 0.5, 1, 0]")
    );
    assert_eq!(
        first.function_source(FunctionKey::TranslateX),
        Some("if[currentState == 1, 0.25 * value, -0.25 * value]")
    );
    assert_eq!(
        first.function_source(FunctionKey::TranslateY),
        Some("Value + Delta * 2")
    );
    assert_eq!(
        first.function_source(FunctionKey::TranslateZ),
        Some("trackDistance / 2")
    );
    assert_eq!(
        first.function_source(FunctionKey::RotateX),
        Some("value + delta * speed[0]")
    );
    assert_eq!(
        first.function_source(FunctionKey::RotateY),
        Some("Min[value, 1] * Max[0.5, speed] + 2")
    );
    assert_eq!(first.function_source(FunctionKey::RotateZ), Some("1.5"));
    assert_eq!(
        first.function_source(FunctionKey::TextureShiftX),
        Some("Mod[value + 2.5, 1]")
    );
    assert_eq!(
        first.function_source(FunctionKey::TextureShiftY),
        Some("Floor[value * 2]")
    );
    assert_eq!(
        first.function_source(FunctionKey::TrackFollower),
        Some("0.5 * trackDistance + 1.25")
    );

    let second = blocks[3].as_object().ok_or("block 3 should be [Object]")?;
    assert_eq!(second.line, 33);
    assert_eq!(second.position, [0.0, 0.0, 0.0]);
    assert_eq!(second.states, vec!["one.csv"]);
    assert_eq!(second.refresh_rate, 0.0);
    assert_eq!(second.function_source(FunctionKey::State), Some("0"));
    assert_eq!(second.function_source(FunctionKey::RotateX), Some("-value"));
    assert!(second.function(FunctionKey::TranslateX).is_none());
    assert!(second.function(FunctionKey::RotateY).is_none());

    let third = blocks[4].as_object().ok_or("block 4 should be [Object]")?;
    assert_eq!(third.line, 40);
    assert_eq!(third.position, [0.0, 0.0, 0.0]);
    assert_eq!(third.states, vec!["a.csv", "b.csv"]);
    assert_eq!(third.refresh_rate, 0.0);
    assert_eq!(
        third.function_source(FunctionKey::State),
        Some("Round[value]")
    );
    assert!(third.function(FunctionKey::RotateX).is_none());
    assert!(third.function(FunctionKey::TrackFollower).is_none());

    assert!(blocks[5].as_include().is_none());
    assert!(blocks[5].as_object().is_none());
    assert!(blocks[5].as_preserved().is_some());
    Ok(())
}

#[test]
fn preserved_sections_are_verbatim() -> TestResult {
    let document = sample_document()?;
    let blocks = document.blocks()?;

    let sound = blocks[5]
        .as_preserved()
        .ok_or("block 5 should be [Sound]")?;
    assert_eq!(sound.kind, AnimatedSectionKind::Sound);
    assert_eq!(sound.line, 45);
    assert_eq!(sound.raw, sample_raw(45, 50));
    assert!(sound
        .raw
        .contains("StateFunction = totally not validated as infix !!!"));
    assert!(sound.raw.ends_with("\n\n"));

    let state_change = blocks[6]
        .as_preserved()
        .ok_or("block 6 should be [StateChangeSound]")?;
    assert_eq!(state_change.kind, AnimatedSectionKind::StateChangeSound);
    assert_eq!(state_change.line, 51);
    assert_eq!(state_change.raw, sample_raw(51, 54));

    let custom = blocks[7]
        .as_preserved()
        .ok_or("block 7 should be a custom section")?;
    assert_eq!(custom.kind, AnimatedSectionKind::Unknown);
    assert_eq!(custom.line, 55);
    assert_eq!(custom.raw, sample_raw(55, 56));
    assert!(custom.raw.starts_with("[CustomSection]\n"));

    let last = blocks[8]
        .as_preserved()
        .ok_or("block 8 should be an unknown section")?;
    assert_eq!(last.kind, AnimatedSectionKind::Unknown);
    assert_eq!(last.line, 57);
    assert_eq!(last.raw, sample_raw(57, 58));
    Ok(())
}

#[test]
fn zero_state_evaluations_match_the_source_formulas() -> TestResult {
    let document = sample_document()?;
    let blocks = document.blocks()?;
    let first = blocks[2].as_object().ok_or("block 2 should be [Object]")?;

    let function = |key: FunctionKey| -> Result<&bve_formats::function::FunctionExpr, Box<dyn std::error::Error>> {
        first
            .function(key)
            .ok_or_else(|| format!("missing {}", key.key_name()).into())
    };

    assert_eq!(function(FunctionKey::State)?.evaluate_zero(), 0.0);
    assert_eq!(
        function(FunctionKey::State)?.evaluate_state_zero(2),
        Some(0)
    );
    assert_eq!(function(FunctionKey::TranslateX)?.evaluate_zero(), 0.0);
    assert_eq!(function(FunctionKey::TranslateY)?.evaluate_zero(), 0.0);
    assert_eq!(function(FunctionKey::TranslateZ)?.evaluate_zero(), 0.0);
    assert_eq!(function(FunctionKey::RotateX)?.evaluate_zero(), 0.0);
    assert_eq!(function(FunctionKey::RotateY)?.evaluate_zero(), 2.0);
    assert_eq!(function(FunctionKey::RotateZ)?.evaluate_zero(), 1.5);
    assert_eq!(function(FunctionKey::TextureShiftX)?.evaluate_zero(), 0.5);
    assert_eq!(function(FunctionKey::TextureShiftY)?.evaluate_zero(), 0.0);
    assert_eq!(function(FunctionKey::TrackFollower)?.evaluate_zero(), 1.25);

    let second = blocks[3].as_object().ok_or("block 3 should be [Object]")?;
    assert_eq!(
        second
            .function(FunctionKey::State)
            .ok_or("second object should have StateFunction")?
            .evaluate_state_zero(1),
        Some(0)
    );
    assert_eq!(
        second
            .function(FunctionKey::RotateX)
            .ok_or("second object should have RotateXFunction")?
            .evaluate_zero(),
        0.0
    );

    let third = blocks[4].as_object().ok_or("block 4 should be [Object]")?;
    assert_eq!(
        third
            .function(FunctionKey::State)
            .ok_or("third object should have StateFunction")?
            .evaluate_state_zero(2),
        Some(0)
    );
    Ok(())
}

#[test]
fn context_evaluations_use_the_parsed_expressions() -> TestResult {
    let document = sample_document()?;
    let blocks = document.blocks()?;
    let first = blocks[2].as_object().ok_or("block 2 should be [Object]")?;
    let function = |key: FunctionKey| -> Result<&bve_formats::function::FunctionExpr, Box<dyn std::error::Error>> {
        first
            .function(key)
            .ok_or_else(|| format!("missing {}", key.key_name()).into())
    };

    let context = FunctionContext::new()
        .with_variable("doors", 1.0)
        .with_variable("currentState", 1.0)
        .with_variable("value", 0.4)
        .with_variable("delta", 0.5)
        .with_variable("speed", 3.0)
        .with_variable("speed[0]", 4.0)
        .with_variable("trackDistance", 8.0);

    assert_eq!(
        function(FunctionKey::State)?.evaluate_state(&context, 2),
        Some(1)
    );
    assert_eq!(function(FunctionKey::TranslateX)?.evaluate(&context), 0.1);
    assert_eq!(function(FunctionKey::TranslateY)?.evaluate(&context), 1.4);
    assert_eq!(function(FunctionKey::TranslateZ)?.evaluate(&context), 4.0);
    assert_eq!(function(FunctionKey::RotateX)?.evaluate(&context), 2.4);
    assert_eq!(function(FunctionKey::RotateY)?.evaluate(&context), 3.2);
    assert_close(
        function(FunctionKey::TextureShiftX)?.evaluate(&context),
        0.9,
    );
    assert_eq!(
        function(FunctionKey::TrackFollower)?.evaluate(&context),
        5.25
    );

    let closed = FunctionContext::new().with_variable("doors", 0.0);
    assert_eq!(
        function(FunctionKey::State)?.evaluate_state(&closed, 2),
        Some(0)
    );
    let zero = FunctionContext::new()
        .with_variable("currentState", 0.0)
        .with_variable("value", 0.4);
    assert_eq!(function(FunctionKey::TranslateX)?.evaluate(&zero), -0.1);
    Ok(())
}

#[test]
fn all_line_ending_styles_round_trip() -> TestResult {
    let lf = sample_lf();
    let crlf = sample_with("\r\n");
    let cr = sample_with("\r");
    let no_final = join_lines(&sample_lines(), "\n", false);

    for (label, text) in [
        ("lf", &lf),
        ("crlf", &crlf),
        ("cr", &cr),
        ("no-final", &no_final),
    ] {
        let document = parse_animated(text, Path::new("endings.animated"))?;
        assert_eq!(document.render(), *text, "{label} render mismatch");
        assert_eq!(
            document.render_bytes()?,
            text.as_bytes(),
            "{label} byte mismatch"
        );
        assert_eq!(document.object_count(), 3, "{label} object count");
        assert_eq!(document.include_count(), 1, "{label} include count");
        let blocks = document.blocks()?;
        assert_eq!(blocks.len(), 9, "{label} block count");
        let first = blocks[2]
            .as_object()
            .ok_or_else(|| format!("{label}: block 2 should be an object"))?;
        assert_eq!(first.line, 11, "{label} header line");
        assert_eq!(first.position, [1.0, 2.0, 3.0], "{label} position");
        assert_eq!(
            first.states,
            vec!["states/off.csv", "states/on.csv"],
            "{label} states"
        );
        assert_eq!(
            first
                .function(FunctionKey::RotateZ)
                .map(|f| f.evaluate_zero()),
            Some(1.5),
            "{label} formula"
        );
        let sound = blocks[5]
            .as_preserved()
            .ok_or_else(|| format!("{label}: block 5 should be preserved"))?;
        assert_eq!(sound.kind, AnimatedSectionKind::Sound);
        assert_eq!(sound.line, 45);
        assert!(sound.raw.contains("StateFunction = totally not validated"));
        assert_eq!(blocks[8].line(), 57);
    }
    Ok(())
}

#[test]
fn mixed_terminators_are_preserved_per_line() -> TestResult {
    let text =
        "[Include]\r\nPosition = 0, 0, 0\nfoo.csv\r[Object]\nStates = a.csv\r\nStateFunction = 1";
    let document = parse_animated(text, Path::new("mixed.animated"))?;
    assert_eq!(document.render(), text);
    assert_eq!(document.render_bytes()?, text.as_bytes());
    let blocks = document.blocks()?;
    assert_eq!(blocks.len(), 2);
    let include = blocks[0]
        .as_include()
        .ok_or("block 0 should be [Include]")?;
    assert_eq!(include.line, 1);
    assert_eq!(include.position, [0.0, 0.0, 0.0]);
    assert_eq!(include.files, vec!["foo.csv"]);
    let object = blocks[1].as_object().ok_or("block 1 should be [Object]")?;
    assert_eq!(object.line, 4);
    assert_eq!(object.states, vec!["a.csv"]);
    assert_eq!(object.state_function_source.as_deref(), Some("1"));
    assert_eq!(
        object
            .function(FunctionKey::State)
            .map(|f| f.evaluate_zero()),
        Some(1.0)
    );

    // CRLF and LF are tied at two occurrences each, so the first terminator
    // encountered (CRLF, on line 1) is dominant. The previous EOF line receives
    // it and the inserted line is terminated with it; existing terminators stay.
    let mut patched = document;
    patched.set_object_refresh_rate(0, 2.0)?;
    assert_eq!(patched.render(), format!("{text}\r\nRefreshRate = 2\r\n"));
    Ok(())
}

#[test]
fn case_insensitive_sections_and_keys_parse_and_patch() -> TestResult {
    let text = "[include]\nposition = 1, 2, 3\nA.csv\n\n[OBJECT]\nposition = 4, 5, 6\nSTATES = x.csv, y.csv\nSTATEFUNCTION = value == 0\nTRANSLATEXFUNCTION = 1 + 2\nrefreshrate = 0.5\n[SOUND]\nfile = a.wav\n[statechangesound]\nfile = b.wav\n";
    let mut document = parse_animated(text, Path::new("case.animated"))?;
    assert_eq!(document.include_count(), 1);
    assert_eq!(document.object_count(), 1);
    let blocks = document.blocks()?;
    assert_eq!(blocks.len(), 4);
    assert_eq!(blocks[0].kind(), AnimatedSectionKind::Include);
    assert_eq!(blocks[1].kind(), AnimatedSectionKind::Object);
    assert_eq!(blocks[2].kind(), AnimatedSectionKind::Sound);
    assert_eq!(blocks[3].kind(), AnimatedSectionKind::StateChangeSound);

    let include = blocks[0]
        .as_include()
        .ok_or("block 0 should be [Include]")?;
    assert_eq!(include.position, [1.0, 2.0, 3.0]);
    assert_eq!(include.files, vec!["A.csv"]);
    let object = blocks[1].as_object().ok_or("block 1 should be [Object]")?;
    assert_eq!(object.position, [4.0, 5.0, 6.0]);
    assert_eq!(object.states, vec!["x.csv", "y.csv"]);
    assert_eq!(object.refresh_rate, 0.5);
    assert_eq!(object.state_function_source.as_deref(), Some("value == 0"));
    assert_eq!(object.translate_x_function_source.as_deref(), Some("1 + 2"));
    assert_eq!(
        object
            .function(FunctionKey::TranslateX)
            .map(|f| f.evaluate_zero()),
        Some(3.0)
    );

    // Patching keeps the lower-case key spelling and surrounding spacing.
    document.set_object_position(0, [7.0, 8.0, 9.0])?;
    assert!(
        document.render().contains("\nposition = 7, 8, 9\n"),
        "rendered: {}",
        document.render()
    );
    document.set_object_function(0, FunctionKey::State, "value")?;
    assert!(
        document.render().contains("\nSTATEFUNCTION = value\n"),
        "rendered: {}",
        document.render()
    );
    let reparsed = document.blocks()?;
    let object = reparsed[1]
        .as_object()
        .ok_or("block 1 should be [Object]")?;
    assert_eq!(object.position, [7.0, 8.0, 9.0]);
    assert_eq!(object.state_function_source.as_deref(), Some("value"));
    Ok(())
}

#[test]
fn include_and_object_indexes_count_per_kind() -> TestResult {
    let text = "[Include]\na.csv\n[Object]\nStates = x.csv\n[Include]\nb.csv\n[Object]\nStates = y.csv\n[Object]\nStates = z.csv\n";
    let mut document = parse_animated(text, Path::new("indexes.animated"))?;
    assert_eq!(document.include_count(), 2);
    assert_eq!(document.object_count(), 3);

    document.set_include_position(1, [5.0, 6.0, 7.0])?;
    assert!(document
        .render()
        .contains("b.csv\nPosition = 5, 6, 7\n[Object]"));
    document.set_object_position(1, [4.0, 5.0, 6.0])?;
    assert!(document
        .render()
        .contains("States = y.csv\nPosition = 4, 5, 6\n[Object]"));
    document.set_object_position(2, [1.0, 1.0, 1.0])?;
    assert!(document
        .render()
        .ends_with("States = z.csv\nPosition = 1, 1, 1\n"));
    let blocks = document.blocks()?;
    assert_eq!(blocks.len(), 5);
    assert_eq!(
        blocks[2]
            .as_include()
            .ok_or("block 2 should be [Include]")?
            .position,
        [5.0, 6.0, 7.0]
    );
    assert_eq!(
        blocks[3]
            .as_object()
            .ok_or("block 3 should be [Object]")?
            .position,
        [4.0, 5.0, 6.0]
    );
    assert_eq!(
        blocks[4]
            .as_object()
            .ok_or("block 4 should be [Object]")?
            .position,
        [1.0, 1.0, 1.0]
    );

    assert_invalid_data(document.set_include_position(2, [0.0; 3]), "out of range")?;
    assert_invalid_data(document.set_object_position(3, [0.0; 3]), "out of range")?;
    assert_invalid_data(
        document.set_object_function(9, FunctionKey::State, "1"),
        "out of range",
    )?;
    assert_invalid_data(document.set_object_states(9, &[]), "out of range")?;
    assert_invalid_data(document.set_object_refresh_rate(9, 1.0), "out of range")?;
    Ok(())
}

#[test]
fn patches_position_preserving_key_casing_spacing_and_comment() -> TestResult {
    let mut document = sample_document()?;
    let before = document.render();

    document.set_object_position(0, [4.0, -5.5, 6.25])?;
    let after = document.render();
    assert_only_line_changed(
        &before,
        &after,
        13,
        "  PoSiTiOn  =  1, 2, 3   ; first object position\n",
        "  PoSiTiOn  =  4, -5.5, 6.25   ; first object position\n",
    );
    let blocks = document.blocks()?;
    let first = blocks[2].as_object().ok_or("block 2 should be [Object]")?;
    assert_eq!(first.position, [4.0, -5.5, 6.25]);
    assert_eq!(first.line, 11);
    assert_eq!(first.states, vec!["states/off.csv", "states/on.csv"]);
    assert_eq!(
        first.function_source(FunctionKey::State),
        Some("if[doors > 0.5, 1, 0]")
    );

    // Integer-valued coordinates lose no precision and use compact formatting.
    let before = document.render();
    document.set_object_position(1, [-0.0, 0.5, 1e3])?;
    let after = document.render();
    assert_only_line_changed(
        &before,
        &after,
        34,
        "Position = 0, 0, 0\n",
        "Position = 0, 0.5, 1000\n",
    );

    // The include Position patcher has the same value-only semantics.
    let before = document.render();
    document.set_include_position(0, [12.0, 0.0, -3.5])?;
    let after = document.render();
    assert_only_line_changed(
        &before,
        &after,
        6,
        "Position = 10.5, -2.25, 30\n",
        "Position = 12, 0, -3.5\n",
    );
    let blocks = document.blocks()?;
    assert_eq!(
        blocks[1]
            .as_include()
            .ok_or("block 1 should be [Include]")?
            .position,
        [12.0, 0.0, -3.5]
    );
    Ok(())
}

#[test]
fn patches_states_refresh_rate_and_formula_values() -> TestResult {
    let mut document = sample_document()?;

    // States on object 1.
    let before = document.render();
    document.set_object_states(1, &["x.csv".to_owned(), "y.csv".to_owned()])?;
    let after = document.render();
    assert_only_line_changed(
        &before,
        &after,
        35,
        "States = one.csv\n",
        "States = x.csv, y.csv\n",
    );
    assert_eq!(
        document
            .blocks()?
            .get(3)
            .and_then(AnimatedBlock::as_object)
            .ok_or("block 3 should be [Object]")?
            .states,
        vec!["x.csv", "y.csv"]
    );

    // Clearing the state list empties the value but keeps the key line.
    let before = document.render();
    document.set_object_states(2, &[])?;
    let after = document.render();
    assert_only_line_changed(
        &before,
        &after,
        41,
        "States = a.csv, b.csv\n",
        "States = \n",
    );
    assert_eq!(
        document
            .blocks()?
            .get(4)
            .and_then(AnimatedBlock::as_object)
            .ok_or("block 4 should be [Object]")?
            .states,
        Vec::<String>::new()
    );

    // RefreshRate on object 1.
    let before = document.render();
    document.set_object_refresh_rate(1, 0.5)?;
    let after = document.render();
    assert_only_line_changed(
        &before,
        &after,
        38,
        "RefreshRate = 0\n",
        "RefreshRate = 0.5\n",
    );
    assert_eq!(
        document
            .blocks()?
            .get(3)
            .and_then(AnimatedBlock::as_object)
            .ok_or("block 3 should be [Object]")?
            .refresh_rate,
        0.5
    );

    // RefreshRate on object 0, using compact integer formatting.
    let before = document.render();
    document.set_object_refresh_rate(0, 1.0)?;
    let after = document.render();
    assert_only_line_changed(
        &before,
        &after,
        25,
        "RefreshRate = 0.25\n",
        "RefreshRate = 1\n",
    );

    // Lower-case formula key with an inline comment: key, spacing and comment
    // are all retained.
    let before = document.render();
    document.set_object_function(0, FunctionKey::State, "if[doors >= 0.5, 2, 0]")?;
    let after = document.render();
    assert_only_line_changed(
        &before,
        &after,
        15,
        "statefunction = if[doors > 0.5, 1, 0] ; state formula\n",
        "statefunction = if[doors >= 0.5, 2, 0] ; state formula\n",
    );
    let first = document
        .blocks()?
        .get(2)
        .and_then(AnimatedBlock::as_object)
        .ok_or("block 2 should be [Object]")?
        .clone();
    assert_eq!(
        first.function_source(FunctionKey::State),
        Some("if[doors >= 0.5, 2, 0]")
    );
    assert_eq!(
        first
            .function(FunctionKey::State)
            .map(|f| f.evaluate(&FunctionContext::new().with_variable("doors", 0.5))),
        Some(2.0)
    );

    // Formula with surrounding whitespace is trimmed to the value bytes.
    let before = document.render();
    document.set_object_function(0, FunctionKey::RotateZ, "  value * 2 + 1  ")?;
    let after = document.render();
    assert_only_line_changed(
        &before,
        &after,
        21,
        "RotateZFunction = 1.5\n",
        "RotateZFunction = value * 2 + 1\n",
    );

    // TranslateX on the first object.
    let before = document.render();
    document.set_object_function(0, FunctionKey::TranslateX, "0.5 * value")?;
    let after = document.render();
    assert_only_line_changed(
        &before,
        &after,
        16,
        "TranslateXFunction = if[currentState == 1, 0.25 * value, -0.25 * value]\n",
        "TranslateXFunction = 0.5 * value\n",
    );

    // StateFunction on the third object.
    let before = document.render();
    document.set_object_function(2, FunctionKey::State, "1")?;
    let after = document.render();
    assert_only_line_changed(
        &before,
        &after,
        42,
        "StateFunction = Round[value]\n",
        "StateFunction = 1\n",
    );

    // All patched values survive a reparse.
    let reparsed = document.blocks()?;
    assert_eq!(reparsed.len(), 9);
    let first = reparsed[2]
        .as_object()
        .ok_or("block 2 should be [Object]")?;
    assert_eq!(first.refresh_rate, 1.0);
    assert_eq!(
        first.function_source(FunctionKey::State),
        Some("if[doors >= 0.5, 2, 0]")
    );
    assert_eq!(
        first.function_source(FunctionKey::RotateZ),
        Some("value * 2 + 1")
    );
    assert_eq!(
        first.function_source(FunctionKey::TranslateX),
        Some("0.5 * value")
    );
    assert_eq!(
        first.function_source(FunctionKey::RotateX),
        Some("value + delta * speed[0]")
    );
    let third = reparsed[4]
        .as_object()
        .ok_or("block 4 should be [Object]")?;
    assert_eq!(third.function_source(FunctionKey::State), Some("1"));
    Ok(())
}

#[test]
fn generic_object_values_update_known_and_preserved_keys() -> TestResult {
    let mut document = sample_document()?;

    // Unknown but existing key: spelling/casing is preserved, the old value
    // (which itself contained '=') is fully replaced.
    let before = document.render();
    document.set_object_value(0, "someunknownkey", "new value")?;
    let after = document.render();
    assert_only_line_changed(
        &before,
        &after,
        30,
        "SomeUnknownKey = preserved text with = sign\n",
        "SomeUnknownKey = new value\n",
    );

    // Direction keys are preserved raw and can be patched.
    let before = document.render();
    document.set_object_value(0, "TranslateXDirection", "0.5, 0, -0.5")?;
    let after = document.render();
    assert_only_line_changed(
        &before,
        &after,
        26,
        "TranslateXDirection = 1, 0, 0\n",
        "TranslateXDirection = 0.5, 0, -0.5\n",
    );

    // Known keys are canonicalised case-insensitively and preserve the
    // existing spelling on the line.
    let before = document.render();
    document.set_object_value(0, "REFRESHRATE", "2.5")?;
    let after = document.render();
    assert_only_line_changed(
        &before,
        &after,
        25,
        "RefreshRate = 0.25\n",
        "RefreshRate = 2.5\n",
    );

    // A formula key goes through formula validation when used generically.
    let before = document.render();
    document.set_object_value(0, "rotateyfunction", "value + 1")?;
    let after = document.render();
    assert_only_line_changed(
        &before,
        &after,
        20,
        "RotateYFunction = Min[value, 1] * Max[0.5, speed] + 2\n",
        "RotateYFunction = value + 1\n",
    );
    assert_eq!(
        document
            .blocks()?
            .get(2)
            .and_then(AnimatedBlock::as_object)
            .ok_or("block 2 should be [Object]")?
            .function_source(FunctionKey::RotateY),
        Some("value + 1")
    );

    // RPN keys are accepted raw without infix validation.
    let before = document.render();
    document.set_object_value(0, "TranslateXFunctionRPN", "value 2 *")?;
    let after = document.render();
    assert_only_line_changed(
        &before,
        &after,
        28,
        "TranslateXFunctionRPN = value 0.25 *\n",
        "TranslateXFunctionRPN = value 2 *\n",
    );
    assert_eq!(
        document
            .blocks()?
            .get(2)
            .and_then(AnimatedBlock::as_object)
            .ok_or("block 2 should be [Object]")?
            .function_source(FunctionKey::TranslateX),
        Some("if[currentState == 1, 0.25 * value, -0.25 * value]")
    );

    // A brand new unknown key is inserted at the end of the object block.
    // The first object block ends just before the second `[Object]` header;
    // its trailing comment and blank line belong to the block, so the key is
    // inserted after them.
    let before = document.render();
    document.set_object_value(0, "RotateXDamping", "4, 0.5")?;
    let after = document.render();
    let before_lines: Vec<&str> = before.split_inclusive('\n').collect();
    let after_lines: Vec<&str> = after.split_inclusive('\n').collect();
    assert_eq!(after_lines.len(), before_lines.len() + 1);
    assert_eq!(after_lines[32], "RotateXDamping = 4, 0.5\n");
    assert_eq!(before_lines[..32], after_lines[..32]);
    assert_eq!(before_lines[32..], after_lines[33..]);
    assert_eq!(before_lines[31], "\n");
    assert_eq!(before_lines[32], "[Object]\n");
    Ok(())
}

#[test]
fn inserts_missing_keys_at_the_end_of_the_block() -> TestResult {
    // Plain LF file ending in a newline.
    let mut document = parse_animated(
        "[Object]\nStates = a.csv\nStateFunction = 1\n",
        Path::new("insert.animated"),
    )?;
    document.set_object_refresh_rate(0, 30.0)?;
    assert_eq!(
        document.render(),
        "[Object]\nStates = a.csv\nStateFunction = 1\nRefreshRate = 30\n"
    );
    document.set_object_position(0, [1.0, 2.0, 3.0])?;
    assert_eq!(
        document.render(),
        "[Object]\nStates = a.csv\nStateFunction = 1\nRefreshRate = 30\nPosition = 1, 2, 3\n"
    );

    // CRLF file.
    let mut document = parse_animated(
        "[Object]\r\nStates = a.csv\r\n",
        Path::new("insert.animated"),
    )?;
    document.set_object_refresh_rate(0, 5.0)?;
    assert_eq!(
        document.render(),
        "[Object]\r\nStates = a.csv\r\nRefreshRate = 5\r\n"
    );

    // CR-only file.
    let mut document = parse_animated("[Object]\rStates = a.csv\r", Path::new("insert.animated"))?;
    document.set_object_refresh_rate(0, 5.0)?;
    assert_eq!(
        document.render(),
        "[Object]\rStates = a.csv\rRefreshRate = 5\r"
    );

    // Missing final newline: the previous EOF line gets the dominant
    // terminator and the inserted line is terminated as well.
    let mut document = parse_animated("[Object]\nStates = a.csv", Path::new("insert.animated"))?;
    document.set_object_refresh_rate(0, 30.0)?;
    assert_eq!(
        document.render(),
        "[Object]\nStates = a.csv\nRefreshRate = 30\n"
    );
    document.set_object_position(0, [1.0, 2.0, 3.0])?;
    assert_eq!(
        document.render(),
        "[Object]\nStates = a.csv\nRefreshRate = 30\nPosition = 1, 2, 3\n"
    );

    // Header-only block with no final newline.
    let mut document = parse_animated("[Object]", Path::new("insert.animated"))?;
    document.set_object_refresh_rate(0, 7.0)?;
    assert_eq!(document.render(), "[Object]\nRefreshRate = 7\n");

    // Dominant terminator is LF (2 LF vs 1 CRLF); existing terminators stay.
    let mut document = parse_animated(
        "[Object]\r\nStates = a.csv\nStateFunction = 1\n",
        Path::new("insert.animated"),
    )?;
    document.set_object_refresh_rate(0, 2.0)?;
    assert_eq!(
        document.render(),
        "[Object]\r\nStates = a.csv\nStateFunction = 1\nRefreshRate = 2\n"
    );

    // Insertion before the next section header.
    let mut document = parse_animated(
        "[Object]\nStates = a.csv\n[Sound]\nFileName = a.wav\n",
        Path::new("insert.animated"),
    )?;
    document.set_object_refresh_rate(0, 9.0)?;
    assert_eq!(
        document.render(),
        "[Object]\nStates = a.csv\nRefreshRate = 9\n[Sound]\nFileName = a.wav\n"
    );

    // Insertion into an empty block followed by another section.
    let mut document = parse_animated("[Object]\n[Sound]\n", Path::new("insert.animated"))?;
    document.set_object_position(0, [0.0, 0.0, 0.0])?;
    assert_eq!(document.render(), "[Object]\nPosition = 0, 0, 0\n[Sound]\n");

    // Include Position insertion.
    let mut document = parse_animated("[Include]\nfoo.csv\n", Path::new("insert.animated"))?;
    document.set_include_position(0, [1.0, 2.0, 3.0])?;
    assert_eq!(
        document.render(),
        "[Include]\nfoo.csv\nPosition = 1, 2, 3\n"
    );

    // Empty values inserted for a missing States key use `Key =`.
    let mut document = parse_animated("[Object]\n", Path::new("insert.animated"))?;
    document.set_object_states(0, &[])?;
    assert_eq!(document.render(), "[Object]\nStates =\n");
    Ok(())
}

#[test]
fn invalid_patches_are_atomic_and_report_the_target_line() -> TestResult {
    let mut document = sample_document()?;
    let path = PathBuf::from("sample.animated");
    let original_text = document.render();
    let original_bytes = document.render_bytes()?;
    let original_blocks = document.blocks()?;

    // Invalid formula on an existing key (line 15).
    assert_patch_parse_error(
        document.set_object_function(0, FunctionKey::State, "Min[1,"),
        &path,
        15,
        "StateFunction",
    )?;
    // Invalid formula on a missing key: diagnostic points at the insertion
    // line (before `[Sound]` on line 45 for the third object).
    assert_patch_parse_error(
        document.set_object_function(2, FunctionKey::TranslateX, "value +"),
        &path,
        45,
        "TranslateXFunction",
    )?;
    // Empty formulas and formulas containing line breaks are invalid.
    assert_patch_parse_error(
        document.set_object_function(0, FunctionKey::TextureShiftY, ""),
        &path,
        23,
        "TextureShiftYFunction",
    )?;
    assert_patch_parse_error(
        document.set_object_function(0, FunctionKey::State, "value\n+ 1"),
        &path,
        15,
        "StateFunction",
    )?;
    // Invalid numeric values on existing keys.
    assert_patch_parse_error(
        document.set_object_position(0, [f64::NAN, 0.0, 0.0]),
        &path,
        13,
        "Position",
    )?;
    assert_patch_parse_error(
        document.set_object_position(0, [f64::INFINITY, 0.0, 0.0]),
        &path,
        13,
        "Position",
    )?;
    assert_patch_parse_error(
        document.set_object_refresh_rate(1, -1.0),
        &path,
        38,
        "RefreshRate",
    )?;
    assert_patch_parse_error(
        document.set_object_refresh_rate(1, f64::NAN),
        &path,
        38,
        "RefreshRate",
    )?;
    assert_patch_parse_error(
        document.set_object_refresh_rate(1, f64::INFINITY),
        &path,
        38,
        "RefreshRate",
    )?;
    assert_patch_parse_error(
        document.set_include_position(0, [f64::NAN, 0.0, 0.0]),
        &path,
        6,
        "Position",
    )?;
    // Invalid state names.
    assert_patch_parse_error(
        document.set_object_states(0, &["bad;name".to_owned()]),
        &path,
        14,
        "state file name",
    )?;
    assert_patch_parse_error(
        document.set_object_states(0, &["bad,name".to_owned()]),
        &path,
        14,
        "state file name",
    )?;
    assert_patch_parse_error(
        document.set_object_states(0, &["".to_owned()]),
        &path,
        14,
        "state file name",
    )?;

    // Generic setters validate known keys.
    assert_patch_parse_error(
        document.set_object_value(0, "RefreshRate", "fast"),
        &path,
        25,
        "RefreshRate",
    )?;
    assert_patch_parse_error(
        document.set_object_value(0, "RefreshRate", "-0.1"),
        &path,
        25,
        "RefreshRate",
    )?;
    assert_patch_parse_error(
        document.set_object_value(0, "Position", "1, 2"),
        &path,
        13,
        "Position",
    )?;
    assert_patch_parse_error(
        document.set_object_value(0, "States", "a.csv; b.csv"),
        &path,
        14,
        "state file name",
    )?;
    assert_patch_parse_error(
        document.set_object_value(0, "StateFunction", "value == "),
        &path,
        15,
        "StateFunction",
    )?;
    assert_patch_parse_error(
        document.set_object_value(0, "SomeUnknownKey", "a; b"),
        &path,
        30,
        "must not contain",
    )?;
    assert_patch_parse_error(
        document.set_object_value(0, "SomeUnknownKey", "a\nb"),
        &path,
        30,
        "must not contain",
    )?;
    // Newline injection is rejected for every key, including States values
    // whose pieces would otherwise look valid after trimming.
    assert_patch_parse_error(
        document.set_object_value(0, "States", "a.csv\n, b.csv"),
        &path,
        14,
        "must not contain",
    )?;
    assert_patch_parse_error(
        document.set_object_value(0, "TranslateXDirection", "1, 0, 0\n2, 0, 0"),
        &path,
        26,
        "must not contain",
    )?;
    // Unknown keys that are inserted use the insertion line for diagnostics.
    assert_patch_parse_error(
        document.set_object_value(0, "NewKey", "a; b"),
        &path,
        33,
        "must not contain",
    )?;

    // Invalid key syntax is rejected before touching the document.
    assert_invalid_data(document.set_object_value(0, "", "x"), "invalid key")?;
    assert_invalid_data(document.set_object_value(0, "bad=key", "x"), "invalid key")?;
    assert_invalid_data(document.set_object_value(0, "bad;key", "x"), "invalid key")?;

    // Nothing above may have changed the document.
    assert_eq!(document.render(), original_text);
    assert_eq!(document.render_bytes()?, original_bytes);
    assert_eq!(document.blocks()?, original_blocks);

    // The document remains fully patchable afterwards.
    document.set_object_position(0, [11.0, 12.0, 13.0])?;
    assert_ne!(document.render(), original_text);
    assert_eq!(document.render_bytes()?, document.render().as_bytes());
    assert_eq!(
        document
            .blocks()?
            .get(2)
            .and_then(AnimatedBlock::as_object)
            .ok_or("block 2 should be [Object]")?
            .position,
        [11.0, 12.0, 13.0]
    );
    Ok(())
}

#[test]
fn parse_errors_carry_exact_path_and_one_based_line() -> TestResult {
    let path = Path::new("assets/train.animated");

    assert_parse_error(
        "[Object]\nStates = a.csv\nStateFunction = value ==\n",
        path,
        3,
        "StateFunction",
    )?;
    assert_parse_error("[Object]\nPosition = 1, 2\n", path, 2, "Position")?;
    assert_parse_error("[Object]\nPosition = 1, x, 3\n", path, 2, "Position")?;
    assert_parse_error("[Object]\nPosition = 1, 2, 3, 4\n", path, 2, "Position")?;
    assert_parse_error("[Object]\nPosition = , ,\n", path, 2, "Position")?;
    assert_parse_error("[Object]\nRefreshRate = -1\n", path, 2, "RefreshRate")?;
    assert_parse_error("[Object]\nRefreshRate = fast\n", path, 2, "RefreshRate")?;
    assert_parse_error("[Object]\nRefreshRate = NaN\n", path, 2, "RefreshRate")?;
    assert_parse_error("[Object]\nRefreshRate = inf\n", path, 2, "RefreshRate")?;
    assert_parse_error(
        "[Object]\nTranslateYFunction = Min[1,\n",
        path,
        2,
        "TranslateYFunction",
    )?;
    assert_parse_error(
        "[Object]\nRotateXFunction = value +\n",
        path,
        2,
        "RotateXFunction",
    )?;
    assert_parse_error(
        "[Object]\nTextureShiftXFunction = \n",
        path,
        2,
        "TextureShiftXFunction",
    )?;
    assert_parse_error(
        "[Object]\nTrackFollowerFunction = foo[1, 2]\n",
        path,
        2,
        "TrackFollowerFunction",
    )?;
    assert_parse_error("[Include]\nPosition = 1, 2\n", path, 2, "Position")?;
    assert_parse_error(
        "; comment\n\n[Object]\nPosition = 1, 2, 3\nStateFunction = Min[1,\n",
        path,
        5,
        "StateFunction",
    )?;
    assert_parse_error(
        "[Object]\nTranslateXFunction = value\n[Object]\nRotateZFunction = )\n",
        path,
        4,
        "RotateZFunction",
    )?;
    assert_parse_error(
        "[Object]\nPosition = 1, 2, 3\n[Include]\nPosition = 1\n",
        path,
        4,
        "Position",
    )?;

    // The Display rendering names the path and line.
    let error = match parse_animated("[Object]\nRefreshRate = -1\n", path) {
        Ok(_) => return Err("expected a parse error".into()),
        Err(error) => error,
    };
    let rendered = error.to_string();
    assert!(
        rendered.contains("assets/train.animated"),
        "display: {rendered}"
    );
    assert!(rendered.contains(":2:"), "display: {rendered}");
    assert!(rendered.contains("RefreshRate"), "display: {rendered}");

    // Invalid RPN/Script/obsolete keys are NOT parsed as infix formulas.
    let text = "[Object]\nTranslateXFunctionRPN = this is rpn !!!\nStateFunctionRPN = ???\nRotateXScript = ((\nScaleXFunction = note used\n";
    let document = parse_animated(text, path)?;
    assert_eq!(document.render(), text);
    let object = document
        .blocks()?
        .into_iter()
        .find_map(|block| block.as_object().cloned())
        .ok_or("expected one [Object] block")?;
    assert!(object.function(FunctionKey::TranslateX).is_none());
    assert!(object.function(FunctionKey::State).is_none());
    assert!(object.function(FunctionKey::RotateX).is_none());
    Ok(())
}

#[test]
fn empty_documents_and_empty_sections_parse() -> TestResult {
    let empty = parse_animated("", Path::new("empty.animated"))?;
    assert_eq!(empty.render(), "");
    assert_eq!(empty.render_bytes()?, Vec::<u8>::new());
    assert_eq!(empty.blocks()?.len(), 0);
    assert_eq!(empty.object_count(), 0);
    assert_eq!(empty.include_count(), 0);

    let comment_only = parse_animated("; only a comment\n", Path::new("comment.animated"))?;
    let blocks = comment_only.blocks()?;
    assert_eq!(blocks.len(), 1);
    let preserved = blocks[0]
        .as_preserved()
        .ok_or("comment-only file should be preserved")?;
    assert_eq!(preserved.kind, AnimatedSectionKind::Unknown);
    assert_eq!(preserved.line, 1);
    assert_eq!(preserved.raw, "; only a comment\n");
    assert_eq!(comment_only.object_count(), 0);

    let blank = parse_animated("\n\n", Path::new("blank.animated"))?;
    let blocks = blank.blocks()?;
    assert_eq!(blocks.len(), 1);
    assert_eq!(
        blocks[0]
            .as_preserved()
            .ok_or("blank file should be preserved")?
            .raw,
        "\n\n"
    );

    let empty_object = parse_animated("[Object]\n", Path::new("empty-object.animated"))?;
    let blocks = empty_object.blocks()?;
    assert_eq!(blocks.len(), 1);
    let object = blocks[0].as_object().ok_or("block 0 should be [Object]")?;
    assert_eq!(object.line, 1);
    assert_eq!(object.position, [0.0, 0.0, 0.0]);
    assert_eq!(object.states, Vec::<String>::new());
    assert_eq!(object.refresh_rate, 0.0);
    for key in FunctionKey::ALL {
        assert!(object.function(key).is_none());
        assert!(object.function_source(key).is_none());
    }

    let empty_include = parse_animated("[Include]\n", Path::new("empty-include.animated"))?;
    let blocks = empty_include.blocks()?;
    assert_eq!(blocks.len(), 1);
    let include = blocks[0]
        .as_include()
        .ok_or("block 0 should be [Include]")?;
    assert_eq!(include.line, 1);
    assert_eq!(include.position, [0.0, 0.0, 0.0]);
    assert!(include.files.is_empty());

    let empty_sound = parse_animated("[Sound]\n", Path::new("empty-sound.animated"))?;
    let blocks = empty_sound.blocks()?;
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].kind(), AnimatedSectionKind::Sound);
    assert_eq!(
        blocks[0]
            .as_preserved()
            .ok_or("block 0 should be preserved")?
            .raw,
        "[Sound]\n"
    );

    // A section header may carry an inline comment.
    let commented_header = parse_animated(
        "[Object] ; header comment\nStates = a.csv\n",
        Path::new("header-comment.animated"),
    )?;
    assert_eq!(
        commented_header.render(),
        "[Object] ; header comment\nStates = a.csv\n"
    );
    let blocks = commented_header.blocks()?;
    assert_eq!(blocks.len(), 1);
    let object = blocks[0].as_object().ok_or("block 0 should be [Object]")?;
    assert_eq!(object.line, 1);
    assert_eq!(object.states, vec!["a.csv"]);
    Ok(())
}

#[test]
fn function_key_and_section_kind_helpers() -> TestResult {
    assert_eq!(FunctionKey::ALL.len(), 13);
    let expected = [
        (FunctionKey::State, "StateFunction"),
        (FunctionKey::TranslateX, "TranslateXFunction"),
        (FunctionKey::TranslateY, "TranslateYFunction"),
        (FunctionKey::TranslateZ, "TranslateZFunction"),
        (FunctionKey::RotateX, "RotateXFunction"),
        (FunctionKey::RotateY, "RotateYFunction"),
        (FunctionKey::RotateZ, "RotateZFunction"),
        (FunctionKey::TextureShiftX, "TextureShiftXFunction"),
        (FunctionKey::TextureShiftY, "TextureShiftYFunction"),
        (FunctionKey::ScaleX, "ScaleXFunction"),
        (FunctionKey::ScaleY, "ScaleYFunction"),
        (FunctionKey::ScaleZ, "ScaleZFunction"),
        (FunctionKey::TrackFollower, "TrackFollowerFunction"),
    ];
    for (key, name) in expected {
        assert_eq!(key.key_name(), name);
        assert_eq!(key.to_string(), name);
        assert_eq!(FunctionKey::from_key_name(name), Some(key));
        assert_eq!(
            FunctionKey::from_key_name(&format!("  {}  ", name.to_ascii_lowercase())),
            Some(key)
        );
    }
    assert_eq!(FunctionKey::from_key_name("TranslateXFunctionRPN"), None);
    assert_eq!(FunctionKey::from_key_name("TranslateXScript"), None);
    assert_eq!(FunctionKey::from_key_name("StateScript"), None);
    assert_eq!(FunctionKey::from_key_name("State"), None);
    assert_eq!(FunctionKey::from_key_name("not a key"), None);

    assert_eq!(
        AnimatedSectionKind::from_section_name("Object"),
        AnimatedSectionKind::Object
    );
    assert_eq!(
        AnimatedSectionKind::from_section_name(" [OBJECT] "),
        AnimatedSectionKind::Object
    );
    assert_eq!(
        AnimatedSectionKind::from_section_name("include"),
        AnimatedSectionKind::Include
    );
    assert_eq!(
        AnimatedSectionKind::from_section_name("StateChangeSound"),
        AnimatedSectionKind::StateChangeSound
    );
    assert_eq!(
        AnimatedSectionKind::from_section_name("SOUND"),
        AnimatedSectionKind::Sound
    );
    assert_eq!(
        AnimatedSectionKind::from_section_name("Whatever"),
        AnimatedSectionKind::Unknown
    );
    assert_eq!(AnimatedSectionKind::Object.name(), "Object");
    assert_eq!(
        AnimatedSectionKind::StateChangeSound.name(),
        "StateChangeSound"
    );
    assert!(!AnimatedSectionKind::Include.is_preserved());
    assert!(!AnimatedSectionKind::Object.is_preserved());
    assert!(AnimatedSectionKind::Sound.is_preserved());
    assert!(AnimatedSectionKind::StateChangeSound.is_preserved());
    assert!(AnimatedSectionKind::Unknown.is_preserved());
    Ok(())
}

#[test]
fn reads_bom_and_writes_original_and_utf8_encodings() -> TestResult {
    let directory = tempdir()?;
    let text = sample_lf();
    let bom_bytes = encode_text(&text, TextEncoding::Utf8Bom)?;
    assert!(bom_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    let source = directory.path().join("bom.animated");
    fs::write(&source, &bom_bytes)?;

    let mut document = read_animated(&source)?;
    assert_eq!(document.encoding(), TextEncoding::Utf8Bom);
    // read_text_file strips the BOM from the text but records the encoding.
    assert_eq!(document.render(), text);
    assert_eq!(document.render_bytes()?, bom_bytes);

    let saved = directory.path().join("saved.animated");
    document.save_original(&saved)?;
    assert_eq!(fs::read(&saved)?, bom_bytes);

    // Explicit UTF-8 export is plain UTF-8 without a BOM.
    let utf8_path = directory.path().join("export.animated");
    document.save_utf8(&utf8_path)?;
    assert_eq!(fs::read(&utf8_path)?, text.as_bytes());
    let auto = read_animated(&utf8_path)?;
    assert_eq!(auto.encoding(), TextEncoding::Utf8);
    assert_eq!(auto.render(), text);

    // After a patch the original save path still emits a BOM.
    document.set_object_position(0, [2.0, 0.0, 0.0])?;
    let patched = directory.path().join("patched.animated");
    document.save_original(&patched)?;
    let patched_bytes = fs::read(&patched)?;
    assert!(patched_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
    assert!(document.render().contains("PoSiTiOn  =  2, 0, 0"));
    let reread = read_animated(&patched)?;
    assert_eq!(reread.encoding(), TextEncoding::Utf8Bom);
    assert_eq!(reread.render(), document.render());
    assert_eq!(reread.render_bytes()?, patched_bytes);

    // Explicit encoding overrides the recorded one without mutating the
    // document's encoding.
    let explicit = directory.path().join("explicit.animated");
    document.save_with_encoding(&explicit, TextEncoding::Utf8)?;
    assert_eq!(fs::read(&explicit)?, document.render().as_bytes());
    assert_eq!(document.encoding(), TextEncoding::Utf8Bom);

    // Text passed directly with a BOM keeps it in the first raw line so that
    // render() reproduces the input, while render_bytes() round-trips it.
    let direct_text = format!("\u{feff}{text}");
    let direct = parse_animated(&direct_text, Path::new("direct-bom.animated"))?;
    assert_eq!(direct.encoding(), TextEncoding::Utf8Bom);
    assert_eq!(direct.render(), direct_text);
    assert_eq!(direct.object_count(), 3);
    assert_eq!(direct.include_count(), 1);
    assert_eq!(direct.render_bytes()?, direct_text.as_bytes());
    let direct_saved = directory.path().join("direct.animated");
    direct.save_original(&direct_saved)?;
    assert_eq!(fs::read(&direct_saved)?, direct_text.as_bytes());

    // A BOM directly in front of a section header is ignored for parsing and
    // retained in the rendered first line.
    let direct_header = "\u{feff}[Object]\nStates = a.csv\nStateFunction = 1\n";
    let direct_doc = parse_animated(direct_header, Path::new("direct-header.animated"))?;
    assert_eq!(direct_doc.encoding(), TextEncoding::Utf8Bom);
    assert_eq!(direct_doc.object_count(), 1);
    assert_eq!(direct_doc.include_count(), 0);
    assert_eq!(direct_doc.render(), direct_header);
    let direct_blocks = direct_doc.blocks()?;
    assert_eq!(direct_blocks.len(), 1);
    assert_eq!(direct_blocks[0].line(), 1);
    let direct_object = direct_blocks[0]
        .as_object()
        .ok_or("block 0 should be [Object]")?;
    assert_eq!(direct_object.states, vec!["a.csv"]);
    assert_eq!(direct_object.state_function_source.as_deref(), Some("1"));
    Ok(())
}

/// Builds the Big5 fixture (traditional Chinese comments and file names).
fn big5_text() -> String {
    [
        "; 香港站動畫物件測試",
        "; 保留原有註解與編碼",
        "[Include]",
        "Position = 10, 20, 30",
        "物件/月台.csv",
        "[Object]",
        "; 第一個物件",
        "Position = 1, 2, 3",
        "States = 狀態一.csv, 狀態二.csv",
        "StateFunction = value == 0",
        "[Sound]",
        "FileName = 聲音/按鈕.wav",
    ]
    .join("\n")
        + "\n"
}

/// Builds the Shift-JIS fixture (Japanese comments and file names).
fn shift_jis_text() -> String {
    [
        "; 日本語のアニメーション設定テスト",
        "; コメントとエンコーディングを保持する",
        "[Object]",
        "; 最初のオブジェクト",
        "Position = 1, 2, 3",
        "States = 状態一.csv, 状態二.csv",
        "StateFunction = value == 0",
        "TranslateXFunction = if[doors > 0.5, 1, 0]",
        "[Sound]",
        "FileName = 音声/クリック.wav",
    ]
    .join("\n")
        + "\n"
}

#[test]
fn big5_encoding_round_trip_and_utf8_export() -> TestResult {
    let text = big5_text();
    let bytes = encode_text(&text, TextEncoding::Big5)?;
    let directory = tempdir()?;
    let source = directory.path().join("big5.animated");
    fs::write(&source, &bytes)?;

    let mut document = read_animated_with_encoding(&source, Some(TextEncoding::Big5))?;
    assert_eq!(document.encoding(), TextEncoding::Big5);
    assert_eq!(document.render(), text);
    assert_eq!(document.render_bytes()?, bytes);
    let blocks = document.blocks()?;
    // Blocks: leading comment preamble, [Include], [Object], [Sound].
    assert_eq!(blocks.len(), 4);
    assert_eq!(blocks[0].kind(), AnimatedSectionKind::Unknown);
    let include = blocks[1]
        .as_include()
        .ok_or("block 1 should be [Include]")?;
    assert_eq!(include.files, vec!["物件/月台.csv"]);
    let object = blocks[2].as_object().ok_or("block 2 should be [Object]")?;
    assert_eq!(object.states, vec!["狀態一.csv", "狀態二.csv"]);

    // Unmodified save reproduces the legacy bytes exactly.
    let saved = directory.path().join("saved.animated");
    document.save_original(&saved)?;
    assert_eq!(fs::read(&saved)?, bytes);
    let saved2 = directory.path().join("saved2.animated");
    document.save(&saved2)?;
    assert_eq!(fs::read(&saved2)?, bytes);

    // Patch and save in the original encoding.
    document.set_object_position(0, [4.5, 5.5, 6.5])?;
    assert!(document.render().contains("Position = 4.5, 5.5, 6.5"));
    assert!(document.render().contains("; 第一個物件"));
    assert!(document.render().contains("; 保留原有註解與編碼"));
    let patched = directory.path().join("patched-big5.animated");
    document.save_original(&patched)?;
    let patched_bytes = fs::read(&patched)?;
    assert_ne!(patched_bytes, bytes);
    let reread = read_animated_with_encoding(&patched, Some(TextEncoding::Big5))?;
    assert_eq!(reread.encoding(), TextEncoding::Big5);
    assert_eq!(reread.render(), document.render());
    assert_eq!(
        reread
            .blocks()?
            .get(2)
            .and_then(AnimatedBlock::as_object)
            .ok_or("block 2 should be [Object]")?
            .position,
        [4.5, 5.5, 6.5]
    );

    // Explicit UTF-8 export is valid UTF-8 and auto-detects as UTF-8.
    let utf8_path = directory.path().join("export.animated");
    document.save_utf8(&utf8_path)?;
    let utf8_bytes = fs::read(&utf8_path)?;
    assert_eq!(utf8_bytes, document.render().as_bytes());
    assert_eq!(std::str::from_utf8(&utf8_bytes)?, document.render());
    let auto = read_animated(&utf8_path)?;
    assert_eq!(auto.encoding(), TextEncoding::Utf8);
    assert_eq!(auto.render(), document.render());
    assert_eq!(
        auto.blocks()?
            .get(1)
            .and_then(AnimatedBlock::as_include)
            .ok_or("block 1 should be [Include]")?
            .files,
        vec!["物件/月台.csv"]
    );

    // Explicitly asking for an incompatible encoding reports an error.
    let incompatible = directory.path().join("incompatible.animated");
    match document.save_with_encoding(&incompatible, TextEncoding::ShiftJis) {
        Err(FormatError::Encoding { path, .. }) => assert_eq!(path, incompatible),
        other => return Err(format!("expected an encoding error, got {other:?}").into()),
    }
    assert!(!incompatible.exists());
    Ok(())
}

#[test]
fn shift_jis_encoding_round_trip() -> TestResult {
    let text = shift_jis_text();
    let bytes = encode_text(&text, TextEncoding::ShiftJis)?;
    let directory = tempdir()?;
    let source = directory.path().join("sjis.animated");
    fs::write(&source, &bytes)?;

    let mut document = read_animated_with_encoding(&source, Some(TextEncoding::ShiftJis))?;
    assert_eq!(document.encoding(), TextEncoding::ShiftJis);
    assert_eq!(document.render(), text);
    assert_eq!(document.render_bytes()?, bytes);

    let blocks = document.blocks()?;
    // Blocks: leading comment preamble, [Object], [Sound].
    assert_eq!(blocks.len(), 3);
    assert_eq!(blocks[0].kind(), AnimatedSectionKind::Unknown);
    let object = blocks[1].as_object().ok_or("block 1 should be [Object]")?;
    assert_eq!(object.states, vec!["状態一.csv", "状態二.csv"]);
    assert_eq!(
        object
            .function(FunctionKey::TranslateX)
            .map(|f| f.evaluate(&FunctionContext::new().with_variable("doors", 1.0))),
        Some(1.0)
    );
    assert_eq!(
        blocks[2]
            .as_preserved()
            .ok_or("block 2 should be [Sound]")?
            .raw,
        "[Sound]\nFileName = 音声/クリック.wav\n"
    );

    let saved = directory.path().join("saved-sjis.animated");
    document.save_original(&saved)?;
    assert_eq!(fs::read(&saved)?, bytes);

    document.set_object_function(0, FunctionKey::RotateZ, "value * 2")?;
    assert!(document.render().contains("RotateZFunction = value * 2"));
    let patched = directory.path().join("patched-sjis.animated");
    document.save_original(&patched)?;
    let reread = read_animated_with_encoding(&patched, Some(TextEncoding::ShiftJis))?;
    assert_eq!(reread.encoding(), TextEncoding::ShiftJis);
    assert_eq!(reread.render(), document.render());
    assert!(reread
        .render()
        .contains("; 日本語のアニメーション設定テスト"));
    assert!(reread.render().contains("; 最初のオブジェクト"));

    let utf8_path = directory.path().join("export-sjis.animated");
    document.save_utf8(&utf8_path)?;
    assert_eq!(fs::read(&utf8_path)?, document.render().as_bytes());
    Ok(())
}

#[test]
fn auto_detects_legacy_encodings() -> TestResult {
    let directory = tempdir()?;

    let big5 = big5_text();
    let big5_path = directory.path().join("auto-big5.animated");
    fs::write(&big5_path, encode_text(&big5, TextEncoding::Big5)?)?;
    let big5_doc = read_animated(&big5_path)?;
    assert_eq!(big5_doc.encoding(), TextEncoding::Big5);
    assert_eq!(big5_doc.render(), big5);
    assert_eq!(
        big5_doc.render_bytes()?,
        encode_text(&big5, TextEncoding::Big5)?
    );

    let sjis = shift_jis_text();
    let sjis_path = directory.path().join("auto-sjis.animated");
    fs::write(&sjis_path, encode_text(&sjis, TextEncoding::ShiftJis)?)?;
    let sjis_doc = read_animated(&sjis_path)?;
    assert_eq!(sjis_doc.encoding(), TextEncoding::ShiftJis);
    assert_eq!(sjis_doc.render(), sjis);
    assert_eq!(
        sjis_doc.render_bytes()?,
        encode_text(&sjis, TextEncoding::ShiftJis)?
    );
    Ok(())
}

/// Encodes text as UTF-16 with a byte-order mark.
fn utf16_bytes(text: &str, little_endian: bool) -> Vec<u8> {
    let mut bytes = if little_endian {
        vec![0xFF, 0xFE]
    } else {
        vec![0xFE, 0xFF]
    };
    for unit in text.encode_utf16() {
        let pair = if little_endian {
            unit.to_le_bytes()
        } else {
            unit.to_be_bytes()
        };
        bytes.extend_from_slice(&pair);
    }
    bytes
}

#[test]
fn utf16_bom_files_are_decoded_and_preserved() -> TestResult {
    // Mirrors real legacy animated objects shipped as UTF-16LE with a BOM.
    let text = "[INCLUDE]\nER20.csv\n\n\n\n[Object]\nStates=roues.csv\nPosition= 0.000, 0.490, 6.860\nRotateXFunction=Value+((Delta*Speed)/0.365)\n\n\n\n[Object]\nStates=roues.csv\nPosition= 0.000, 0.490,-6.860\nRotateXFunction=Value+((Delta*Speed)/0.365)\n";
    let directory = tempdir()?;
    for little_endian in [true, false] {
        let label = if little_endian { "le" } else { "be" };
        let bytes = utf16_bytes(text, little_endian);
        let source = directory.path().join(format!("utf16-{label}.animated"));
        fs::write(&source, &bytes)?;

        let mut document = read_animated(&source)?;
        assert!(document.is_utf16(), "{label}: expected UTF-16 detection");
        // TextEncoding has no UTF-16 variant; the canonical export encoding is
        // reported while is_utf16() records the real state.
        assert_eq!(document.encoding(), TextEncoding::Utf8);
        assert_eq!(document.render(), text, "{label}: render");
        assert_eq!(document.render_bytes()?, bytes, "{label}: unmodified bytes");
        assert_eq!(document.object_count(), 2);
        assert_eq!(document.include_count(), 1);
        let blocks = document.blocks()?;
        assert_eq!(blocks.len(), 3);
        let include = blocks[0]
            .as_include()
            .ok_or("block 0 should be [Include]")?;
        assert_eq!(include.files, vec!["ER20.csv"]);
        let first = blocks[1].as_object().ok_or("block 1 should be [Object]")?;
        assert_eq!(first.position, [0.0, 0.49, 6.86]);
        assert_eq!(
            first.function_source(FunctionKey::RotateX),
            Some("Value+((Delta*Speed)/0.365)")
        );
        assert_eq!(
            first
                .function(FunctionKey::RotateX)
                .map(|formula| formula.evaluate_zero()),
            Some(0.0)
        );

        // Unmodified save round-trips the UTF-16 bytes exactly.
        let saved = directory.path().join(format!("saved-{label}.animated"));
        document.save_original(&saved)?;
        assert_eq!(fs::read(&saved)?, bytes, "{label}: unmodified save");

        // A patch rewrites only the intended line and saves back as UTF-16
        // with the same byte order and BOM.
        document.set_object_position(1, [1.0, 2.0, -3.5])?;
        assert!(
            document.render().contains("Position= 1, 2, -3.5"),
            "{label}: rendered: {}",
            document.render()
        );
        let patched = directory.path().join(format!("patched-{label}.animated"));
        document.save_original(&patched)?;
        let patched_bytes = fs::read(&patched)?;
        assert_ne!(patched_bytes, bytes);
        let expected = utf16_bytes(&document.render(), little_endian);
        assert_eq!(patched_bytes, expected, "{label}: patched UTF-16 bytes");
        assert_eq!(
            document.render_bytes()?,
            expected,
            "{label}: patched render_bytes"
        );
        let expected_bom: [u8; 2] = if little_endian {
            [0xFF, 0xFE]
        } else {
            [0xFE, 0xFF]
        };
        assert!(patched_bytes.starts_with(&expected_bom));

        let reread = read_animated(&patched)?;
        assert!(reread.is_utf16());
        assert_eq!(reread.render(), document.render());
        assert_eq!(reread.render_bytes()?, patched_bytes);
        let reread_blocks = reread.blocks()?;
        let second = reread_blocks[2]
            .as_object()
            .ok_or("block 2 should be [Object]")?;
        assert_eq!(second.position, [1.0, 2.0, -3.5]);
        assert_eq!(reread.object_count(), 2);

        // Explicit UTF-8 export converts the document to plain UTF-8.
        let utf8_path = directory.path().join(format!("export-{label}.animated"));
        document.save_utf8(&utf8_path)?;
        assert_eq!(fs::read(&utf8_path)?, document.render().as_bytes());
        let auto = read_animated(&utf8_path)?;
        assert!(!auto.is_utf16());
        assert_eq!(auto.encoding(), TextEncoding::Utf8);
        assert_eq!(auto.render(), document.render());
    }
    Ok(())
}

#[test]
fn read_missing_file_returns_io_error_with_path() -> TestResult {
    let directory = tempdir()?;
    let missing = directory.path().join("does-not-exist.animated");
    match read_animated(&missing) {
        Err(FormatError::Io { path, .. }) => assert_eq!(path, missing),
        other => return Err(format!("expected an I/O error, got {other:?}").into()),
    }
    match read_animated_with_encoding(&missing, Some(TextEncoding::ShiftJis)) {
        Err(FormatError::Io { path, .. }) => assert_eq!(path, missing),
        other => return Err(format!("expected an I/O error, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn blocks_reparse_the_current_document_after_each_patch() -> TestResult {
    let mut document = sample_document()?;
    let initial = document.blocks()?;
    assert_eq!(document.blocks()?, initial);
    assert_eq!(initial.len(), 9);

    document.set_object_position(1, [9.0, 8.0, 7.0])?;
    document.set_object_refresh_rate(2, 12.5)?;
    document.set_object_states(0, &["only.csv".to_owned()])?;
    let updated = document.blocks()?;
    assert_eq!(updated.len(), initial.len());
    assert_eq!(updated[3].line(), 33);
    let second = updated[3].as_object().ok_or("block 3 should be [Object]")?;
    assert_eq!(second.position, [9.0, 8.0, 7.0]);
    let third = updated[4].as_object().ok_or("block 4 should be [Object]")?;
    assert_eq!(third.refresh_rate, 12.5);
    // The third object lacked both keys, so both were appended after its
    // trailing blank line, before `[Sound]`.
    assert_eq!(
        third.function_source(FunctionKey::State),
        Some("Round[value]")
    );
    let first = updated[2].as_object().ok_or("block 2 should be [Object]")?;
    assert_eq!(first.states, vec!["only.csv"]);
    assert_eq!(
        first.function_source(FunctionKey::TrackFollower),
        Some("0.5 * trackDistance + 1.25")
    );
    let sound = updated[5]
        .as_preserved()
        .ok_or("block 5 should be [Sound]")?;
    assert_eq!(sound.kind, AnimatedSectionKind::Sound);
    assert_eq!(sound.line, 46);
    assert_eq!(sound.raw, sample_raw(45, 50));
    let text = document.render();
    assert!(text.contains("RefreshRate = 12.5"));
    assert!(document.blocks()? == updated);
    Ok(())
}
