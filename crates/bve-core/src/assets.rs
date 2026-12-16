//! Route asset dictionaries (`Structure.*`, backgrounds, and `Signal` loads)
//! with cross-platform path normalisation and case-insensitive resolution.
//!
//! openBVE routes address model and texture files by a numeric table index and
//! a path relative to the `Railway/Object` folder (with the route directory as
//! a practical fallback). Routes authored on Windows routinely use backslashes
//! and casing that differs from the actual files, so resolution is deliberately
//! separator-agnostic and case-insensitive on every platform.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::model::CommandOrigin;
use crate::units::{BackgroundIndex, SignalIndex, StructureId};

/// The kind of a `Structure.*` asset table entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StructureKind {
    /// `Structure.Rail` — running rail / track structures.
    Rail,
    /// `Structure.FreeObj` — free-placed objects.
    FreeObj,
    /// `Structure.WallL` — left walls.
    WallL,
    /// `Structure.WallR` — right walls.
    WallR,
    /// `Structure.DikeL` — left dikes.
    DikeL,
    /// `Structure.DikeR` — right dikes.
    DikeR,
    /// `Structure.FormL` — left form panels.
    FormL,
    /// `Structure.FormR` — right form panels.
    FormR,
    /// `Structure.FormCL` — left centre form panels.
    FormCL,
    /// `Structure.FormCR` — right centre form panels.
    FormCR,
    /// `Structure.RoofL` — left roof panels.
    RoofL,
    /// `Structure.RoofR` — right roof panels.
    RoofR,
    /// `Structure.RoofCL` — left centre roof panels.
    RoofCL,
    /// `Structure.RoofCR` — right centre roof panels.
    RoofCR,
    /// `Structure.CrackL` — left rail cracks.
    CrackL,
    /// `Structure.CrackR` — right rail cracks.
    CrackR,
    /// Pole table selected by the number of additional rails.
    Pole(crate::RailIndex),
    /// `Structure.Ground` — ground planes.
    Ground,
    /// `Structure.Beacon` — beacon/transponder structures.
    Beacon,
}

impl StructureKind {
    /// Returns the suffix used in `Structure.<Name>(index)` commands.
    #[must_use]
    pub const fn command_suffix(self) -> &'static str {
        match self {
            Self::Rail => "Rail",
            Self::FreeObj => "FreeObj",
            Self::WallL => "WallL",
            Self::WallR => "WallR",
            Self::DikeL => "DikeL",
            Self::DikeR => "DikeR",
            Self::FormL => "FormL",
            Self::FormR => "FormR",
            Self::FormCL => "FormCL",
            Self::FormCR => "FormCR",
            Self::RoofL => "RoofL",
            Self::RoofR => "RoofR",
            Self::RoofCL => "RoofCL",
            Self::RoofCR => "RoofCR",
            Self::CrackL => "CrackL",
            Self::CrackR => "CrackR",
            Self::Pole(_) => "Pole",
            Self::Ground => "Ground",
            Self::Beacon => "Beacon",
        }
    }

    /// Parses a case-insensitive `Structure.*` suffix.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "rail" => Some(Self::Rail),
            "freeobj" | "object" => Some(Self::FreeObj),
            "walll" => Some(Self::WallL),
            "wallr" => Some(Self::WallR),
            "dikel" => Some(Self::DikeL),
            "diker" => Some(Self::DikeR),
            "forml" => Some(Self::FormL),
            "formr" => Some(Self::FormR),
            "formcl" => Some(Self::FormCL),
            "formcr" => Some(Self::FormCR),
            "roofl" => Some(Self::RoofL),
            "roofr" => Some(Self::RoofR),
            "roofcl" => Some(Self::RoofCL),
            "roofcr" => Some(Self::RoofCR),
            "crackl" => Some(Self::CrackL),
            "crackr" => Some(Self::CrackR),
            "ground" => Some(Self::Ground),
            "beacon" => Some(Self::Beacon),
            _ => None,
        }
    }

    /// Single-index structure kinds in documentation order.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[
            Self::Rail,
            Self::FreeObj,
            Self::WallL,
            Self::WallR,
            Self::DikeL,
            Self::DikeR,
            Self::FormL,
            Self::FormR,
            Self::FormCL,
            Self::FormCR,
            Self::RoofL,
            Self::RoofR,
            Self::RoofCL,
            Self::RoofCR,
            Self::CrackL,
            Self::CrackR,
            Self::Ground,
            Self::Beacon,
        ]
    }
}

/// Identifies one dictionary in the route asset index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    /// One of the `Structure.*` model tables.
    Structure(StructureKind),
    /// `Texture.Background(i)` / `Structure.Background(i)` / `Track.Back(i)`.
    Background,
    /// `Signal(i).Load`.
    Signal,
}

/// How a `Signal(i).Load` entry behaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalAssetForm {
    /// A modern animated-object signal (`.animated`).
    AnimatedObject,
    /// A legacy relay/lamp-texture signal: a static base mesh plus numbered
    /// signal textures (and an optional glow object).
    LegacyLampTextures,
}

