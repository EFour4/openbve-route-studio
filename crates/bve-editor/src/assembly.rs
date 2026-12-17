//! Preview `.animated` assembly.
//!
//! openBVE `.animated` objects are recursive collections of `[Object]` and
//! `[Include]` sections with function-driven transforms. The editor renders a
//! deterministic preview snapshot:
//!
//! * every `StateFunction` is evaluated with a fixed daytime context using
//!   `bve-formats`'s ties-to-even evaluator; an out-of-range/negative result
//!   hides the object, matching openBVE;
//! * `TranslateX/Y/ZFunction` values (metres) and `RotateX/Y/ZFunction` values
//!   (radians) are evaluated at preview time and composed as a static local transform;
//! * each object has independent X/Y texture shifts at the same preview time;
//! * missing, unsupported or cyclic references are reported as warnings and
//!   skipped instead of failing the whole route.
//!
//! The result is a flat list of mesh-file references with native left-handed
//! `f64` local transforms. Actual mesh parsing/texture loading happens in the
//! asset worker.

use std::path::{Path, PathBuf};

use bve_core::TrackPos;
use bve_formats::{read_animated, AnimatedBlock, FunctionKey as Key, IncludeBlock, ObjectBlock};
use glam::{DMat4, DVec2, DVec3};

use crate::paths::LoadContext;

/// Maximum `.animated` include/state recursion depth.
const MAX_DEPTH: usize = 16;
/// File extensions tried when an animated reference omits or mistypes one.
pub(crate) const MESH_EXTENSIONS: &[&str] = &["b3d", "csv", "obj", "x", "animated"];
/// State/include extensions that may themselves be `.animated`.
pub(crate) const ANIMATED_EXTENSIONS: &[&str] = &["animated", "b3d", "csv", "obj", "x"];

/// Align refreshes to the simulation clock, including after seeking.
pub(crate) fn sampled_time(time: f64, interval: f64) -> f64 {
    if interval > 0. {
        let steps = time / interval;
        // Decimal timestamps such as 0.3 / 0.1 can straddle a tick by one ulp.
        let nearest = steps.round();
        let tick = if (steps - nearest).abs() <= f64::EPSILON * steps.abs() {
            nearest
        } else {
            steps.floor()
        };
        let sampled = tick * interval;
        if sampled.is_finite() {
            return sampled;
        }
    }
    time
}

/// Native motion relative to Position, and unwrapped texture shift. Asset
/// previews use a straight local +Z track for TrackFollowerFunction.
pub(crate) fn local_motion(object: &ObjectBlock, value: impl Fn(Key) -> f64) -> (DMat4, DVec2) {
    let mut delta = DVec3::Z * value(Key::TrackFollower);
    for (axis, key) in
        object
            .translation_axes
            .iter()
            .zip([Key::TranslateX, Key::TranslateY, Key::TranslateZ])
    {
        delta += DVec3::from(*axis) * value(key);
    }
    let mut rotation = DMat4::IDENTITY;
    for (axis, key) in object
        .rotation_axes
        .iter()
        .zip([Key::RotateX, Key::RotateY, Key::RotateZ])
    {
        let angle = value(key);
        if angle != 0. {
            if let Some(direction) = DVec3::from(*axis).try_normalize() {
                rotation = DMat4::from_axis_angle(direction, angle) * rotation;
            }
        }
    }
    let mut shift = DVec2::ZERO;
    for (axis, key) in object
        .texture_axes
        .iter()
        .zip([Key::TextureShiftX, Key::TextureShiftY])
    {
        shift += DVec2::from(*axis) * value(key);
    }
    let scale = DVec3::new(value(Key::ScaleX), value(Key::ScaleY), value(Key::ScaleZ));
    (
        DMat4::from_translation(delta) * rotation * DMat4::from_scale(scale),
        shift,
    )
}

/// One mesh reference emitted by preview assembly.
#[derive(Clone, Debug)]
pub struct AssemblyPart {
    /// Resolved mesh or nested animated file.
    pub mesh_path: PathBuf,
    /// Native left-handed transform relative to the root `.animated` object.
    pub local_transform: DMat4,
    /// Per-object texture translation in repeat units.
    pub uv_shift: [f64; 2],
    /// Human-readable trace (`[Object] states[0]`, nested include names).
    pub label: String,
}

/// Flat preview assembly of an `.animated` file.
#[derive(Clone, Debug, Default)]
pub struct AssemblyResult {
    aspect: u32,
    /// Emitted mesh parts. Nested `.animated` states/includes are flattened.
    pub parts: Vec<AssemblyPart>,
    /// Non-fatal issues encountered while resolving parts.
    pub warnings: Vec<String>,
}

