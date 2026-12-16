//! Read-only real-world compatibility diagnostic for an openBVE route.
//!
//! Usage:
//! ```text
//! cargo run -p bve-core --example smoke_real_route -- "F:\path\to\route.csv"
//! ```
//!
//! The tool never writes to the route tree. It loads the route and all includes
//! into memory, checks byte-exact CST round-trip, reports syntax/index stress
//! metrics, verifies `Railway/Object` (and `Sound`) root discovery, and then
//! parses every resolved `.csv`, `.b3d`, `.obj`, and `.animated` asset that the
//! route references (following `.animated` States/Include references too).
//!
//! Exit status is `0` only when the root and all loaded files round-trip
//! byte-exactly, the route parses, object/Sound roots are discovered, the route
//! integrates, and mesh/animated parse survival is strictly greater than 99%.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::SystemTime;

use bve_core::{
    parse_invocation, resolve_case_insensitive_path, AssetEntry, AssetKind, AssetRoots,
    IntegrationOptions, RouteDocument, SignalAssetForm,
};
use bve_formats::{read_animated, read_mesh_file, read_obj, AnimatedBlock};

type ReportResult<T> = Result<T, Box<dyn std::error::Error>>;

const TARGET_EXTENSIONS: [&str; 4] = ["csv", "b3d", "obj", "animated"];
const SURVIVAL_FLOOR_PERCENT: f64 = 99.0;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(first) = args.next() else {
        print_usage();
        return ExitCode::from(2);
    };
    if first == OsStr::new("-h") || first == OsStr::new("--help") {
        print_usage();
        return ExitCode::SUCCESS;
    }
    if args.next().is_some() {
        eprintln!("error: expected exactly one route file path");
        print_usage();
        return ExitCode::from(2);
    }
    let input = PathBuf::from(first);
    match run(&input) {
        Ok(true) => {
            let _ = writeln!(io::stdout(), "\nRESULT: PASS");
            ExitCode::SUCCESS
        }
        Ok(false) => {
            let _ = writeln!(io::stdout(), "\nRESULT: FAIL (see failed checks above)");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("FATAL: {error}");
            ExitCode::FAILURE
        }
    }
}

fn print_usage() {
    eprintln!(
        "openBVE real-route compatibility diagnostic (read-only)\n\
         \n\
         Usage:\n\
           cargo run -p bve-core --example smoke_real_route -- <route.csv>\n\
         \n\
         Loads the route in memory only. No files in the route tree are written."
    );
}