/// One successfully parsed asset-table declaration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetEntry {
    /// Dictionary this entry belongs to.
    pub kind: AssetKind,
    /// Numeric table index. Structure and signal indexes are non-negative;
    /// background indexes are also stored here for uniform iteration.
    pub index: i64,
    /// Path exactly as authored (trimmed, without surrounding quotes).
    pub declared_path: String,
    /// Resolved path. When [`AssetEntry::exists`] is true this is the path
    /// found on disk; otherwise it is the preferred conventional candidate
    /// (object-root-relative, then route-relative).
    pub resolved_path: PathBuf,
    /// Whether the declared asset exists on disk (including case-insensitive
    /// and extensionless resolution).
    pub exists: bool,
    /// For legacy signals, the optional glow object path as authored.
    pub glow_declared_path: Option<String>,
    /// For legacy signals, the resolved glow object path.
    pub glow_resolved_path: Option<PathBuf>,
    /// Whether the optional glow object exists on disk.
    pub glow_exists: Option<bool>,
    /// Signal classification; `None` for non-signal assets.
    pub signal_form: Option<SignalAssetForm>,
    /// Lossless CST back-reference for the declaration line.
    pub origin: CommandOrigin,
}

impl AssetEntry {
    /// Returns the structure index when this is a `Structure.*` entry.
    #[must_use]
    pub fn structure_index(&self) -> Option<StructureId> {
        match self.kind {
            AssetKind::Structure(_) => i32::try_from(self.index).ok().map(StructureId),
            AssetKind::Background | AssetKind::Signal => None,
        }
    }

    /// Returns the signal index when this is a `Signal` entry.
    #[must_use]
    pub fn signal_index(&self) -> Option<SignalIndex> {
        (self.kind == AssetKind::Signal)
            .then(|| usize::try_from(self.index).ok())
            .flatten()
            .map(SignalIndex)
    }

    /// Returns the background index when this is a background entry.
    #[must_use]
    pub fn background_index(&self) -> Option<BackgroundIndex> {
        (self.kind == AssetKind::Background)
            .then(|| u32::try_from(self.index).ok())
            .flatten()
            .map(BackgroundIndex)
    }
}

/// Filesystem roots used to resolve route asset paths.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetRoots {
    route_dir: PathBuf,
    object_roots: Vec<PathBuf>,
    #[serde(default)]
    sound_roots: Vec<PathBuf>,
}