/// Assembles an `.animated` file at preview time state.
///
/// Returns `Err` only when the root file itself cannot be read or parsed;
/// missing nested files become warnings and are skipped.
pub fn assemble_animated(path: &Path, context: &LoadContext) -> Result<AssemblyResult, String> {
    assemble_at_aspect(path, context, 0)
}

/// Evaluate every nested state, transform and atlas expression at the same aspect.
pub fn assemble_at_aspect(
    path: &Path,
    context: &LoadContext,
    aspect: u32,
) -> Result<AssemblyResult, String> {
    let mut result = AssemblyResult {
        aspect,
        ..Default::default()
    };
    let mut stack = Vec::new();
    assemble_path(
        path,
        context,
        DMat4::IDENTITY,
        "",
        0,
        &mut stack,
        &mut result,
    );
    Ok(result)
}

fn assemble_path(
    path: &Path,
    context: &LoadContext,
    parent: DMat4,
    label_prefix: &str,
    depth: usize,
    stack: &mut Vec<PathBuf>,
    result: &mut AssemblyResult,
) {
    if depth > MAX_DEPTH {
        result.warnings.push(format!(
            "animated recursion depth exceeded at {}",
            path.display()
        ));
        return;
    }
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if stack.iter().any(|entry| entry == &canonical) {
        result.warnings.push(format!(
            "cyclic animated reference skipped: {}",
            path.display()
        ));
        return;
    }
    match extension_lower(path).as_deref() {
        Some("animated") => {}
        Some("b3d") | Some("csv") | Some("obj") | Some("x") => {
            result.parts.push(AssemblyPart {
                mesh_path: path.to_path_buf(),
                local_transform: parent,
                uv_shift: [0.; 2],
                label: label_text(label_prefix, path),
            });
            return;
        }
        _ => {
            result.warnings.push(format!(
                "unsupported animated reference skipped: {}",
                path.display()
            ));
            return;
        }
    }

    let document = match read_animated(path) {
        Ok(document) => document,
        Err(error) => {
            result.warnings.push(format!(
                "failed to parse animated {}: {error}",
                path.display()
            ));
            return;
        }
    };
    let blocks = match document.blocks() {
        Ok(blocks) => blocks,
        Err(error) => {
            result.warnings.push(format!(
                "failed to read animated blocks {}: {error}",
                path.display()
            ));
            return;
        }
    };
    stack.push(canonical);
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
    for (block_index, block) in blocks.iter().enumerate() {
        match block {
            AnimatedBlock::Include(include) => {
                let label = format!("{label_prefix}[Include #{block_index}]");
                assemble_include(
                    include, base_dir, context, parent, &label, depth, stack, result,
                );
            }
            AnimatedBlock::Object(object) => {
                let label = format!("{label_prefix}[Object #{block_index}]");
                assemble_object(
                    object, base_dir, context, parent, &label, depth, stack, result,
                );
            }
            AnimatedBlock::Preserved(_) => {}
        }
    }
    stack.pop();
}