fn run(input: &Path) -> ReportResult<bool> {
    let route_abs = fs::canonicalize(input)?;
    let route_dir = route_abs
        .parent()
        .ok_or_else(|| io::Error::other("route path has no parent directory"))?
        .to_path_buf();
    let snapshot_before = snapshot_dir(&route_dir)?;

    let document = RouteDocument::load(&route_abs)?;
    let root_id = document.root_id();
    let root_file = document
        .file(root_id)
        .ok_or_else(|| io::Error::other("route document has no root CST file"))?;
    let root_encoding = root_file.encoding();
    let original_root = fs::read(&route_abs)?;

    // --- 2. Lossless byte-exact CST check (root plus every loaded file). ---
    let root_serialized = document.encode_file(root_id, root_encoding)?;
    let root_diff = first_byte_difference(&original_root, &root_serialized);
    let root_exact = root_diff.is_none();
    let mut loaded_exact = 0usize;
    let mut loaded_total = 0usize;
    let mut first_loaded_diff: Option<String> = None;
    for file in document.files() {
        loaded_total = loaded_total.saturating_add(1);
        let original = fs::read(file.path())?;
        let serialized = document.encode_file(file.id(), file.encoding())?;
        if original == serialized {
            loaded_exact = loaded_exact.saturating_add(1);
        } else if first_loaded_diff.is_none() {
            let offset = first_byte_difference(&original, &serialized).unwrap_or(0);
            let (line, column) = offset_location(&original, offset);
            first_loaded_diff = Some(format!(
                "{} at offset {offset} (line {line}, column {column}); original_len={} serialized_len={}",
                file.path().display(),
                original.len(),
                serialized.len()
            ));
        }
    }

    // --- 3. Real-world syntax / semantic stress summary. ---
    let syntax = scan_syntax(&document);
    let index = document.index();
    let extent = index.extent();
    let integration = integrate_route(&document, extent);
    let station_count = index.stations.len();
    let section_count = index.sections.len();
    let beacon_count = index.beacons.len();
    let command_count = index.commands.len();
    let free_object_count = index.free_objects.len();
    let included_structure_assets = index
        .assets
        .entries()
        .iter()
        .filter(|entry| {
            matches!(entry.kind, AssetKind::Structure(_)) && entry.origin.span.file != root_id
        })
        .count();
    let included_track_commands = index
        .commands
        .iter()
        .filter(|command| command.origin.span.file != root_id)
        .count();

    // --- 4. Object/Sound root discovery and asset resolution. ---
    let roots = document.asset_roots();
    let asset_report = collect_asset_report(index.assets.entries(), roots);

    // --- 5. Batch parse every referenced mesh/animated asset. ---
    let batch = batch_parse(index.assets.entries(), roots);

    // --- 1. Read-only proof. ---
    let snapshot_after = snapshot_dir(&route_dir)?;
    let route_tree_unchanged = snapshot_before == snapshot_after;
    let root_after = fs::read(&route_abs)?;
    let root_file_unchanged = root_after == original_root;
    let read_only_ok = route_tree_unchanged && root_file_unchanged;

    let survival = batch.survival_percent();
    let survival_ok = survival > SURVIVAL_FLOOR_PERCENT;
    let object_root_ok = asset_report.railway_object_root_found;
    let sound_root_ok = asset_report.railway_sound_root_found;
    let all_ok = read_only_ok
        && root_exact
        && loaded_exact == loaded_total
        && integration.ok
        && object_root_ok
        && sound_root_ok
        && survival_ok
        && batch.failures.is_empty();

    println!("openBVE real-route compatibility diagnostic (READ-ONLY)");
    println!("route input: {}", input.display());
    println!("route file:  {}", route_abs.display());
    println!("root encoding: {}", root_encoding.label());

    // [1/5] Read-only safety
    println!("\n[1/5] Read-only safety");
    println!(
        "  route-directory snapshot: {} files, {} bytes before / {} files, {} bytes after",
        snapshot_before.entries.len(),
        snapshot_before.bytes,
        snapshot_after.entries.len(),
        snapshot_after.bytes
    );
    println!(
        "  route tree unchanged after run: {}",
        pass_fail(route_tree_unchanged)
    );
    println!(
        "  root file bytes unchanged after run: {}",
        pass_fail(root_file_unchanged)
    );
    println!("  write operations performed: 0 (loads/reads/metadata only)");

    // [2/5] Lossless CST round-trip
    println!("\n[2/5] Lossless byte-exact CST round-trip (in memory)");
    println!(
        "  root: {} original bytes, {} serialized bytes",
        original_root.len(),
        root_serialized.len()
    );
    println!("  root_byte_exact: {}", pass_fail(root_exact));
    if let Some(offset) = root_diff {
        let (line, column) = offset_location(&original_root, offset);
        println!(
            "  first difference: byte {offset} (line {line}, column {column}); original_len={} serialized_len={}",
            original_root.len(),
            root_serialized.len()
        );
    } else {
        println!("  first difference: none");
    }
    println!("  loaded files byte-exact: {loaded_exact}/{loaded_total}");
    if let Some(diff) = &first_loaded_diff {
        println!("  first loaded-file difference: {diff}");
    }

    // [3/5] Syntax stress
    println!("\n[3/5] Real-world BVE syntax / index stress");
    println!("  parsed track extent: {:.3} km", extent.0 / 1000.0);
    println!(
        "  stations: {station_count}; sections: {section_count}; beacons: {beacon_count}; commands: {command_count}"
    );
    println!(
        "  free objects: {free_object_count}; functional signals: {}; SigF: {}; limits: {}; stops: {}",
        index.functional_signals.len(),
        index.sigfs.len(),
        index.limits.len(),
        index.stops.len()
    );
    println!(
        "  loaded files: {}; physical lines: {}; expressions: {}",
        syntax.loaded_files, syntax.lines, syntax.expressions
    );
    println!(
        "  With Structure stateful blocks: {}; With Track stateful blocks: {}",
        syntax.with_structure, syntax.with_track
    );
    println!(
        "  stateful prefix inheritance across includes: included-file Structure assets={included_structure_assets}; included-file Track commands={included_track_commands}; leading-dot commands under active With context={}",
        syntax.leading_dot_commands
    );
    println!(
        "  space-separated command expressions (no parentheses): {}; .FreeObj space form: {}",
        syntax.space_separated_commands, syntax.freeobj_space_form
    );
    println!(
        "  `;;;` empty-argument sequences: {} occurrence(s) in {} expression(s)",
        syntax.triple_semicolon_occurrences, syntax.triple_semicolon_expressions
    );
    println!(
        "  comment expressions: {} (full-line: {}, inline comment expression after comma: {})",
        syntax.comment_expressions, syntax.full_line_comments, syntax.inline_comments
    );
    println!("  parse errors: 0");
    println!(
        "  parse warnings: 0 (bve-core reports malformed syntax as a path:line error and preserves unsupported commands losslessly)"
    );
    match &integration.error {
        Some(error) => println!("  block-grid spline integration: FAIL ({error})"),
        None => {
            if let Some(end) = integration.end {
                println!(
                    "  block-grid spline integration: OK ({} samples; end x={:.3}, y={:.3}, z={:.3})",
                    integration.samples, end[0], end[1], end[2]
                );
            } else {
                println!(
                    "  block-grid spline integration: OK ({} samples; empty extent)",
                    integration.samples
                );
            }
        }
    }
    if !syntax.with_structure_details.is_empty() {
        println!(
            "  stateful block evidence: {}",
            syntax.with_structure_details.join(", ")
        );
    }

    // [4/5] Root discovery + asset resolution
    println!("\n[4/5] Railway/Object + Sound root discovery and asset resolution");
    print_roots("Object", &asset_report.object_roots);
    print_roots("Sound", &asset_report.sound_roots);
    println!(
        "  sibling Railway/Object root found: {}",
        pass_fail(asset_report.railway_object_root_found)
    );
    println!(
        "  sibling Railway/Sound root found:  {}",
        pass_fail(asset_report.railway_sound_root_found)
    );
    println!(
        "  Structure.* resolved_on_disk: {}/{}",
        asset_report.structure_resolved, asset_report.structure_total
    );
    println!(
        "  Signal resolved_on_disk: {}/{} (animated={}, legacy lamp textures={}, glow files {}/{})",
        asset_report.signal_resolved,
        asset_report.signal_total,
        asset_report.signal_animated,
        asset_report.signal_legacy,
        asset_report.glow_resolved,
        asset_report.glow_total
    );
    println!(
        "  Background resolved_on_disk (extra): {}/{}",
        asset_report.background_resolved, asset_report.background_total
    );
    if asset_report.missing.is_empty() {
        println!("  unresolved asset entries: 0");
    } else {
        println!(
            "  unresolved asset entries: {} (first {} shown)",
            asset_report.missing.len(),
            asset_report.missing.len().min(10)
        );
        for missing in asset_report.missing.iter().take(10) {
            println!("    MISSING {missing}");
        }
    }

    // [5/5] Batch parse survival
    println!("\n[5/5] Batch mesh/animated parse survival (read-only)");
    print_direct_counts(&batch.direct_counts);
    print_table(&batch.counts);
    println!(
        "  parse failures: {}; unresolved transitive references: {}; non-target refs skipped: {}",
        batch.failures.len(),
        batch.unresolved_references.len(),
        batch.skipped_non_target
    );
    for failure in &batch.failures {
        println!("    FAIL {failure}");
    }
    for unresolved in batch.unresolved_references.iter().take(10) {
        println!("    UNRESOLVED {unresolved}");
    }
    if batch.unresolved_references.len() > 10 {
        println!(
            "    ... {} more unresolved references",
            batch.unresolved_references.len() - 10
        );
    }
    println!(
        "  survival rate: {:.2}% ({} / {}); required > {:.0}%: {}",
        survival,
        batch.total_parsed(),
        batch.total_referenced(),
        SURVIVAL_FLOOR_PERCENT,
        pass_fail(survival_ok)
    );

    println!("\nChecks:");
    println!("  read-only safety: {}", pass_fail(read_only_ok));
    println!(
        "  lossless byte-exact CST: {} (root {}, loaded files {}/{})",
        pass_fail(root_exact && loaded_exact == loaded_total),
        pass_fail(root_exact),
        loaded_exact,
        loaded_total
    );
    println!("  block-grid integration: {}", pass_fail(integration.ok));
    println!(
        "  Object/Sound discovery: {} (Object {}, Sound {})",
        pass_fail(object_root_ok && sound_root_ok),
        pass_fail(object_root_ok),
        pass_fail(sound_root_ok)
    );
    println!(
        "  mesh/animated survival > 99%: {} ({:.2}%)",
        pass_fail(survival_ok && batch.failures.is_empty()),
        survival
    );
    Ok(all_ok)
}