impl AssetRoots {
    /// Existing train libraries in either conventional layout.
    pub fn train_roots(&self) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        // An exported copy can keep an explicit Object root in its original
        // library. Look there as well as beside the active route.
        let bases = std::iter::once(&self.route_dir).chain(self.object_roots.first());
        for dir in bases.flat_map(|p| p.ancestors().take(8)) {
            for path in [dir.join("Train"), dir.join("Railway/Train")] {
                if path.is_dir() {
                    push_unique(&mut roots, path)
                }
            }
        }
        roots
    }

    /// Discovers conventional `Object` and `Sound` roots for a route file.
    ///
    /// An explicit object root is tried first. Standard layouts
    /// (`.../Railway/Route/<name>/file.csv` beside `.../Railway/Object` and
    /// `.../Railway/Sound`) are discovered by walking ancestors. The route
    /// directory remains the fallback for asset paths.
    #[must_use]
    pub fn discover(route_path: &Path, explicit_object_root: Option<&Path>) -> Self {
        let absolute_route = absolute_clean(route_path);
        let route_dir = absolute_route
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let mut object_roots = Vec::new();
        let mut sound_roots = Vec::new();
        if let Some(explicit) = explicit_object_root {
            push_unique(&mut object_roots, absolute_clean(explicit));
        }

        for ancestor in route_dir.ancestors().take(8) {
            let mut object_candidates = vec![
                ancestor.join("Object"),
                ancestor.join("Railway").join("Object"),
            ];
            let mut sound_candidates = vec![
                ancestor.join("Sound"),
                ancestor.join("Railway").join("Sound"),
            ];
            if ancestor
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("Route"))
            {
                if let Some(parent) = ancestor.parent() {
                    object_candidates.push(parent.join("Object"));
                    sound_candidates.push(parent.join("Sound"));
                }
            }
            if ancestor
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("Railway"))
            {
                object_candidates.push(ancestor.join("Object"));
                sound_candidates.push(ancestor.join("Sound"));
            }
            for candidate in object_candidates {
                if candidate.is_dir() {
                    push_unique(&mut object_roots, absolute_clean(&candidate));
                }
            }
            for candidate in sound_candidates {
                if candidate.is_dir() {
                    push_unique(&mut sound_roots, absolute_clean(&candidate));
                }
            }
        }
        Self {
            route_dir,
            object_roots,
            sound_roots,
        }
    }

    /// Creates roots with an explicit route directory and object roots.
    #[must_use]
    pub fn new(route_dir: impl Into<PathBuf>, object_roots: Vec<PathBuf>) -> Self {
        let route_dir = absolute_clean(&route_dir.into());
        let mut roots = Vec::new();
        for root in object_roots {
            push_unique(&mut roots, absolute_clean(&root));
        }
        Self {
            route_dir,
            object_roots: roots,
            sound_roots: Vec::new(),
        }
    }

    /// Adds explicit `Railway/Sound` roots to these resolution roots.
    #[must_use]
    pub fn with_sound_roots(mut self, sound_roots: Vec<PathBuf>) -> Self {
        for root in sound_roots {
            push_unique(&mut self.sound_roots, absolute_clean(&root));
        }
        self
    }

    /// The route's directory.
    #[must_use]
    pub fn route_dir(&self) -> &Path {
        &self.route_dir
    }

    /// Discovered/explicit `Railway/Object` roots in resolution order.
    #[must_use]
    pub fn object_roots(&self) -> &[PathBuf] {
        &self.object_roots
    }

    /// Discovered/explicit `Railway/Sound` roots in discovery order.
    #[must_use]
    pub fn sound_roots(&self) -> &[PathBuf] {
        &self.sound_roots
    }

    /// The first discovered `Railway/Sound` root, if any.
    #[must_use]
    pub fn sound_root(&self) -> Option<&Path> {
        self.sound_roots.first().map(PathBuf::as_path)
    }

    /// Resolves a declared asset path, returning `(resolved_path, exists)`.
    ///
    /// Backslashes and forward slashes are both accepted. Object roots are
    /// tried before the route directory. Missing extensions are retried with
    /// openBVE's common static/animated extensions (`.b3d`, `.csv`,
    /// `.animated`, `.x`, `.obj`), and every candidate is matched
    /// case-insensitively when the exact casing does not exist.
    #[must_use]
    pub fn resolve(&self, declared: &str) -> (PathBuf, bool) {
        self.resolve_from(declared, None)
    }
    /// Search order for one asset declaration. Pass the directory of the
    /// declaring file for include-relative lookups. This performs no file IO,
    /// so diagnostics can explain fallbacks without re-reading directories.
    pub fn resolution_candidates(
        &self,
        declared: &str,
        dir: Option<&Path>,
    ) -> impl Iterator<Item = PathBuf> {
        let raw =
            declared.trim_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ';'));
        let normalized = raw.replace('\\', "/");
        let declared_path = Path::new(&normalized);
        let mut candidates = Vec::new();
        if declared_path.is_absolute() {
            candidates.push(absolute_clean(declared_path));
        } else {
            for root in &self.object_roots {
                candidates.push(absolute_clean(&root.join(declared_path)));
            }
            if let Some(dir) = dir.filter(|d| *d != self.route_dir) {
                candidates.push(absolute_clean(&dir.join(declared_path)));
                candidates.push(absolute_clean(&dir.join("Object").join(declared_path)));
            }
            candidates.push(absolute_clean(&self.route_dir.join(declared_path)));
        }

        let extensions = if declared_path.extension().is_none() {
            &["b3d", "csv", "animated", "x", "obj"][..]
        } else {
            &[]
        };
        candidates.into_iter().flat_map(move |candidate| {
            std::iter::once(candidate.clone()).chain(
                extensions
                    .iter()
                    .map(move |ext| candidate.with_extension(ext)),
            )
        })
    }

    fn resolve_from(&self, declared: &str, dir: Option<&Path>) -> (PathBuf, bool) {
        let mut paths = self.resolution_candidates(declared, dir).peekable();
        let fallback = paths.peek().cloned().unwrap_or_default();
        match paths.find_map(|path| resolve_case_insensitive_path(&path)) {
            Some(found) => (found, true),
            None => (fallback, false),
        }
    }

    /// Resolves a declared asset path and returns only an existing file path.
    #[must_use]
    pub fn resolve_existing(&self, declared: &str) -> Option<PathBuf> {
        let (path, exists) = self.resolve(declared);
        exists.then_some(path)
    }
}

/// All asset dictionaries declared by a route.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetDictionary {
    entries: Vec<AssetEntry>,
    roots: AssetRoots,
}

impl AssetDictionary {
    /// Builds a dictionary from parsed declarations, sorted by dictionary and
    /// index. Later declarations of the same key replace earlier ones, matching
    /// openBVE's dictionary assignment behaviour.
    pub(crate) fn from_declarations(
        roots: AssetRoots,
        declarations: Vec<(AssetDeclaration, CommandOrigin)>,
        files: &std::collections::BTreeMap<crate::FileId, crate::CstFile>,
    ) -> Self {
        clear_directory_cache();
        let mut entries: Vec<AssetEntry> = Vec::new();
        let mut positions: HashMap<(AssetKind, i64), usize> = HashMap::new();
        for (declaration, origin) in declarations {
            let dir = files.get(&origin.span.file).and_then(|f| f.path().parent());
            let entry = entry_from_declaration(&roots, declaration, origin, dir);
            let key = (entry.kind, entry.index);
            if let Some(&existing) = positions.get(&key) {
                entries[existing] = entry;
            } else {
                positions.insert(key, entries.len());
                entries.push(entry);
            }
        }
        entries.sort_by(|left, right| {
            left.kind
                .cmp(&right.kind)
                .then_with(|| left.index.cmp(&right.index))
        });
        clear_directory_cache();
        Self { entries, roots }
    }

    /// Creates an empty dictionary with resolution roots.
    #[must_use]
    pub fn new(roots: AssetRoots) -> Self {
        Self {
            entries: Vec::new(),
            roots,
        }
    }