#[allow(clippy::too_many_arguments)]
fn assemble_include(
    include: &IncludeBlock,
    base_dir: &Path,
    context: &LoadContext,
    parent: DMat4,
    label: &str,
    depth: usize,
    stack: &mut Vec<PathBuf>,
    result: &mut AssemblyResult,
) {
    let include_parent = parent * DMat4::from_translation(vec3(include.position));
    for file in &include.files {
        let Some(resolved) = context.resolve_reference(base_dir, file, ANIMATED_EXTENSIONS) else {
            result
                .warnings
                .push(format!("{label}: include not found: {file}"));
            continue;
        };
        let child_label = format!("{label}/{file}");
        assemble_path(
            &resolved,
            context,
            include_parent,
            &child_label,
            depth + 1,
            stack,
            result,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn assemble_object(
    object: &ObjectBlock,
    base_dir: &Path,
    context: &LoadContext,
    parent: DMat4,
    label: &str,
    depth: usize,
    stack: &mut Vec<PathBuf>,
    result: &mut AssemblyResult,
) {
    if object.states.is_empty() {
        return;
    }
    let preview = bve_formats::function::FunctionContext::new()
        .with_variable("totalstates", object.states.len() as f64)
        .with_variable("section", f64::from(result.aspect))
        .with_variable(
            "time",
            sampled_time(18. * 3600. + 27. * 60. + 8., object.refresh_rate),
        )
        .with_variable("trackdistance", 5.)
        .with_variable("distancenextstation", 100.);
    let state_index = match &object.state_function {
        Some(function) => function.evaluate_state(&preview, object.states.len()),
        None => Some(0),
    };
    let Some(state_index) = state_index else {
        // Preview hides this object (or selected an out-of-range state).
        return;
    };
    let Some(state_file) = object.states.get(state_index) else {
        return;
    };
    let Some(resolved) = context.resolve_reference(base_dir, state_file, MESH_EXTENSIONS) else {
        result.warnings.push(format!(
            "{label}: state[{state_index}] not found: {state_file}"
        ));
        return;
    };

    let (motion, shift) = local_motion(object, |key| {
        object
            .function(key)
            .map_or(key.neutral(), |f| f.evaluate(&preview))
    });
    let local = parent * DMat4::from_translation(object.position.into()) * motion;
    if !local.is_finite() || !shift.is_finite() {
        result
            .warnings
            .push(format!("{label}: non-finite animated transform"));
        return;
    }

    let first = result.parts.len();
    let state_label = format!("{label}/state[{state_index}] {state_file}");
    assemble_path(
        &resolved,
        context,
        local,
        &state_label,
        depth + 1,
        stack,
        result,
    );
    for part in &mut result.parts[first..] {
        part.uv_shift = [
            (part.uv_shift[0] + shift.x).rem_euclid(1.),
            (part.uv_shift[1] + shift.y).rem_euclid(1.),
        ];
    }
}

fn vec3(values: [f64; 3]) -> glam::DVec3 {
    glam::DVec3::new(values[0], values[1], values[2])
}

fn extension_lower(path: &Path) -> Option<String> {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
}

fn label_text(prefix: &str, path: &Path) -> String {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    if prefix.is_empty() {
        name
    } else {
        format!("{prefix} -> {name}")
    }
}

/// Convenience helper for `.animated` placement debug labels: format the
/// track position alongside the assembly label.
#[must_use]
pub fn positioned_label(track_pos: TrackPos, label: &str) -> String {
    format!("{:.1} m: {label}", track_pos.0)
}

#[cfg(test)]
mod tests {
    use super::assemble_animated;
    use crate::paths::LoadContext;
    use bve_formats::read_animated;
    use glam::DVec3;
    use std::fs;

    #[test]
    fn refresh_boundaries_are_stable_at_decimal_ticks() {
        assert!((super::sampled_time(0.3, 0.1) - 0.3).abs() < 1e-12);
        assert_eq!(super::sampled_time(0.299, 0.1), 0.2);
        assert_eq!(super::sampled_time(0.299, 0.), 0.299);
    }

    fn write(dir: &std::path::Path, name: &str, text: &str) -> std::path::PathBuf {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            if let Err(error) = fs::create_dir_all(parent) {
                panic!("mkdir: {error}");
            }
        }
        if let Err(error) = fs::write(&path, text) {
            panic!("write: {error}");
        }
        path
    }

    fn context_for(dir: &std::path::Path) -> LoadContext {
        LoadContext {
            route_dir: dir.to_path_buf(),
            object_roots: vec![dir.to_path_buf()],
            ..Default::default()
        }
    }

    #[test]
    fn preview_shift_is_local_to_each_object() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        write(dir.path(), "digit.csv", "mesh");
        let path = write(
            dir.path(),
            "lcd.animated",
            "[Object]
States=digit.csv
TextureShiftXFunction=trackdistance / 10
TextureShiftYFunction=0.1*floor[time/60]
[Object]
States=digit.csv",
        );
        let result = assemble_animated(&path, &context_for(dir.path()))?;
        assert_eq!(result.parts[0].uv_shift[0], 0.5);
        assert!((result.parts[0].uv_shift[1] - 0.7).abs() < 1e-9);
        assert_eq!(result.parts[1].uv_shift, [0.; 2]);
        Ok(())
    }

    #[test]
    fn zero_state_selects_first_state_and_applies_position() {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("tempdir: {error}"),
        };
        write(dir.path(), "off.b3d", "off");
        write(dir.path(), "on.b3d", "on");
        let animated = write(
            dir.path(),
            "test.animated",
            "[Object]\nPosition = 1, 2, 3\nStates = off.b3d, on.b3d\nStateFunction = value > 0.5\n",
        );
        let context = context_for(dir.path());
        let result = match assemble_animated(&animated, &context) {
            Ok(result) => result,
            Err(error) => panic!("assembly failed: {error}"),
        };
        assert_eq!(result.parts.len(), 1);
        assert!(result.parts[0].mesh_path.ends_with("off.b3d"));
        let origin = result.parts[0]
            .local_transform
            .transform_point3(DVec3::ZERO);
        assert!((origin - DVec3::new(1.0, 2.0, 3.0)).length() < 1e-12);
    }

    #[test]
    fn static_translate_and_rotate_are_applied_at_zero() {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("tempdir: {error}"),
        };
        write(dir.path(), "state.b3d", "state");
        let animated = write(
            dir.path(),
            "test.animated",
            "[Object]\nStates = state.b3d\nTranslateXFunction = 5\nTranslateYFunction = -1\nRotateYFunction = -0.1745\n",
        );
        let context = context_for(dir.path());
        let result = match assemble_animated(&animated, &context) {
            Ok(result) => result,
            Err(error) => panic!("assembly failed: {error}"),
        };
        assert_eq!(result.parts.len(), 1);
        let transform = result.parts[0].local_transform;
        let origin = transform.transform_point3(DVec3::ZERO);
        assert!((origin - DVec3::new(5.0, -1.0, 0.0)).length() < 1e-12);
        let forward = transform.transform_vector3(DVec3::Z);
        let expected = DVec3::new((-0.1745_f64).sin(), 0.0, (-0.1745_f64).cos());
        assert!((forward - expected).length() < 1e-12);
    }

    #[test]
    fn include_position_offsets_nested_meshes() {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("tempdir: {error}"),
        };
        write(dir.path(), "mesh.b3d", "mesh");
        write(
            dir.path(),
            "part.animated",
            "[Object]\nPosition = 0, 1, 0\nStates = mesh.b3d\n",
        );
        let animated = write(
            dir.path(),
            "root.animated",
            "[Include]\nPosition = 10, 0, 0\npart.animated\n",
        );
        let context = context_for(dir.path());
        let result = match assemble_animated(&animated, &context) {
            Ok(result) => result,
            Err(error) => panic!("assembly failed: {error}"),
        };
        assert_eq!(result.parts.len(), 1);
        let origin = result.parts[0]
            .local_transform
            .transform_point3(DVec3::ZERO);
        assert!((origin - DVec3::new(10.0, 1.0, 0.0)).length() < 1e-12);
    }

    #[test]
    fn hidden_state_and_missing_state_produce_no_parts_with_warning() {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("tempdir: {error}"),
        };
        write(dir.path(), "only.b3d", "mesh");
        let animated = write(
            dir.path(),
            "hidden.animated",
            "[Object]\nStates = only.b3d, only.b3d\nStateFunction = 5\n",
        );
        let context = context_for(dir.path());
        let hidden = match assemble_animated(&animated, &context) {
            Ok(result) => result,
            Err(error) => panic!("assembly failed: {error}"),
        };
        assert!(hidden.parts.is_empty());

        let animated = write(
            dir.path(),
            "missing.animated",
            "[Object]\nStates = absent.b3d\n",
        );
        let missing = match assemble_animated(&animated, &context) {
            Ok(result) => result,
            Err(error) => panic!("assembly failed: {error}"),
        };
        assert!(missing.parts.is_empty());
        assert!(missing
            .warnings
            .iter()
            .any(|warning| warning.contains("absent.b3d")));
    }

    #[test]
    fn cyclic_include_is_reported_and_terminated() {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("tempdir: {error}"),
        };
        write(dir.path(), "a.animated", "[Include]\na.animated\n");
        let context = context_for(dir.path());
        let result = match assemble_animated(&dir.path().join("a.animated"), &context) {
            Ok(result) => result,
            Err(error) => panic!("assembly failed: {error}"),
        };
        assert!(result.parts.is_empty());
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.contains("cyclic")));
    }

    #[test]
    fn real_style_signal_zero_state_is_read_by_bve_formats() {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("tempdir: {error}"),
        };
        write(dir.path(), "sig_R.b3d", "r");
        write(dir.path(), "sig_Y.b3d", "y");
        let text =
            "[Object]\nStates = sig_R.b3d, sig_Y.b3d\nStateFunction = if[section <= 0, 0, 1]\n";
        let path = write(dir.path(), "sig.animated", text);
        let document = match read_animated(&path) {
            Ok(document) => document,
            Err(error) => panic!("read_animated: {error}"),
        };
        assert_eq!(document.object_count(), 1);
        let context = context_for(dir.path());
        let result = match assemble_animated(&path, &context) {
            Ok(result) => result,
            Err(error) => panic!("assembly failed: {error}"),
        };
        assert_eq!(result.parts.len(), 1);
        assert!(result.parts[0].mesh_path.ends_with("sig_R.b3d"));
    }
}