// ---------------------------------------------------------------------------
// Read-only directory snapshot
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct DirSnapshot {
    entries: BTreeMap<PathBuf, (u64, Option<SystemTime>)>,
    bytes: u64,
}

fn snapshot_dir(root: &Path) -> io::Result<DirSnapshot> {
    let mut snapshot = DirSnapshot::default();
    snapshot_into(root, &mut snapshot)?;
    Ok(snapshot)
}

fn snapshot_into(dir: &Path, snapshot: &mut DirSnapshot) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let metadata = entry.metadata()?;
        let path = entry.path();
        if metadata.is_dir() {
            snapshot_into(&path, snapshot)?;
        } else if metadata.is_file() {
            snapshot.bytes = snapshot.bytes.saturating_add(metadata.len());
            snapshot
                .entries
                .insert(path, (metadata.len(), metadata.modified().ok()));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Byte comparison and line/column reporting
// ---------------------------------------------------------------------------

fn first_byte_difference(left: &[u8], right: &[u8]) -> Option<usize> {
    let common = left.len().min(right.len());
    for index in 0..common {
        if left[index] != right[index] {
            return Some(index);
        }
    }
    (left.len() != right.len()).then_some(common)
}

fn offset_location(bytes: &[u8], offset: usize) -> (usize, usize) {
    let limit = offset.min(bytes.len());
    let mut line = 1usize;
    let mut column = 1usize;
    let mut index = 0usize;
    while index < limit {
        match bytes[index] {
            b'\r' => {
                if index + 1 < limit && bytes[index + 1] == b'\n' {
                    index = index.saturating_add(1);
                }
                line = line.saturating_add(1);
                column = 1;
            }
            b'\n' => {
                line = line.saturating_add(1);
                column = 1;
            }
            _ => column = column.saturating_add(1),
        }
        index = index.saturating_add(1);
    }
    (line, column)
}

// ---------------------------------------------------------------------------
// Syntax scan
// ---------------------------------------------------------------------------

#[derive(Default)]
struct SyntaxScan {
    loaded_files: usize,
    lines: usize,
    expressions: usize,
    with_structure: usize,
    with_track: usize,
    space_separated_commands: usize,
    leading_dot_commands: usize,
    freeobj_space_form: usize,
    triple_semicolon_expressions: usize,
    triple_semicolon_occurrences: usize,
    comment_expressions: usize,
    full_line_comments: usize,
    inline_comments: usize,
    with_structure_details: Vec<String>,
}

fn scan_syntax(document: &RouteDocument) -> SyntaxScan {
    let mut scan = SyntaxScan::default();
    for file in document.files() {
        scan.loaded_files = scan.loaded_files.saturating_add(1);
        for (line_index, line) in file.lines().iter().enumerate() {
            scan.lines = scan.lines.saturating_add(1);
            for (expression_index, expression) in line.exprs().iter().enumerate() {
                scan.expressions = scan.expressions.saturating_add(1);
                let raw = expression.raw().trim();
                if raw.is_empty() {
                    continue;
                }
                if raw.starts_with(';') {
                    scan.comment_expressions = scan.comment_expressions.saturating_add(1);
                    if expression_index == 0 {
                        scan.full_line_comments = scan.full_line_comments.saturating_add(1);
                    } else {
                        scan.inline_comments = scan.inline_comments.saturating_add(1);
                    }
                    continue;
                }
                if raw.contains(";;;") {
                    scan.triple_semicolon_expressions =
                        scan.triple_semicolon_expressions.saturating_add(1);
                    scan.triple_semicolon_occurrences = scan
                        .triple_semicolon_occurrences
                        .saturating_add(raw.matches(";;;").count());
                }
                let Some(invocation) = parse_invocation(raw) else {
                    continue;
                };
                if invocation.name.starts_with('.') {
                    scan.leading_dot_commands = scan.leading_dot_commands.saturating_add(1);
                }
                if invocation.name.eq_ignore_ascii_case("with") {
                    let Some(argument) = invocation.arg(raw, 0).map(str::trim) else {
                        continue;
                    };
                    if argument.eq_ignore_ascii_case("Structure") {
                        scan.with_structure = scan.with_structure.saturating_add(1);
                        if scan.with_structure_details.len() < 6 {
                            scan.with_structure_details.push(format!(
                                "{}:{}",
                                file.path().display(),
                                line_index.saturating_add(1)
                            ));
                        }
                    } else if argument.eq_ignore_ascii_case("Track") {
                        scan.with_track = scan.with_track.saturating_add(1);
                    }
                    continue;
                }
                if invocation.name.contains('.') && !invocation.parenthesized {
                    scan.space_separated_commands = scan.space_separated_commands.saturating_add(1);
                    if invocation.name.to_ascii_lowercase().ends_with("freeobj") {
                        scan.freeobj_space_form = scan.freeobj_space_form.saturating_add(1);
                    }
                }
            }
        }
    }
    scan
}

// ---------------------------------------------------------------------------
// Block-grid integration check
// ---------------------------------------------------------------------------

#[derive(Default)]
struct IntegrationReport {
    ok: bool,
    samples: usize,
    end: Option<[f64; 3]>,
    error: Option<String>,
}

fn integrate_route(document: &RouteDocument, extent: bve_core::TrackPos) -> IntegrationReport {
    let mut report = IntegrationReport::default();
    let index = document.index();
    match index.integrate(IntegrationOptions::to(extent)) {
        Ok(spline) => {
            report.ok = true;
            report.samples = spline.sample_count();
            if let Some(follower) = spline.follow(extent) {
                report.end = Some([
                    follower.world_position.x,
                    follower.world_position.y,
                    follower.world_position.z,
                ]);
            }
        }
        Err(error) => report.error = Some(error.to_string()),
    }
    report
}

// ---------------------------------------------------------------------------
// Asset resolution report
// ---------------------------------------------------------------------------

#[derive(Default)]
struct AssetReport {
    structure_total: usize,
    structure_resolved: usize,
    signal_total: usize,
    signal_resolved: usize,
    signal_animated: usize,
    signal_legacy: usize,
    glow_total: usize,
    glow_resolved: usize,
    background_total: usize,
    background_resolved: usize,
    missing: Vec<String>,
    object_roots: Vec<PathBuf>,
    sound_roots: Vec<PathBuf>,
    railway_object_root_found: bool,
    railway_sound_root_found: bool,
}

fn collect_asset_report(entries: &[AssetEntry], roots: &AssetRoots) -> AssetReport {
    let mut report = AssetReport {
        object_roots: roots.object_roots().to_vec(),
        sound_roots: roots.sound_roots().to_vec(),
        railway_object_root_found: roots
            .object_roots()
            .iter()
            .any(|root| is_railway_sibling(root, "Object")),
        railway_sound_root_found: roots
            .sound_roots()
            .iter()
            .any(|root| is_railway_sibling(root, "Sound")),
        ..AssetReport::default()
    };
    for entry in entries {
        match entry.kind {
            AssetKind::Structure(_) => {
                report.structure_total = report.structure_total.saturating_add(1);
                if entry.exists {
                    report.structure_resolved = report.structure_resolved.saturating_add(1);
                } else {
                    report.missing.push(describe_missing(entry, "Structure.*"));
                }
            }
            AssetKind::Signal => {
                report.signal_total = report.signal_total.saturating_add(1);
                if entry.exists {
                    report.signal_resolved = report.signal_resolved.saturating_add(1);
                } else {
                    report.missing.push(describe_missing(entry, "Signal"));
                }
                match entry.signal_form {
                    Some(SignalAssetForm::AnimatedObject) => {
                        report.signal_animated = report.signal_animated.saturating_add(1);
                    }
                    Some(SignalAssetForm::LegacyLampTextures) => {
                        report.signal_legacy = report.signal_legacy.saturating_add(1);
                    }
                    None => {}
                }
                if entry.glow_declared_path.is_some() {
                    report.glow_total = report.glow_total.saturating_add(1);
                    if entry.glow_exists == Some(true) {
                        report.glow_resolved = report.glow_resolved.saturating_add(1);
                    } else if let Some(glow) = &entry.glow_resolved_path {
                        report.missing.push(format!(
                            "Signal({}) glow -> {}",
                            entry.index,
                            glow.display()
                        ));
                    }
                }
            }
            AssetKind::Background => {
                report.background_total = report.background_total.saturating_add(1);
                if entry.exists {
                    report.background_resolved = report.background_resolved.saturating_add(1);
                } else {
                    report.missing.push(describe_missing(entry, "Background"));
                }
            }
        }
    }
    report
}

fn describe_missing(entry: &AssetEntry, label: &str) -> String {
    format!(
        "{label} declared `{}` -> candidate {}",
        entry.declared_path,
        entry.resolved_path.display()
    )
}

fn is_railway_sibling(root: &Path, expected_name: &str) -> bool {
    root.file_name()
        .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(expected_name))
        && root
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("Railway"))
}