    /// All entries in `(kind, index)` order.
    #[must_use]
    pub fn entries(&self) -> &[AssetEntry] {
        &self.entries
    }

    /// Resolution roots used while this dictionary was built.
    #[must_use]
    pub fn roots(&self) -> &AssetRoots {
        &self.roots
    }

    /// Returns whether no asset declarations were found.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Looks up a `Structure.*` entry.
    #[must_use]
    pub fn structure(&self, kind: StructureKind, index: StructureId) -> Option<&AssetEntry> {
        let index = i64::from(index.get());
        self.entries
            .iter()
            .find(|entry| entry.kind == AssetKind::Structure(kind) && entry.index == index)
    }

    /// Looks up a background entry.
    #[must_use]
    pub fn background(&self, index: BackgroundIndex) -> Option<&AssetEntry> {
        let index = i64::from(index.get());
        self.entries
            .iter()
            .find(|entry| entry.kind == AssetKind::Background && entry.index == index)
    }

    /// Looks up a signal entry.
    #[must_use]
    pub fn signal(&self, index: SignalIndex) -> Option<&AssetEntry> {
        let index = i64::try_from(index.get()).ok()?;
        self.entries
            .iter()
            .find(|entry| entry.kind == AssetKind::Signal && entry.index == index)
    }

    /// Looks up an entry by kind and raw numeric index.
    #[must_use]
    pub fn get(&self, kind: AssetKind, index: i64) -> Option<&AssetEntry> {
        self.entries
            .iter()
            .find(|entry| entry.kind == kind && entry.index == index)
    }
}

/// `path` with separators normalised and `.` / `..` collapsed lexically.
#[must_use]
pub fn normalize_asset_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                out.push(component.as_os_str());
            }
        }
    }
    out
}

/// Resolves an absolute candidate path case-insensitively.
///
/// Every component is matched against actual directory entries using ASCII
/// case folding, so paths authored on Windows resolve on case-sensitive
/// filesystems and observe the on-disk casing. Windows short names such as
/// `RUNNER~1` are retained when only their long names appear in the listing.
/// Within one asset dictionary build, directory listings are cached so a
/// route with thousands of declarations reads each directory only once.
#[must_use]
pub fn resolve_case_insensitive_path(path: &Path) -> Option<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::path::absolute(path).ok()?
    };
    let mut current = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => {
                current.push(component.as_os_str());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                current.pop();
            }
            Component::Normal(name) => {
                let wanted = name.to_string_lossy().to_ascii_lowercase();
                let entries = directory_listing(&current)?;
                if let Some(matched) = entries.get(&wanted) {
                    current.push(matched);
                    continue;
                }
                // read_dir omits 8.3 aliases. Let Windows verify just that
                // component, then resume matching the remaining path normally.
                #[cfg(windows)]
                if wanted.contains('~') {
                    current.push(name);
                    if current.exists() {
                        continue;
                    }
                }
                return None;
            }
        }
    }
    // Every component was verified, so the result exists;
    // avoid a redundant metadata syscall per resolved asset on network/slow
    // volumes (a large route resolves >1,700 declarations).
    Some(current)
}

thread_local! {
    /// Per-thread directory listings used only during one asset-dictionary
    /// build. Values map lower-cased names to the real on-disk file names.
    static DIRECTORY_CACHE: RefCell<HashMap<PathBuf, Rc<HashMap<String, OsString>>>> =
        RefCell::new(HashMap::new());
}

fn clear_directory_cache() {
    DIRECTORY_CACHE.with(|cache| cache.borrow_mut().clear());
}

fn directory_listing(directory: &Path) -> Option<Rc<HashMap<String, OsString>>> {
    DIRECTORY_CACHE.with(|cache| {
        if let Some(entries) = cache.borrow().get(directory) {
            return Some(Rc::clone(entries));
        }
        let list = fs::read_dir(directory).ok()?;
        let mut entries = HashMap::new();
        for entry in list.flatten() {
            let name = entry.file_name();
            entries.insert(name.to_string_lossy().to_ascii_lowercase(), name);
        }
        let entries = Rc::new(entries);
        cache
            .borrow_mut()
            .insert(directory.to_path_buf(), Rc::clone(&entries));
        Some(entries)
    })
}

fn absolute_clean(path: &Path) -> PathBuf {
    if path.is_absolute() {
        normalize_asset_path(path)
    } else {
        let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        normalize_asset_path(&absolute)
    }
}

fn push_unique(paths: &mut Vec<PathBuf>, path: PathBuf) {
    if !paths.iter().any(|existing| existing == &path) {
        paths.push(path);
    }
}