fn print_roots(label: &str, roots: &[PathBuf]) {
    if roots.is_empty() {
        println!("  {label} root(s): <not discovered>");
    } else {
        println!(
            "  {label} root(s): {}",
            roots
                .iter()
                .map(|root| root.display().to_string())
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
}

// ---------------------------------------------------------------------------
// Batch parse of referenced mesh/animated assets
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum AssetFormat {
    Csv,
    B3d,
    Obj,
    Animated,
}

impl AssetFormat {
    fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        if extension.eq_ignore_ascii_case("csv") {
            Some(Self::Csv)
        } else if extension.eq_ignore_ascii_case("b3d") {
            Some(Self::B3d)
        } else if extension.eq_ignore_ascii_case("obj") {
            Some(Self::Obj)
        } else if extension.eq_ignore_ascii_case("animated") {
            Some(Self::Animated)
        } else {
            None
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Csv => ".csv",
            Self::B3d => ".b3d",
            Self::Obj => ".obj",
            Self::Animated => ".animated",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Csv => 0,
            Self::B3d => 1,
            Self::Obj => 2,
            Self::Animated => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct FormatCount {
    referenced: usize,
    parsed: usize,
}

#[derive(Default)]
struct BatchReport {
    direct_counts: [usize; 4],
    counts: [FormatCount; 4],
    failures: Vec<String>,
    unresolved_references: Vec<String>,
    skipped_non_target: usize,
}

impl BatchReport {
    fn total_referenced(&self) -> usize {
        self.counts.iter().map(|count| count.referenced).sum()
    }

    fn total_parsed(&self) -> usize {
        self.counts.iter().map(|count| count.parsed).sum()
    }

    fn survival_percent(&self) -> f64 {
        let referenced = self.total_referenced();
        if referenced == 0 {
            100.0
        } else {
            (self.total_parsed() as f64 / referenced as f64) * 100.0
        }
    }
}

fn batch_parse(entries: &[AssetEntry], roots: &AssetRoots) -> BatchReport {
    let mut report = BatchReport::default();
    let mut direct: BTreeSet<PathBuf> = BTreeSet::new();
    for entry in entries {
        if entry.exists
            && entry.resolved_path.is_file()
            && AssetFormat::from_path(&entry.resolved_path).is_some()
        {
            direct.insert(canonical_key(&entry.resolved_path));
        }
        if entry.glow_exists == Some(true) {
            if let Some(glow) = &entry.glow_resolved_path {
                if glow.is_file() && AssetFormat::from_path(glow).is_some() {
                    direct.insert(canonical_key(glow));
                }
            }
        }
    }
    for path in &direct {
        if let Some(format) = AssetFormat::from_path(path) {
            report.direct_counts[format.index()] =
                report.direct_counts[format.index()].saturating_add(1);
        }
    }

    let mut queue: VecDeque<PathBuf> = direct.iter().cloned().collect();
    let mut visited: BTreeSet<PathBuf> = BTreeSet::new();
    while let Some(path) = queue.pop_front() {
        if !visited.insert(path.clone()) {
            continue;
        }
        let Some(format) = AssetFormat::from_path(&path) else {
            continue;
        };
        report.counts[format.index()].referenced =
            report.counts[format.index()].referenced.saturating_add(1);
        let parsed = match format {
            AssetFormat::Csv | AssetFormat::B3d => match read_mesh_file(&path) {
                Ok(_) => true,
                Err(error) => {
                    report.failures.push(error.to_string());
                    false
                }
            },
            AssetFormat::Obj => match read_obj(&path) {
                Ok(_) => true,
                Err(error) => {
                    report.failures.push(error.to_string());
                    false
                }
            },
            AssetFormat::Animated => match read_animated(&path) {
                Ok(document) => match document.blocks() {
                    Ok(blocks) => {
                        collect_animated_references(
                            &blocks,
                            &path,
                            roots,
                            &mut queue,
                            &mut report.unresolved_references,
                            &mut report.skipped_non_target,
                        );
                        true
                    }
                    Err(error) => {
                        report.failures.push(error.to_string());
                        false
                    }
                },
                Err(error) => {
                    report.failures.push(error.to_string());
                    false
                }
            },
        };
        if parsed {
            report.counts[format.index()].parsed =
                report.counts[format.index()].parsed.saturating_add(1);
        }
    }
    report
}

fn canonical_key(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn collect_animated_references(
    blocks: &[AnimatedBlock],
    animated_path: &Path,
    roots: &AssetRoots,
    queue: &mut VecDeque<PathBuf>,
    unresolved: &mut Vec<String>,
    skipped_non_target: &mut usize,
) {
    let mut raw_references: Vec<&str> = Vec::new();
    for block in blocks {
        match block {
            AnimatedBlock::Include(include) => {
                raw_references.extend(include.files.iter().map(String::as_str));
            }
            AnimatedBlock::Object(object) => {
                raw_references.extend(object.states.iter().map(String::as_str));
            }
            AnimatedBlock::Preserved(_) => {}
        }
    }
    for raw in raw_references {
        let cleaned = raw.trim().trim_matches(['"', '\'']);
        if cleaned.is_empty() {
            continue;
        }
        let normalized = cleaned.replace('\\', "/");
        let reference = Path::new(&normalized);
        if reference.extension().is_some()
            && !reference
                .extension()
                .and_then(OsStr::to_str)
                .is_some_and(|extension| {
                    TARGET_EXTENSIONS
                        .iter()
                        .any(|target| extension.eq_ignore_ascii_case(target))
                })
        {
            *skipped_non_target = skipped_non_target.saturating_add(1);
            continue;
        }
        match resolve_animated_reference(animated_path, &normalized, roots) {
            Some(resolved) => {
                if AssetFormat::from_path(&resolved).is_some() {
                    queue.push_back(canonical_key(&resolved));
                } else {
                    *skipped_non_target = skipped_non_target.saturating_add(1);
                }
            }
            None => unresolved.push(format!("{} -> `{}`", animated_path.display(), cleaned)),
        }
    }
}

fn resolve_animated_reference(
    base: &Path,
    normalized: &str,
    roots: &AssetRoots,
) -> Option<PathBuf> {
    let reference = Path::new(normalized);
    let mut candidates = Vec::new();
    if reference.is_absolute() {
        candidates.push(reference.to_path_buf());
    } else {
        if let Some(parent) = base.parent() {
            candidates.push(parent.join(reference));
        }
        for root in roots.object_roots() {
            candidates.push(root.join(reference));
        }
        candidates.push(roots.route_dir().join(reference));
    }
    let extensionless = reference.extension().is_none();
    for candidate in &candidates {
        if let Some(found) = resolve_case_insensitive_path(candidate) {
            if found.is_file() {
                return Some(found);
            }
        }
        if extensionless {
            for extension in TARGET_EXTENSIONS {
                let mut with_extension = candidate.clone();
                with_extension.set_extension(extension);
                if let Some(found) = resolve_case_insensitive_path(&with_extension) {
                    if found.is_file() {
                        return Some(found);
                    }
                }
            }
        }
    }
    None
}

fn print_direct_counts(direct: &[usize; 4]) {
    let total: usize = direct.iter().sum();
    println!(
        "  direct route references (unique): csv={}, b3d={}, obj={}, animated={} (total {total})",
        direct[0], direct[1], direct[2], direct[3]
    );
    println!(
        "  referenced set below = direct references + transitive animated States/Include closure"
    );
}

fn print_table(counts: &[FormatCount; 4]) {
    let mut text = String::new();
    let _ = writeln!(
        text,
        "  +------------+------------+--------+--------+----------+"
    );
    let _ = writeln!(
        text,
        "  | Format     | Referenced | Parsed | Failed | Survival |"
    );
    let _ = writeln!(
        text,
        "  +------------+------------+--------+--------+----------+"
    );
    let mut referenced_total = 0usize;
    let mut parsed_total = 0usize;
    let formats = [
        AssetFormat::Csv,
        AssetFormat::B3d,
        AssetFormat::Obj,
        AssetFormat::Animated,
    ];
    for format in formats {
        let count = counts[format.index()];
        referenced_total = referenced_total.saturating_add(count.referenced);
        parsed_total = parsed_total.saturating_add(count.parsed);
        let failed = count.referenced.saturating_sub(count.parsed);
        let survival = if count.referenced == 0 {
            100.0
        } else {
            (count.parsed as f64 / count.referenced as f64) * 100.0
        };
        let _ = writeln!(
            text,
            "  | {:<10} | {:>10} | {:>6} | {:>6} | {:>7.2}% |",
            format.label(),
            count.referenced,
            count.parsed,
            failed,
            survival
        );
    }
    let failed_total = referenced_total.saturating_sub(parsed_total);
    let survival = if referenced_total == 0 {
        100.0
    } else {
        (parsed_total as f64 / referenced_total as f64) * 100.0
    };
    let _ = writeln!(
        text,
        "  +------------+------------+--------+--------+----------+"
    );
    let _ = writeln!(
        text,
        "  | {:<10} | {:>10} | {:>6} | {:>6} | {:>7.2}% |",
        "TOTAL", referenced_total, parsed_total, failed_total, survival
    );
    let _ = writeln!(
        text,
        "  +------------+------------+--------+--------+----------+"
    );
    print!("{text}");
}

fn pass_fail(value: bool) -> &'static str {
    if value {
        "PASS"
    } else {
        "FAIL"
    }
}