fn entry_from_declaration(
    roots: &AssetRoots,
    declaration: AssetDeclaration,
    origin: CommandOrigin,
    dir: Option<&Path>,
) -> AssetEntry {
    match declaration {
        AssetDeclaration::Structure { kind, index, path } => {
            let (resolved_path, exists) = roots.resolve_from(&path, dir);
            AssetEntry {
                kind: AssetKind::Structure(kind),
                index,
                declared_path: path,
                resolved_path,
                exists,
                glow_declared_path: None,
                glow_resolved_path: None,
                glow_exists: None,
                signal_form: None,
                origin,
            }
        }
        AssetDeclaration::Background { index, path } => {
            let (resolved_path, exists) = roots.resolve_from(&path, dir);
            AssetEntry {
                kind: AssetKind::Background,
                index,
                declared_path: path,
                resolved_path,
                exists,
                glow_declared_path: None,
                glow_resolved_path: None,
                glow_exists: None,
                signal_form: None,
                origin,
            }
        }
        AssetDeclaration::Signal {
            index,
            path,
            glow_path,
            form,
        } => {
            let (resolved_path, exists) = roots.resolve_from(&path, dir);
            let (glow_resolved_path, glow_exists) = match glow_path.as_deref() {
                Some(glow) => {
                    let (resolved, exists) = roots.resolve_from(glow, dir);
                    (Some(resolved), Some(exists))
                }
                None => (None, None),
            };
            AssetEntry {
                kind: AssetKind::Signal,
                index,
                declared_path: path,
                resolved_path,
                exists,
                glow_declared_path: glow_path,
                glow_resolved_path,
                glow_exists,
                signal_form: Some(form),
                origin,
            }
        }
    }
}

/// A parsed asset declaration, private to route indexing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AssetDeclaration {
    Structure {
        kind: StructureKind,
        index: i64,
        path: String,
    },
    Background {
        index: i64,
        path: String,
    },
    Signal {
        index: i64,
        path: String,
        glow_path: Option<String>,
        form: SignalAssetForm,
    },
}

/// Parses an asset declaration from an expanded route expression.
///
/// Returns `None` when the expression is not an asset declaration (for
/// example `Texture.Background(0).X`, `Track.Back 0`, or non-asset commands),
/// `Some(Ok(..))` for a declaration, and `Some(Err(..))` for a malformed
/// declaration whose command is recognised.
pub(crate) fn parse_asset_declaration(
    source: &mut crate::numeric::Source<'_>,
    expanded: &str,
    with_prefix: Option<&str>,
) -> Option<Result<AssetDeclaration, String>> {
    let trimmed = expanded.trim();
    if trimmed.is_empty() || trimmed.starts_with(';') {
        return None;
    }

    let working = if trimmed.starts_with('.') {
        let prefix = with_prefix?;
        if prefix.eq_ignore_ascii_case("Structure") {
            format!("Structure{trimmed}")
        } else if prefix.eq_ignore_ascii_case("Texture") {
            format!("Texture{trimmed}")
        } else if prefix.eq_ignore_ascii_case("Signal") {
            format!("Signal{trimmed}")
        } else {
            return None;
        }
    } else {
        trimmed.to_owned()
    };

    if strip_prefix_ci(&working, "structure.").is_some() {
        return parse_structure_declaration(source, &working["structure.".len()..]);
    }
    if let Some(rest) = strip_prefix_ci(&working, "texture.background") {
        return parse_background_declaration(source, rest);
    }
    if let Some(rest) = strip_prefix_ci(&working, "track.back") {
        return parse_background_declaration(source, rest);
    }
    if strip_prefix_ci(&working, "signal").is_some() {
        return Some(parse_signal_declaration(source, &working["signal".len()..]));
    }
    None
}

fn parse_structure_declaration(
    source: &mut crate::numeric::Source<'_>,
    rest: &str,
) -> Option<Result<AssetDeclaration, String>> {
    let bytes = rest.as_bytes();
    let mut name_end = 0usize;
    while name_end < bytes.len()
        && (bytes[name_end].is_ascii_alphanumeric() || bytes[name_end] == b'_')
    {
        name_end += 1;
    }
    let name = &rest[..name_end];
    if name.eq_ignore_ascii_case("background") || name.eq_ignore_ascii_case("back") {
        return parse_background_declaration(source, &rest[name_end..]);
    }
    if name.eq_ignore_ascii_case("pole") {
        return Some(parse_pole(source, &rest[name_end..]));
    }
    let Some(kind) = StructureKind::from_name(name) else {
        // `Structure.Weather`, etc. are outside the model
        // tables this crate exposes; leave their CST lines untouched rather
        // than rejecting real routes that contain them.
        return None;
    };
    Some((|| {
        let (index, tail) = parse_indexed_head(source, &rest[name_end..], "structure index")?;
        let path = parse_plain_path(tail)?;
        Ok(AssetDeclaration::Structure { kind, index, path })
    })())
}

fn parse_pole(
    source: &mut crate::numeric::Source<'_>,
    rest: &str,
) -> Result<AssetDeclaration, String> {
    let rest = rest.trim_start();
    let (mode, index, tail) = if let Some(head) = rest.strip_prefix('(') {
        let (pair, tail) = head
            .split_once(')')
            .ok_or("missing closing pole parenthesis")?;
        let (mode, index) = pair
            .split_once([';', ','])
            .or_else(|| pair.trim().split_once(char::is_whitespace))
            .unwrap_or((pair, ""));
        (
            mode,
            index.split(';').next().unwrap_or_default().trim(),
            tail,
        )
    } else {
        let (mode, tail) = rest
            .split_once([';', ' ', '\t'])
            .ok_or("missing pole path")?;
        let tail = tail.trim_start();
        match tail.split_once([';', ' ', '\t']) {
            Some((index, path)) if index.is_empty() || index.parse::<f64>().is_ok() => {
                (mode, index, path.trim_start())
            }
            _ => (mode, "", tail),
        }
    };
    let mode = if mode.trim().is_empty() {
        0
    } else {
        source.integer(mode, "AdditionalRails")?
    };
    let kind = StructureKind::Pole(crate::RailIndex(
        u32::try_from(mode).map_err(|_| "invalid AdditionalRails")?,
    ));
    let index = if index.is_empty() {
        0
    } else {
        source.integer(index, "PoleIndex")?
    };
    if index < 0 {
        return Err("invalid PoleIndex".into());
    }
    let path = parse_optional_load_path(tail)?;
    Ok(AssetDeclaration::Structure {
        kind,
        index: i64::from(index),
        path,
    })
}

fn parse_background_declaration(
    source: &mut crate::numeric::Source<'_>,
    rest: &str,
) -> Option<Result<AssetDeclaration, String>> {
    let trimmed = rest.trim_start();
    if !trimmed.starts_with('(') {
        // `Track.Back 0` selects an already loaded background; it is not a
        // dictionary declaration.
        return None;
    }
    let parsed = (|| {
        let (index, tail) = parse_indexed_head(source, trimmed, "background index")?;
        if tail.is_empty()
            || strip_prefix_ci(tail, ".x").is_some()
            || strip_prefix_ci(tail, ".aspect").is_some()
        {
            return Err(String::from("not a declaration"));
        }
        let path = parse_optional_load_path(tail)?;
        Ok(AssetDeclaration::Background { index, path })
    })();
    match parsed {
        Ok(declaration) => Some(Ok(declaration)),
        Err(message) if message == "not a declaration" => None,
        Err(message) => Some(Err(message)),
    }
}

fn parse_signal_declaration(
    source: &mut crate::numeric::Source<'_>,
    rest: &str,
) -> Result<AssetDeclaration, String> {
    let trimmed = rest.trim_start();
    if !trimmed.starts_with('(') {
        return Err(String::from(
            "Signal asset declaration requires an index, e.g. `Signal(0).Load file.animated`",
        ));
    }
    let (index, tail) = parse_indexed_head(source, trimmed, "signal index")?;
    let path_text = strip_load_prefix(tail)?;
    let (base, glow) = match path_text.split_once(';') {
        Some((base, glow)) => {
            let base = unquote(base.trim());
            let glow = unquote(glow.trim());
            if base.is_empty() {
                return Err(String::from(
                    "Signal asset declaration has an empty object path before `;`",
                ));
            }
            (base.to_owned(), (!glow.is_empty()).then(|| glow.to_owned()))
        }
        None => (path_text.to_owned(), None),
    };
    let animated = Path::new(&base)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("animated"));
    // An `.animated` signal is always classified as an animated object, even
    // if a spurious glow argument was authored (openBVE ignores it).
    let form = if animated {
        SignalAssetForm::AnimatedObject
    } else {
        SignalAssetForm::LegacyLampTextures
    };
    Ok(AssetDeclaration::Signal {
        index,
        path: base,
        glow_path: glow,
        form,
    })
}

pub(crate) fn parse_indexed_head<'a>(
    source: &mut crate::numeric::Source<'_>,
    rest: &'a str,
    label: &str,
) -> Result<(i64, &'a str), String> {
    let trimmed = rest.trim_start();
    let Some(after_open) = trimmed.strip_prefix('(') else {
        return Err(format!("expected `(` before the {label}"));
    };
    let Some(close) = after_open.find(')') else {
        return Err(format!("missing `)` after the {label}"));
    };
    let index_text = after_open[..close].trim();
    let index = i64::from(source.integer(index_text, label)?);
    if index < 0 {
        return Err(format!("{label} must be non-negative"));
    }
    Ok((index, after_open[close + 1..].trim_start()))
}

fn parse_optional_load_path(tail: &str) -> Result<String, String> {
    let rest = strip_load_prefix(tail)?;
    let without_comment = rest.split(';').next().unwrap_or(rest);
    let path = unquote(without_comment.trim());
    if path.is_empty() {
        return Err(String::from("asset declaration is missing a file path"));
    }
    Ok(path.to_owned())
}

fn strip_load_prefix(tail: &str) -> Result<&str, String> {
    let mut rest = tail.trim_start();
    if let Some(after_load) = strip_prefix_ci(rest, ".load") {
        rest = after_load.trim_start();
        if let Some(after_equals) = rest.strip_prefix('=') {
            rest = after_equals.trim_start();
        }
    } else if let Some(after_equals) = rest.strip_prefix('=') {
        rest = after_equals.trim_start();
    } else if rest.starts_with('.') {
        return Err(format!(
            "unsupported asset suffix `{}`; expected `.Load` or a path",
            rest.split_whitespace().next().unwrap_or(rest)
        ));
    }
    Ok(rest)
}

fn parse_plain_path(tail: &str) -> Result<String, String> {
    let cleaned = tail.trim_start();
    let rest = if let Some(after_load) = strip_prefix_ci(cleaned, ".load") {
        let after_load = after_load.trim_start();
        after_load
            .strip_prefix('=')
            .map_or(after_load, str::trim_start)
    } else if let Some(after_equals) = cleaned.strip_prefix('=') {
        after_equals.trim_start()
    } else {
        cleaned
    };
    let without_comment = rest.split(';').next().unwrap_or(rest);
    let path = unquote(without_comment.trim());
    if path.is_empty() {
        return Err(String::from("asset declaration is missing a file path"));
    }
    Ok(path.to_owned())
}

fn unquote(text: &str) -> &str {
    let trimmed = text.trim();
    if trimmed.len() >= 2 {
        let bytes = trimmed.as_bytes();
        let quoted = (bytes.first() == Some(&b'"') && bytes.last() == Some(&b'"'))
            || (bytes.first() == Some(&b'\'') && bytes.last() == Some(&b'\''));
        if quoted {
            return &trimmed[1..trimmed.len() - 1];
        }
    }
    trimmed
}

fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

#[cfg(test)]
mod tests {
    use super::{
        normalize_asset_path, parse_asset_declaration, resolve_case_insensitive_path,
        AssetDeclaration, AssetDictionary, AssetKind, AssetRoots, SignalAssetForm, StructureKind,
    };
    use crate::model::CommandOrigin;
    use crate::units::{BackgroundIndex, SignalIndex, StructureId};
    use std::fs;
    use std::path::PathBuf;

    fn parse_test_asset(
        expanded: &str,
        prefix: Option<&str>,
    ) -> Option<Result<AssetDeclaration, String>> {
        parse_asset_declaration(
            &mut crate::numeric::Source::new(std::path::Path::new("test"), 1, false),
            expanded,
            prefix,
        )
    }

    fn declaration(expanded: &str, prefix: Option<&str>) -> AssetDeclaration {
        match parse_test_asset(expanded, prefix) {
            Some(Ok(value)) => value,
            other => panic!("expected declaration, got {other:?}"),
        }
    }

    #[test]
    fn parses_canonical_and_legacy_structure_syntax() {
        assert_eq!(
            declaration("Structure.Rail(3).Load rail\\track.b3d", None),
            AssetDeclaration::Structure {
                kind: StructureKind::Rail,
                index: 3,
                path: String::from("rail\\track.b3d"),
            }
        );
        assert_eq!(
            declaration(".WallL(2) Wall/Left.B3D", Some("Structure")),
            AssetDeclaration::Structure {
                kind: StructureKind::WallL,
                index: 2,
                path: String::from("Wall/Left.B3D"),
            }
        );
        assert_eq!(
            declaration(".FreeObj(7)=free.obj", Some("Structure")),
            AssetDeclaration::Structure {
                kind: StructureKind::FreeObj,
                index: 7,
                path: String::from("free.obj"),
            }
        );
    }

    #[test]
    fn parses_backgrounds_and_both_signal_forms() {
        assert_eq!(
            declaration("Texture.Background(0) back\\sky.png", None),
            AssetDeclaration::Background {
                index: 0,
                path: String::from("back\\sky.png"),
            }
        );
        assert!(parse_test_asset("Texture.Background(3).X 1", None).is_none());
        assert!(parse_test_asset("Track.Back 0", None).is_none());
        assert_eq!(
            declaration("Track.Back(4).Load route/sky.bmp", None),
            AssetDeclaration::Background {
                index: 4,
                path: String::from("route/sky.bmp"),
            }
        );

        assert_eq!(
            declaration("Signal(2).Load signal\\sig4.animated", None),
            AssetDeclaration::Signal {
                index: 2,
                path: String::from("signal\\sig4.animated"),
                glow_path: None,
                form: SignalAssetForm::AnimatedObject,
            }
        );
        assert_eq!(
            declaration("Signal(5).Load signal\\lamp; signal\\lamp_glow", None),
            AssetDeclaration::Signal {
                index: 5,
                path: String::from("signal\\lamp"),
                glow_path: Some(String::from("signal\\lamp_glow")),
                form: SignalAssetForm::LegacyLampTextures,
            }
        );
        assert_eq!(
            declaration("Signal(6).Load signal\\lamp.b3d", None),
            AssetDeclaration::Signal {
                index: 6,
                path: String::from("signal\\lamp.b3d"),
                glow_path: None,
                form: SignalAssetForm::LegacyLampTextures,
            }
        );
    }

    #[test]
    fn normalizes_separators_and_parent_components() {
        assert_eq!(
            normalize_asset_path(&PathBuf::from("a\\b/../C/./file.b3d")),
            PathBuf::from("a/C/file.b3d")
        );
    }

    #[test]
    fn resolves_case_insensitively_across_object_and_route_roots() {
        let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
        // On Windows TEMP can use different casing than the on-disk parent.
        let disk_root = resolve_case_insensitive_path(temp.path());
        let root = disk_root.as_deref().unwrap_or(temp.path());
        let route_dir = root.join("Railway").join("Route").join("Sample");
        let object_file = root
            .join("Railway")
            .join("Object")
            .join("Train Set")
            .join("Rail")
            .join("Track.B3D");
        fs::create_dir_all(&route_dir).unwrap_or_else(|error| panic!("route dir: {error}"));
        fs::create_dir_all(object_file.parent().unwrap_or(root))
            .unwrap_or_else(|error| panic!("object dir: {error}"));
        fs::write(&object_file, b"test").unwrap_or_else(|error| panic!("write: {error}"));
        let sound_dir = root.join("Railway").join("Sound");
        fs::create_dir_all(&sound_dir).unwrap_or_else(|error| panic!("sound dir: {error}"));
        let route_file = route_dir.join("route.csv");
        let roots = AssetRoots::discover(&route_file, None);
        assert!(roots
            .object_roots()
            .iter()
            .any(|path| path.ends_with("Object")));
        assert_eq!(roots.sound_root(), Some(sound_dir.as_path()));
        assert!(roots
            .sound_roots()
            .iter()
            .any(|path| path.ends_with("Sound")));

        let (resolved, exists) = roots.resolve("train set/rail/track.b3d");
        assert!(exists);
        assert_eq!(resolved, object_file);

        let attempts = roots
            .resolution_candidates("TRAIN SET\\RAIL\\track", None)
            .take(6)
            .collect::<Vec<_>>();
        assert_eq!(
            attempts
                .iter()
                .map(|p| p.extension().and_then(|e| e.to_str()))
                .collect::<Vec<_>>(),
            [
                None,
                Some("b3d"),
                Some("csv"),
                Some("animated"),
                Some("x"),
                Some("obj")
            ]
        );
        let (extensionless, exists) = roots.resolve("TRAIN SET\\RAIL\\track");
        assert!(exists);
        assert_eq!(extensionless, object_file);
    }

    #[test]
    fn dictionary_lookup_uses_strong_index_types() {
        let roots = AssetRoots::default();
        let origin = CommandOrigin {
            node: crate::CstNodeId(1),
            span: crate::Span::default(),
        };
        let dict = AssetDictionary::from_declarations(
            roots,
            vec![
                (
                    AssetDeclaration::Structure {
                        kind: StructureKind::Beacon,
                        index: 9,
                        path: String::from("beacon.b3d"),
                    },
                    origin,
                ),
                (
                    AssetDeclaration::Background {
                        index: 2,
                        path: String::from("sky.png"),
                    },
                    origin,
                ),
                (
                    AssetDeclaration::Signal {
                        index: 4,
                        path: String::from("sig.animated"),
                        glow_path: None,
                        form: SignalAssetForm::AnimatedObject,
                    },
                    origin,
                ),
            ],
            &Default::default(),
        );
        assert!(dict
            .structure(StructureKind::Beacon, StructureId(9))
            .is_some());
        assert!(dict.background(BackgroundIndex(2)).is_some());
        let signal = dict.signal(SignalIndex(4));
        assert_eq!(
            signal.and_then(|entry| entry.signal_form),
            Some(SignalAssetForm::AnimatedObject)
        );
        assert!(dict.get(AssetKind::Background, 2).is_some());
        assert!(dict
            .structure(StructureKind::Rail, StructureId(9))
            .is_none());
    }

    #[test]
    #[cfg(windows)]
    fn short_directory_alias_preserves_child_casing() -> std::io::Result<()> {
        let temp = tempfile::tempdir()?;
        let long = temp.path().join("Studio Route Assets");
        fs::create_dir(&long)?;
        let short = temp.path().join("STUDIO~1");
        assert!(resolve_case_insensitive_path(&temp.path().join("ABSENT~1")).is_none());
        // Some volumes have short-name creation disabled.
        if short.is_dir() {
            fs::write(long.join("Track.B3D"), b"rail")?;
            let found = resolve_case_insensitive_path(&short.join("track.b3d"));
            assert!(found.is_some_and(|p| p.ends_with("Track.B3D")));
        }
        Ok(())
    }

    #[test]
    fn case_walker_finds_file_when_exact_path_is_wrong_on_sensitive_filesystems() {
        let temp = tempfile::tempdir().unwrap_or_else(|error| panic!("tempdir: {error}"));
        let root =
            resolve_case_insensitive_path(temp.path()).unwrap_or_else(|| temp.path().to_owned());
        let directory = root.join("MiXeD");
        fs::create_dir_all(&directory).unwrap_or_else(|error| panic!("mkdir: {error}"));
        let file = directory.join("FiLe.TxT");
        fs::write(&file, b"ok").unwrap_or_else(|error| panic!("write: {error}"));
        let wrong = temp.path().join("mixed").join("file.txt");
        let resolved = resolve_case_insensitive_path(&wrong);
        assert_eq!(resolved, Some(file));
    }
}

#[test]
fn included_extensionless_directx() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let pack = dir.path().join("Config");
    fs::create_dir(&pack)?;
    fs::write(pack.join("Rail.X"), "")?;
    fs::write(pack.join("items.csv"), "With Structure\n.Rail(0) rail")?;
    let doc = crate::RouteDocument::from_text(
        dir.path().join("route.csv"),
        "$Include(config/items.csv)\nWith Track\n0\n25",
    )?;
    assert!(doc.index().assets.entries()[0].exists);
    Ok(())
}
