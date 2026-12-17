//! Lossless route document, include resolver, semantic index, and patcher.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::alignment::{CurveEvent, HeightEvent, IntegrationOptions, PitchEvent, TrackAlignment};
use crate::assets::{
    parse_asset_declaration, resolve_case_insensitive_path, AssetDeclaration, AssetDictionary,
    AssetRoots,
};
use crate::command::{parse_directive, parse_invocation, replace_argument, Invocation};
use crate::cst::{CstFile, CstNodeId, FileId, IdAllocator};
use crate::encoding::{decode_bytes_as, decode_bytes_auto, encode_text, TextEncoding};
use crate::error::{CoreError, Result};
use crate::model::{
    Beacon, CommandOrigin, CurveCommand, DikeCommand, FormCommand, FreeObj, FunctionalSignal,
    HeightCommand, PitchCommand, Pose6, RailAction, RailCommand, RouteCommand, RouteCommandKind,
    Section, SectionSource, SigF, SpeedLimit, Station, StationStop, WallAction, WallCommand,
};
use crate::numeric::Source;
use crate::rails::SecondaryRailSchedule;
use crate::track::TrackSpline;
use crate::units::{
    AngleDegrees, BackgroundIndex, BeaconPayload, BeaconType, CantBehavior, CantMm, CurveRadius,
    Meters, Percent, PitchPermille, RailIndex, Seconds, SectionBehavior, SectionIndex,
    SectionOffset, SignalAspect, SignalIndex, SpeedKph, StructureId, TrackPos,
};

const DEFAULT_UNITS: [f64; 1] = [1.0];
const DEFAULT_RAIL_GAUGE: Meters = Meters(1.435);
const DEFAULT_BLOCK_LENGTH: Meters = Meters(25.0);

/// Parsed route-level options that influence geometry and interpretation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteOptions {
    /// `Options.UnitOfLength` factors in metres. At least one factor exists.
    pub units_of_length: Vec<f64>,
    /// `Options.UnitOfSpeed` factor in km/h.
    pub unit_of_speed: f64,
    /// `Options.BlockLength` in metres.
    pub block_length: Meters,
    /// `Options.CantBehavior`.
    pub cant_behavior: CantBehavior,
    /// `Options.SectionBehavior`.
    pub section_behavior: SectionBehavior,
    /// Explicit simulator object disposal mode. Studio retains its own viewport culling.
    #[serde(default)]
    pub object_visibility: Option<u8>,
    /// Run sound index by rail type (Train.Run or Train.Rail).
    #[serde(default)]
    pub run_sounds: BTreeMap<i32, i32>,
    /// Flange sound index by rail type.
    #[serde(default)]
    pub flange_sounds: BTreeMap<i32, i32>,
    /// Signal aspect speed limits in authored speed units.
    #[serde(default)]
    pub signal_speeds: BTreeMap<i32, f64>,
    /// `Route.Gauge` converted to metres.
    pub gauge: Meters,
}

impl Default for RouteOptions {
    fn default() -> Self {
        Self {
            units_of_length: DEFAULT_UNITS.to_vec(),
            unit_of_speed: 1.0,
            block_length: DEFAULT_BLOCK_LENGTH,
            cant_behavior: CantBehavior::Unsigned,
            section_behavior: SectionBehavior::Default,
            object_visibility: Default::default(),
            run_sounds: Default::default(),
            flange_sounds: Default::default(),
            signal_speeds: Default::default(),
            gauge: DEFAULT_RAIL_GAUGE,
        }
    }
}

/// Options controlling how route files are decoded and where relative asset
/// paths are resolved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RouteLoadOptions {
    /// Reject invalid expressions and require exact numeric syntax instead of
    /// collecting recoverable diagnostics. Root I/O and decoding always fail closed.
    pub strict: bool,
    /// Explicit source encoding override for the root route file. `None`
    /// auto-detects the root (UTF-8/BOM, Big5-HKSCS, or Shift-JIS). Included
    /// files are always auto-detected individually, matching openBVE's
    /// per-file encoding handling for `$Include`.
    pub encoding: Option<TextEncoding>,
    /// Optional explicit `Railway/Object` root. When `None`, the loader looks
    /// beside the route and at conventional `Railway/Object` and `Object`
    /// ancestors.
    pub object_root: Option<PathBuf>,
}

impl RouteLoadOptions {
    /// Requests an explicit source encoding for the root route file. Include
    /// files continue to be auto-detected individually.
    #[must_use]
    pub fn with_encoding(mut self, encoding: TextEncoding) -> Self {
        self.encoding = Some(encoding);
        self
    }

    /// Sets an explicit object root used for asset-dictionary path resolution.
    #[must_use]
    pub fn with_object_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.object_root = Some(root.into());
        self
    }
}

/// Linear fog in metres. A non-increasing range disables fog.
#[derive(Default, Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteFog {
    /// Start and end distance, independent of Options.UnitOfLength.
    pub range: [f64; 2],
    /// Display-space colour.
    pub color: [u8; 3],
}

/// A single explicit lighting change, kept in source order at equal mileage.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AtmosphereChange {
    /// Diffuse skylight.
    Ambient([u8; 3]),
    /// Direct sunlight.
    Diffuse([u8; 3]),
    /// Sun pitch and yaw.
    Direction(AngleDegrees, AngleDegrees),
    /// Fog settings.
    Fog(RouteFog),
}

/// Daylight and cylindrical sky settings in native route coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Environment {
    /// Ambient RGB in gamma space.
    pub ambient: [u8; 3],
    /// Directional RGB in gamma space.
    pub diffuse: [u8; 3],
    /// Downward light inclination.
    pub pitch: AngleDegrees,
    /// Clockwise light azimuth.
    pub yaw: AngleDegrees,
    /// Ordered local changes for editor preview.
    #[serde(default)]
    pub changes: Vec<(TrackPos, AtmosphereChange)>,
    /// Ordered Track.Back selections.
    pub backgrounds: Vec<(TrackPos, BackgroundIndex)>,
    /// Cylinder repeats by sky index.
    pub repetitions: BTreeMap<BackgroundIndex, u32>,
    /// Use the image aspect ratio for cylinder height.
    pub preserve_aspect: BTreeMap<BackgroundIndex, bool>,
}

impl Default for Environment {
    fn default() -> Self {
        Self {
            ambient: [160; 3],
            diffuse: [160; 3],
            pitch: AngleDegrees(60.),
            yaw: AngleDegrees(-0.5_f64.atan().to_degrees()),
            changes: Vec::new(),
            backgrounds: Vec::new(),
            repetitions: BTreeMap::new(),
            preserve_aspect: BTreeMap::new(),
        }
    }
}

impl Environment {
    /// Vector towards the sun, opposite to the authored direction of light.
    pub fn sun(&self) -> glam::DVec3 {
        Self::sun_at(self.pitch, self.yaw)
    }
    fn sun_at(pitch: AngleDegrees, yaw: AngleDegrees) -> glam::DVec3 {
        let (sp, cp) = pitch.0.to_radians().sin_cos();
        let (sy, cy) = yaw.0.to_radians().sin_cos();
        glam::DVec3::new(-cp * sy, sp, -cp * cy)
    }

    /// Current static light and fog values at the supplied mileage. The
    /// preview steps between authored changes and does not play dynamic XML.
    pub fn at(&self, pos: TrackPos) -> ([u8; 3], [u8; 3], glam::DVec3, RouteFog) {
        let mut ambient = None;
        let mut diffuse = None;
        let mut sun = None;
        let mut fog = None;
        let end = self.changes.partition_point(|(p, _)| *p <= pos);
        for &(_, change) in self.changes[..end].iter().rev() {
            match change {
                AtmosphereChange::Ambient(v) if ambient.is_none() => ambient = Some(v),
                AtmosphereChange::Diffuse(v) if diffuse.is_none() => diffuse = Some(v),
                AtmosphereChange::Direction(x, y) if sun.is_none() => {
                    sun = Some(Self::sun_at(x, y))
                }
                AtmosphereChange::Fog(v) if fog.is_none() => fog = Some(v),
                _ => {}
            }
            if ambient.is_some() && diffuse.is_some() && sun.is_some() && fog.is_some() {
                break;
            }
        }
        (
            ambient.unwrap_or(self.ambient),
            diffuse.unwrap_or(self.diffuse),
            sun.unwrap_or_else(|| self.sun()),
            fog.unwrap_or_default(),
        )
    }

    fn background_option(
        &mut self,
        raw: &str,
        prefix: Option<&str>,
        source: &mut Source<'_>,
    ) -> Result<bool> {
        let Some((head, tail)) = raw.split_once('(') else {
            return Ok(false);
        };
        let name = if head.starts_with('.') {
            format!("{}{head}", prefix.unwrap_or_default())
        } else {
            head.to_owned()
        };
        if !matches!(
            name.trim().to_ascii_lowercase().as_str(),
            "texture.background" | "structure.background" | "structure.back"
        ) {
            return Ok(false);
        }
        let Some((idx, tail)) = tail.split_once(')') else {
            return Ok(false);
        };
        let key = tail
            .trim()
            .split([' ', '=', '\t', '('])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !matches!(key.as_str(), ".aspect" | ".x") {
            return Ok(false);
        }
        let idx = BackgroundIndex(parse_nonnegative(idx, "background index", source)? as u32);
        let field = tail.trim()[key.len()..]
            .trim_matches([' ', '=', ')', '(', '\t'])
            .split(';')
            .next()
            .unwrap_or_default();
        let value = if field.is_empty() {
            if key == ".x" {
                6
            } else {
                0
            }
        } else {
            parse_nonnegative(field, "background setting", source)? as u32
        };
        if key == ".aspect" && value <= 1 {
            self.preserve_aspect.insert(idx, value == 1);
        } else if value > 0 {
            self.repetitions.insert(idx, value);
        } else {
            return Err(source.error("background repetitions must be positive"));
        }
        Ok(true)
    }
}

/// A recoverable problem in an active source expression.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteWarning {
    /// Actual source file, including nested includes.
    pub file: PathBuf,
    /// One-based source line.
    pub line: usize,
    /// Authored command name with its active namespace.
    pub command: String,
    /// Coercion or reason the expression was skipped.
    pub message: String,
}

/// Additional CSV/RW Track commands accepted by the 1.14.1.4 dispatcher.
/// Includes commands already evaluated outside the geometry index (Turn, Back,
/// announcements). Argument order is native. "types" denotes a variable tail.
pub const TRACK_EXTENSIONS: &[(&str, &str)] = &[
    ("Accuracy", "accuracy"),
    ("Turn", "ratio"),
    ("Adhesion", "adhesion"),
    ("Brightness", "brightness"),
    ("Fog", "start end red green blue"),
    ("Relay", "x y yaw pitch roll"),
    (
        "Destination",
        "type structure next_destination previous_destination trigger_once x y yaw pitch roll",
    ),
    ("Transponder", "type section payload x y yaw pitch roll"),
    ("Tr", "type section payload x y yaw pitch roll"),
    ("ATSSn", ""),
    ("ATSP", ""),
    ("Pattern", "type speed"),
    ("PLimit", "speed"),
    ("StationXML", "station_xml"),
    ("Buffer", ""),
    ("Marker", "marker_file distance"),
    ("TextMarker", "text distance color"),
    ("Back", "background"),
    ("Background", "background"),
    ("Announce", "sound speed"),
    ("AnnounceAll", "sound speed"),
    ("RailAnnounce", "rail sound speed"),
    ("RailAnnounceAll", "rail sound speed"),
    ("Doppler", "sound x y"),
    ("DopplerAll", "sound x y"),
    ("MicSound", "x y backward forward"),
    ("PreTrain", "time"),
    ("PointOfInterest", "rail x y yaw pitch roll text"),
    ("POI", "rail x y yaw pitch roll text"),
    ("HornBlow", "type structure trigger_once x y yaw pitch roll"),
    ("Rain", "intensity structure"),
    ("Snow", "intensity structure"),
    ("DynamicLight", "light_set"),
    ("DirectionalLight", "red green blue"),
    ("AmbientLight", "red green blue"),
    ("LightDirection", "theta phi"),
    ("PatternObj", "pattern rail spacing span x y types"),
    ("PatternEnd", "pattern"),
    (
        "Switch",
        "rail rail2 initial_setting spring_return switch_name track_name track2_name",
    ),
    (
        "SwitchT",
        "rail rail2 initial_setting spring_return switch_name track_name track2_name",
    ),
    ("PlayerPath", "rail rail2 switch_name"),
    ("RailLimit", "rail speed post course"),
    ("RailBuffer", "rail affects_ai"),
    ("RailAccuracy", "rail accuracy"),
    ("RailAdhesion", "rail adhesion"),
    (
        "PowerSupply",
        "rail supply current voltage amps contact_height",
    ),
    ("PowerSupplyEnd", "rail supply"),
    ("RailSound", "sound_index"),
];

/// Rebuilt semantic view of all active, recognized Track commands, sorted by
/// track position with source order preserved for ties.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RouteIndex {
    /// Diagnostics from the current expansion, rebuilt on every reindex.
    #[serde(default)]
    pub warnings: Vec<RouteWarning>,
    /// Global lighting and sky changes.
    pub environment: Environment,
    /// Authored traffic and timetable references, including expanded includes.
    #[serde(default)]
    pub traffic: Vec<crate::traffic::Directive>,
    /// Active setting names and their source expressions, in evaluation order.
    #[serde(default)]
    pub settings: Vec<(String, CommandOrigin)>,
    /// Active non-Track source candidates in expansion order, including the
    /// inherited With namespace and one-based line for indexed declarations.
    #[serde(default)]
    pub header_sources: Vec<(String, CommandOrigin, usize)>,
    /// Heading derived from Options.StartingDirection (X, Z).
    #[serde(default)]
    pub initial_yaw: crate::AngleRadians,
    /// Pole run changes in track order.
    pub poles: Vec<crate::PoleCommand>,
    /// Route-level interpretation options.
    pub options: RouteOptions,
    /// All recognized commands in effective execution order.
    pub commands: Vec<RouteCommand>,
    /// Secondary rail commands with defaults resolved.
    pub rails: Vec<RailCommand>,
    /// Wall start/update/end commands.
    pub walls: Vec<WallCommand>,
    /// Dike start/update/end commands.
    pub dikes: Vec<DikeCommand>,
    /// Ground tile changes.
    #[serde(default)]
    pub grounds: Vec<crate::GroundCommand>,
    /// Single-block gap fillers.
    #[serde(default)]
    pub cracks: Vec<crate::CrackCommand>,
    /// Ground cycle definitions by index.
    #[serde(default)]
    pub ground_cycles: BTreeMap<StructureId, Vec<StructureId>>,
    /// Rail cycle definitions by index.
    #[serde(default)]
    pub rail_cycles: BTreeMap<StructureId, Vec<StructureId>>,
    /// Form commands.
    pub forms: Vec<FormCommand>,
    /// Free-object placements.
    pub free_objects: Vec<FreeObj>,
    /// Beacon/transponder placements.
    pub beacons: Vec<Beacon>,
    /// Block-section boundaries in execution order.
    pub sections: Vec<Section>,
    /// Custom signal placements.
    pub sigfs: Vec<SigF>,
    /// Functional `Track.Signal`/`Track.Sig` declarations.
    pub functional_signals: Vec<FunctionalSignal>,
    /// Speed limits.
    pub limits: Vec<SpeedLimit>,
    /// Station stop points.
    pub stops: Vec<StationStop>,
    /// Station declarations.
    pub stations: Vec<Station>,
    /// Discrete Track.Turn heading changes at block boundaries, in radians.
    #[serde(default)]
    pub turns: Vec<(TrackPos, crate::AngleRadians)>,
    /// Active Track expressions that are editable without a scene entity.
    #[serde(default)]
    pub extra_track: Vec<(TrackPos, CommandOrigin)>,
    /// Primary alignment constructed from curve/pitch/height commands.
    pub alignment: TrackAlignment,
    /// Secondary rail lifetimes and offset control points.
    pub secondary_rails: SecondaryRailSchedule,
    /// Index-to-path asset dictionaries declared by `Structure.*`, background
    /// loads, and `Signal(i).Load`.
    pub assets: AssetDictionary,
}

impl RouteIndex {
    /// Returns the greatest track position occupied by a recognized command,
    /// or zero for an empty route.
    #[must_use]
    pub fn extent(&self) -> TrackPos {
        self.track_nodes()
            .map(|(p, _)| p)
            .max_by(|left, right| left.0.total_cmp(&right.0))
            .unwrap_or(TrackPos::ZERO)
    }

    /// All authored Track expressions, including directives without geometry.
    pub fn track_nodes(&self) -> impl Iterator<Item = (TrackPos, CommandOrigin)> + '_ {
        self.commands
            .iter()
            .map(|c| (c.track_pos, c.origin))
            .chain(self.extra_track.iter().copied())
    }

    /// Returns the recognized command at a CST node.
    #[must_use]
    pub fn command_at(&self, node: CstNodeId) -> Option<&RouteCommand> {
        self.commands
            .iter()
            .find(|command| command.origin.node == node)
    }

    /// Integrates the indexed alignment and attaches its secondary rails.
    ///
    /// The spline uses the route's `Options.BlockLength` for openBVE block-grid
    /// parity, regardless of the default 25 m value placeholder in `options`.
    /// Select [`crate::IntegrationMode::SmoothPchip`] on `options` for the
    /// optional smooth PCHIP mode.
    pub fn integrate(&self, options: IntegrationOptions) -> Result<TrackSpline> {
        let options = options.with_block_length(self.options.block_length);
        let mut spline =
            TrackSpline::integrate_route(&self.alignment, options, &self.turns, self.initial_yaw)?;
        spline.attach_secondary_rails(self.secondary_rails.clone());
        Ok(spline)
    }

    /// Returns the resolved path for a `Structure.*` entry if it exists on
    /// disk (case-insensitive, extensionless, and separator-normalised).
    #[must_use]
    pub fn resolve_structure(
        &self,
        kind: crate::assets::StructureKind,
        index: StructureId,
    ) -> Option<&Path> {
        self.assets
            .structure(kind, index)
            .filter(|entry| entry.exists)
            .map(|entry| entry.resolved_path.as_path())
    }

    /// Returns the resolved path for a background entry if it exists.
    #[must_use]
    pub fn resolve_background(&self, index: BackgroundIndex) -> Option<&Path> {
        self.assets
            .background(index)
            .filter(|entry| entry.exists)
            .map(|entry| entry.resolved_path.as_path())
    }

    /// Returns the resolved path for a signal entry if it exists.
    #[must_use]
    pub fn resolve_signal(&self, index: SignalIndex) -> Option<&Path> {
        self.assets
            .signal(index)
            .filter(|entry| entry.exists)
            .map(|entry| entry.resolved_path.as_path())
    }
}

/// A route loaded as lossless per-file CSTs plus a rebuildable semantic index.
#[derive(Debug, Clone)]
pub struct RouteDocument {
    strict: bool,
    files: BTreeMap<FileId, CstFile>,
    root: FileId,
    allocator: IdAllocator,
    index: RouteIndex,
    asset_roots: AssetRoots,
}

impl RouteDocument {
    /// Loads a route from disk with automatic encoding detection and
    /// conventional object-root discovery. Invalid active commands and unavailable
    /// includes are reported in the route index. Use load_strict for fail-fast validation.
    ///
    /// UTF-8 (with or without a BOM), Big5-HKSCS, and Shift-JIS route and
    /// `$Include` files are decoded automatically. Each file retains its
    /// detected encoding for lossless saving; use
    /// [`RouteDocument::load_with_options`] to supply an explicit encoding.
    pub fn load(path: impl Into<PathBuf>) -> Result<Self> {
        Self::load_with_options(path, RouteLoadOptions::default())
    }

    /// Loads from disk and fails at the first malformed active command or include.
    pub fn load_strict(path: impl Into<PathBuf>) -> Result<Self> {
        Self::load_with_options(
            path,
            RouteLoadOptions {
                strict: true,
                ..Default::default()
            },
        )
    }

    /// Loads a route with explicit decoding and asset-resolution options.
    pub fn load_with_options(path: impl Into<PathBuf>, options: RouteLoadOptions) -> Result<Self> {
        let path = normalize_path(&path.into());
        let bytes = fs::read(&path).map_err(|source| CoreError::Io {
            path: path.clone(),
            source,
        })?;
        let decoded = match options.encoding {
            Some(encoding) => decode_bytes_as(&bytes, encoding),
            None => decode_bytes_auto(&bytes),
        };
        if decoded.had_errors {
            return Err(CoreError::encoding(
                &path,
                format!(
                    "file contains invalid {} byte sequences and cannot be decoded losslessly",
                    decoded.encoding.label()
                ),
            ));
        }
        Self::from_decoded(path, decoded.text, options, decoded.encoding)
    }

    /// Parses a route from text already in memory. `path` is retained for
    /// diagnostics and as the base directory for relative `$Include` paths.
    pub fn from_text(path: impl Into<PathBuf>, text: &str) -> Result<Self> {
        Self::from_text_with_options(path, text, RouteLoadOptions::default())
    }

    /// Parses in-memory text with strict syntax and include validation.
    pub fn from_text_strict(path: impl Into<PathBuf>, text: &str) -> Result<Self> {
        Self::from_text_with_options(
            path,
            text,
            RouteLoadOptions {
                strict: true,
                ..Default::default()
            },
        )
    }

    /// Parses a route from text already in memory with explicit options.
    ///
    /// `options.encoding` labels the root text's original encoding. Without an
    /// override, a leading `U+FEFF` selects UTF-8 with BOM. Include files are
    /// always auto-detected individually.
    pub fn from_text_with_options(
        path: impl Into<PathBuf>,
        text: &str,
        options: RouteLoadOptions,
    ) -> Result<Self> {
        let path = normalize_path(&path.into());
        let inferred = if text.starts_with('\u{feff}') {
            TextEncoding::Utf8Bom
        } else {
            TextEncoding::Utf8
        };
        let root_encoding = options.encoding.unwrap_or(inferred);
        Self::from_decoded(path, text.to_owned(), options, root_encoding)
    }

    fn from_decoded(
        path: PathBuf,
        text: String,
        options: RouteLoadOptions,
        root_encoding: TextEncoding,
    ) -> Result<Self> {
        let asset_roots = AssetRoots::discover(&path, options.object_root.as_deref());
        let mut allocator = IdAllocator::default();
        let root = allocator.alloc_file();
        let file = CstFile::parse(root, path, &text, root_encoding, &mut allocator);
        let mut files = BTreeMap::new();
        files.insert(root, file);
        let mut document = Self {
            strict: options.strict,
            files,
            root,
            allocator,
            index: RouteIndex::default(),
            asset_roots,
        };
        document.reindex()?;
        Ok(document)
    }

    /// Identifier of the root route file.
    #[must_use]
    pub const fn root_id(&self) -> FileId {
        self.root
    }

    /// Whether the root uses legacy section-based RW syntax.
    #[must_use]
    pub fn is_rw(&self) -> bool {
        self.files.get(&self.root).is_some_and(|f| f.rw)
    }

    /// Current semantic index.
    #[must_use]
    pub const fn index(&self) -> &RouteIndex {
        &self.index
    }

    /// Object and route roots used for asset path resolution.
    #[must_use]
    pub fn asset_roots(&self) -> &AssetRoots {
        &self.asset_roots
    }

    /// Returns a loaded CST by identifier.
    #[must_use]
    pub fn file(&self, id: FileId) -> Option<&CstFile> {
        self.files.get(&id)
    }

    /// Iterates loaded CST files in identifier order.
    pub fn files(&self) -> impl Iterator<Item = &CstFile> {
        self.files.values()
    }

    /// Renders a file exactly, or returns `None` for an unknown identifier.
    #[must_use]
    pub fn render_file(&self, id: FileId) -> Option<String> {
        self.files.get(&id).map(CstFile::render)
    }

    /// Renders the root file exactly. `$Include` directives remain untouched.
    #[must_use]
    pub fn render_root(&self) -> String {
        self.files
            .get(&self.root)
            .map(CstFile::render)
            .unwrap_or_default()
    }

    /// Writes one rendered file to a chosen path in its original encoding.
    pub fn save_file(&self, id: FileId, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        let file = self.files.get(&id).ok_or(CoreError::UnknownFile(id))?;
        let bytes = file
            .render_bytes()
            .map_err(|error| CoreError::encoding(file.path(), error.to_string()))?;
        fs::write(path, bytes).map_err(|source| CoreError::Io {
            path: path.to_path_buf(),
            source,
        })
    }

    /// Encodes a file in the requested export encoding.
    ///
    /// [`TextEncoding::Utf8`] is a BOM-free explicit UTF-8 export, useful when
    /// edits introduce characters that the original Big5 or Shift-JIS codec
    /// cannot represent.
    pub fn encode_file(&self, id: FileId, encoding: TextEncoding) -> Result<Vec<u8>> {
        let file = self.files.get(&id).ok_or(CoreError::UnknownFile(id))?;
        encode_text(&file.render(), encoding)
            .map_err(|error| CoreError::encoding(file.path(), error.to_string()))
    }

    /// Writes one file to a chosen path in an explicit encoding.
    pub fn save_file_with_encoding(
        &self,
        id: FileId,
        path: impl AsRef<Path>,
        encoding: TextEncoding,
    ) -> Result<()> {
        let path = path.as_ref();
        let bytes = self.encode_file(id, encoding)?;
        fs::write(path, bytes).map_err(|source| CoreError::Io {
            path: path.to_path_buf(),
            source,
        })
    }

    /// Explicitly exports one file as BOM-free UTF-8.
    pub fn save_file_utf8(&self, id: FileId, path: impl AsRef<Path>) -> Result<()> {
        self.save_file_with_encoding(id, path, TextEncoding::Utf8)
    }

    /// Writes every loaded file back to its associated path. Unmodified
    /// include files render identically to their original text and encoding.
    pub fn save_all(&self) -> Result<()> {
        for file in self.files.values() {
            let bytes = file
                .render_bytes()
                .map_err(|error| CoreError::encoding(file.path(), error.to_string()))?;
            fs::write(file.path(), bytes).map_err(|source| CoreError::Io {
                path: file.path().to_path_buf(),
                source,
            })?;
        }
        Ok(())
    }

    /// Writes every loaded file in an explicit encoding.
    pub fn save_all_with_encoding(&self, encoding: TextEncoding) -> Result<()> {
        for file in self.files.values() {
            let bytes = encode_text(&file.render(), encoding)
                .map_err(|error| CoreError::encoding(file.path(), error.to_string()))?;
            fs::write(file.path(), bytes).map_err(|source| CoreError::Io {
                path: file.path().to_path_buf(),
                source,
            })?;
        }
        Ok(())
    }

    /// Explicitly exports every loaded file in place as BOM-free UTF-8.
    pub fn save_all_utf8(&self) -> Result<()> {
        self.save_all_with_encoding(TextEncoding::Utf8)
    }

    /// Rebuilds the semantic index from the current CSTs, resolving active
    /// `$Include` directives and loading any newly discovered included files.
    pub fn reindex(&mut self) -> Result<()> {
        let mut builder = IndexBuilder::with_roots(self.asset_roots.clone());
        let mut stack = vec![self.root];
        self.walk_file(self.root, 0.0, &mut builder, &mut stack)?;
        stack.pop();
        if !builder.conditions.is_empty() {
            let path = self
                .files
                .get(&self.root)
                .map(|file| file.path().to_path_buf())
                .unwrap_or_default();
            let line = self
                .files
                .get(&self.root)
                .map(|file| file.line_count().max(1))
                .unwrap_or(1);
            let message = "unterminated $If block (missing $EndIf())";
            if self.strict {
                return Err(CoreError::syntax(&path, line, message));
            }
            builder.warnings.push(RouteWarning {
                file: path,
                line,
                command: "$If".into(),
                message: message.into(),
            });
        }
        let mut index = builder.finish(&self.files);
        if self.files.get(&self.root).is_some_and(|f| f.rw)
            && index
                .alignment
                .heights
                .first()
                .is_none_or(|h| h.track_pos.0 > 0.)
        {
            index.alignment.heights.insert(
                0,
                HeightEvent {
                    track_pos: TrackPos(0.),
                    height: Meters(crate::rw::RAIL_HEIGHT),
                },
            );
        }
        self.index = index;
        Ok(())
    }

    fn walk_file(
        &mut self,
        file_id: FileId,
        position_offset: f64,
        builder: &mut IndexBuilder,
        stack: &mut Vec<FileId>,
    ) -> Result<()> {
        let (path, lines, rw) = {
            let file = self
                .files
                .get(&file_id)
                .ok_or(CoreError::UnknownFile(file_id))?;
            let snapshot = file
                .lines()
                .iter()
                .map(|line| {
                    line.exprs()
                        .iter()
                        .map(|expr| (expr.id(), expr.span(), expr.raw().to_owned()))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            (file.path().to_path_buf(), snapshot, file.rw)
        };

        let mut section = crate::rw::Section::default();
        for (line_index, expressions) in lines.into_iter().enumerate() {
            let line_number = line_index.saturating_add(1);
            for (node, span, raw) in expressions {
                let raw = if rw {
                    let unit = builder
                        .units_of_length
                        .last()
                        .copied()
                        .filter(|v| *v > 0.)
                        .unwrap_or(1.);
                    section.expression(&raw, unit)
                } else {
                    raw
                };
                let trimmed = raw.trim();
                if trimmed.is_empty() || trimmed.starts_with(';') {
                    continue;
                }

                let mut source = Source::new(&path, line_number, self.strict);
                let result = self.walk_expression(
                    &raw,
                    CommandOrigin { node, span },
                    position_offset,
                    builder,
                    stack,
                    &mut source,
                );
                if let Err(error) = result {
                    if self.strict {
                        return Err(error);
                    }
                    let message = match error {
                        CoreError::Syntax { message, .. }
                        | CoreError::InvalidInclude { message, .. } => message,
                        CoreError::IncludeIo {
                            include_path,
                            source,
                            ..
                        } => format!("cannot read {} ({source})", include_path.display()),
                        CoreError::IncludeCycle { chain, .. } => format!("include cycle {chain}"),
                        other => return Err(other),
                    };
                    source.notes.push(format!("Skipped expression. {message}"));
                }
                if !source.notes.is_empty() {
                    let name = trimmed
                        .split(['(', ' ', '\t', ';'])
                        .next()
                        .unwrap_or_default();
                    let command = if name.starts_with('.')
                        && name.as_bytes().get(1).is_some_and(u8::is_ascii_alphabetic)
                    {
                        format!(
                            "{}{name}",
                            builder.with_prefix.as_deref().unwrap_or_default()
                        )
                    } else {
                        name.to_owned()
                    };
                    for message in source.notes {
                        builder.warnings.push(RouteWarning {
                            file: path.clone(),
                            line: line_number,
                            command: command.clone(),
                            message,
                        });
                    }
                }
            }
        }
        Ok(())
    }

    fn walk_expression(
        &mut self,
        raw: &str,
        origin: CommandOrigin,
        position_offset: f64,
        builder: &mut IndexBuilder,
        stack: &mut Vec<FileId>,
        source: &mut Source<'_>,
    ) -> Result<()> {
        let (path, line) = (source.path, source.line);
        if let Some(directive) = parse_directive(raw) {
            if directive.trailing.is_empty() {
                match directive.name.as_str() {
                    "if" => {
                        builder.handle_if(&directive.argument, source)?;
                        return Ok(());
                    }
                    "elseif" => {
                        builder.handle_else_if(&directive.argument, source)?;
                        return Ok(());
                    }
                    "else" => {
                        builder.handle_else(path, line)?;
                        return Ok(());
                    }
                    "endif" => {
                        builder.handle_endif(path, line)?;
                        return Ok(());
                    }
                    "include" => {
                        if !builder.active {
                            return Ok(());
                        }
                        // Direct XML includes are traffic references, not CSV fragments.
                        let filename = directive.argument.trim().trim_matches('"');
                        if Path::new(filename)
                            .extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("xml"))
                        {
                            builder.traffic.push(crate::traffic::Directive {
                                origin,
                                position: TrackPos(builder.current_track_pos),
                                name: "route.tfoxml".into(),
                                values: vec![filename.to_owned()],
                            });
                            return Ok(());
                        }
                        let Some((child, offset)) =
                            self.load_include(path, line, &directive.argument, builder)?
                        else {
                            return Ok(());
                        };
                        if stack.contains(&child) {
                            let mut chain = String::new();
                            for id in stack.iter().copied().chain(std::iter::once(child)) {
                                if !chain.is_empty() {
                                    chain.push_str(" -> ");
                                }
                                let label = self
                                    .files
                                    .get(&id)
                                    .map(|file| file.path().display().to_string())
                                    .unwrap_or_else(|| format!("{id:?}"));
                                chain.push_str(&label);
                            }
                            return Err(CoreError::IncludeCycle {
                                path: path.to_owned(),
                                line,
                                chain,
                            });
                        }
                        stack.push(child);
                        let nested_offset = position_offset + offset;
                        let result = self.walk_file(child, nested_offset, builder, stack);
                        stack.pop();
                        result?;
                        return Ok(());
                    }
                    _ => {}
                }
            } else if directive.name == "sub" {
                if builder.active {
                    if let Some(rhs) = directive.trailing.strip_prefix('=') {
                        builder.assign_substitution(&directive.argument, rhs, path, line)?;
                    }
                }
                return Ok(());
            }
        }

        if !builder.active {
            return Ok(());
        }

        let expanded = expand_inline(raw, builder, path, line)?;
        let expanded_trimmed = expanded.trim();
        if expanded_trimmed.is_empty() || expanded_trimmed.starts_with(';') {
            return Ok(());
        }
        if expanded_trimmed.starts_with('$') {
            if let Some(directive) = parse_directive(&expanded) {
                if directive.trailing.is_empty() {
                    return Ok(());
                }
            }
        }
        builder.handle_expression(expanded_trimmed, origin, source, position_offset)
    }

    fn load_include(
        &mut self,
        including_path: &Path,
        line: usize,
        raw_arguments: &str,
        builder: &mut IndexBuilder,
    ) -> Result<Option<(FileId, f64)>> {
        let expanded = expand_inline(raw_arguments, builder, including_path, line)?;
        let candidates = parse_include_candidates(&expanded, including_path, line)?;
        // Most includes are relative to the including file. Some real routes
        // (notably nested TFO configs) author a nested include relative to the
        // root route directory instead; fall back to that root after the
        // conventional including-file-relative lookup.
        let root_dir = self
            .files
            .get(&self.root)
            .and_then(|file| file.path().parent())
            .map(Path::to_path_buf);
        let mut resolved = Vec::with_capacity(candidates.len());
        let mut total_weight = 0.0_f64;
        for (file_part, weight) in candidates {
            let (file_name, offset) =
                split_include_offset(file_part).map_err(|message| CoreError::InvalidInclude {
                    path: including_path.to_path_buf(),
                    line,
                    message,
                })?;
            let file_name = file_name.trim();
            if file_name.is_empty() {
                return Err(CoreError::InvalidInclude {
                    path: including_path.to_path_buf(),
                    line,
                    message: "file name is empty".to_owned(),
                });
            }
            let portable = file_name
                .trim_matches('"')
                .replace(['/', '\\'], std::path::MAIN_SEPARATOR_STR);
            let candidate = Path::new(&portable);
            let joined_candidates = if candidate.is_absolute() {
                vec![candidate.to_path_buf()]
            } else {
                let mut options = vec![including_path
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(candidate)];
                if let Some(root_dir) = &root_dir {
                    let root_relative = root_dir.join(candidate);
                    if options.first() != Some(&root_relative) {
                        options.push(root_relative);
                    }
                }
                // A config opened directly may include another file using a
                // package-relative path such as Config/TFO/... from inside Config/TFO.
                if let Some(root) = &root_dir {
                    for dir in root.ancestors() {
                        if dir
                            .file_name()
                            .is_some_and(|n| n.eq_ignore_ascii_case("Route"))
                        {
                            break;
                        }
                        if dir
                            .file_name()
                            .zip(candidate.iter().next())
                            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
                        {
                            if let Some(parent) = dir.parent() {
                                options.push(parent.join(candidate));
                            }
                        }
                    }
                }
                options
            };
            let joined = joined_candidates
                .iter()
                .find_map(|path| {
                    resolve_case_insensitive_path(path).filter(|resolved| resolved.is_file())
                })
                .unwrap_or_else(|| {
                    joined_candidates
                        .first()
                        .cloned()
                        .unwrap_or_else(|| PathBuf::from(file_name))
                });
            let normalized = normalize_path(&joined);
            let existing = self
                .files
                .iter()
                .find(|(_, file)| file.path() == normalized)
                .map(|(id, _)| *id);
            let loaded = if existing.is_some() {
                None
            } else {
                let bytes = match fs::read(&normalized) {
                    Ok(bytes) => bytes,
                    Err(error) if !self.strict => {
                        builder.warnings.push(RouteWarning {
                            file: including_path.to_owned(),
                            line,
                            command: "$Include".into(),
                            message: format!("Skipped {} ({error})", normalized.display()),
                        });
                        continue;
                    }
                    Err(error) => {
                        return Err(CoreError::include_io(
                            including_path,
                            line,
                            &normalized,
                            error,
                        ))
                    }
                };
                let decoded = decode_bytes_auto(&bytes);
                if decoded.had_errors {
                    return Err(CoreError::InvalidInclude {
                        path: including_path.to_path_buf(),
                        line,
                        message: format!(
                            "included file `{}` could not be decoded losslessly as {}",
                            normalized.display(),
                            decoded.encoding.label()
                        ),
                    });
                }
                Some((decoded.text, decoded.encoding))
            };
            total_weight += weight;
            resolved.push((existing, normalized, loaded, offset, weight));
        }
        if resolved.is_empty() {
            return Ok(None);
        }
        if !total_weight.is_finite() {
            return Err(CoreError::InvalidInclude {
                path: including_path.to_path_buf(),
                line,
                message: "include weights are too large to total".to_owned(),
            });
        }

        // Only available candidates take part in selection. Only the chosen branch
        // is registered in the document. Pick deterministically from the
        // builder's seeded stream.
        let chosen_index = if resolved.len() == 1 {
            0
        } else {
            let roll = builder.next_unit_f64() * total_weight;
            let mut accumulated = 0.0_f64;
            let mut selected = resolved.len().saturating_sub(1);
            for (index, candidate) in resolved.iter().enumerate() {
                accumulated += candidate.4;
                if roll < accumulated {
                    selected = index;
                    break;
                }
            }
            selected
        };
        let (existing, normalized, loaded, offset, _) = resolved
            .into_iter()
            .nth(chosen_index)
            .ok_or_else(|| CoreError::InvalidInclude {
                path: including_path.to_path_buf(),
                line,
                message: "expected at least one include candidate".to_owned(),
            })?;
        let file_id = if let Some(id) = existing {
            id
        } else {
            let Some((text, encoding)) = loaded else {
                return Err(CoreError::InvalidInclude {
                    path: including_path.to_path_buf(),
                    line,
                    message: "selected include candidate had no readable contents".to_owned(),
                });
            };
            let id = self.allocator.alloc_file();
            let file = CstFile::parse(id, normalized, &text, encoding, &mut self.allocator);
            self.files.insert(id, file);
            id
        };
        Ok(Some((file_id, offset)))
    }

    /// Replaces one argument in an existing command expression and rebuilds
    /// the semantic index. Only the argument's byte range changes.
    pub fn set_argument(
        &mut self,
        node: CstNodeId,
        argument_index: usize,
        value: &str,
    ) -> Result<()> {
        self.set_arguments(node, &[(argument_index, value.to_owned())])
    }

    /// Apply a transaction with one semantic rebuild. Fully-qualified declarations
    /// precede Track. Track lines use the route's native distance units.
    pub fn batch(&mut self, ops: &[crate::traffic::Patch]) -> Result<()> {
        use crate::traffic::Patch;
        let mut next = self.clone();
        let mut inserts = Vec::new();
        let mut announcements = Vec::new();
        for op in ops {
            match op {
                Patch::Insert(p, s) => {
                    if s.contains([',', '\r', '\n'])
                        || p.is_some_and(|v| !v.0.is_finite() || v.0 < 0.)
                    {
                        return Err(CoreError::syntax(
                            self.asset_roots().route_dir(),
                            1,
                            "invalid insertion",
                        ));
                    }
                    inserts.push((*p, s));
                }
                Patch::Set(id, _, _) | Patch::Delete(id) => {
                    if let Some(announcement) = self
                        .index
                        .traffic
                        .iter()
                        .find(|v| v.origin.node == *id && v.is_announcement())
                    {
                        if self
                            .index
                            .traffic
                            .iter()
                            .filter(|v| v.origin.node == *id)
                            .count()
                            != 1
                        {
                            return Err(self.syntax_for_node(
                                *id,
                                "ambiguous announcement in repeated include",
                            ));
                        }
                        if matches!(op, Patch::Set(..)) {
                            announcements.push((*id, announcement.position));
                        }
                    }
                    let file = next
                        .files
                        .values_mut()
                        .find(|f| f.expr(*id).is_some())
                        .ok_or(CoreError::UnknownNode(*id))?;
                    if let Patch::Set(_, index, value) = op {
                        if value.contains([',', ';', '；', '\r', '\n']) {
                            return Err(self.syntax_for_node(*id, "invalid field"));
                        }
                        let raw = file.expr(*id).ok_or(CoreError::UnknownNode(*id))?.raw();
                        let (prefix, body) = raw.split_at(raw.len() - raw.trim_start().len());
                        let (token, body) = body.strip_prefix('$').map_or(("", body), |v| ("$", v));
                        let text = parse_invocation(body)
                            .and_then(|inv| replace_argument(body, &inv, *index, value))
                            .map(|new| format!("{prefix}{token}{new}"))
                            .ok_or_else(|| self.syntax_for_node(*id, "unpatchable field"))?;
                        file.replace_expr_raw(*id, text);
                    } else {
                        file.remove_expr(*id);
                    }
                }
            }
        }
        // Calculate anchors before inserting. Looking up the next mileage
        // after editing the file would mistake a freshly added position marker
        // for a neighbouring command's original marker.
        let mut ordered = inserts
            .into_iter()
            .map(|(pos, s)| (pos.and_then(|p| next.first_root_line_after(p)), pos, s))
            .collect::<Vec<_>>();
        ordered.sort_by(|a, b| {
            // Legacy routes may rewind mileage after an include or
            // author a separate PreTrain pass. Edit bottom-up in physical
            // line order so earlier inserts cannot invalidate later anchors.
            // Header inserts shift every subsequent line. Process them last
            // (first in the ascending ordering, before rev()).
            a.1.is_some()
                .cmp(&b.1.is_some())
                .then_with(|| a.0.unwrap_or(usize::MAX).cmp(&b.0.unwrap_or(usize::MAX)))
                .then_with(|| {
                    a.1.map(|v| v.0)
                        .partial_cmp(&b.1.map(|v| v.0))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        let tail = next
            .files
            .get(&next.root)
            .ok_or(CoreError::UnknownFile(next.root))?
            .line_count();
        for (line, p, s) in ordered.into_iter().rev() {
            if let Some(pos) = p {
                let ids = next.insert_root_line(Some(line.unwrap_or(tail)), pos, s)?;
                if ids.len() != 2 {
                    return Err(CoreError::syntax(
                        self.asset_roots().route_dir(),
                        1,
                        "invalid track command",
                    ));
                }
                if parse_invocation(s).is_some_and(|v| {
                    matches!(
                        v.name.to_ascii_lowercase().as_str(),
                        "track.announce" | "track.announceall"
                    )
                }) {
                    announcements.push((ids[1], pos));
                }
            } else {
                let f = next
                    .files
                    .get_mut(&next.root)
                    .ok_or(CoreError::UnknownFile(next.root))?;
                if f.rw {
                    crate::rw::insert_global(f, &mut next.allocator, s).ok_or_else(|| {
                        CoreError::syntax(f.path(), 1, "unsupported RW declaration")
                    })?;
                } else {
                    f.insert_line(0, s, f.dominant_terminator(), &mut next.allocator);
                }
            }
        }
        next.reindex()?;
        for (node, position) in announcements {
            if !next.index.traffic.iter().any(|v| {
                v.origin.node == node
                    && v.is_announcement()
                    && (v.position.0 - position.0).abs() < 1e-7
            }) {
                return Err(
                    next.syntax_for_node(node, "announcement missing at the requested position")
                );
            }
        }
        *self = next;
        Ok(())
    }

    /// Patch multiple argument tokens atomically, retaining the untouched spelling.
    pub fn set_arguments(&mut self, node: CstNodeId, updates: &[(usize, String)]) -> Result<()> {
        let (file_id, line_number, raw) = self
            .files
            .iter()
            .find_map(|(id, file)| {
                file.locate_expr(node).and_then(|(line, expr)| {
                    file.line(line)
                        .and_then(|line| line.exprs().get(expr))
                        .map(|expression| {
                            (*id, line.saturating_add(1), expression.raw().to_owned())
                        })
                })
            })
            .ok_or(CoreError::UnknownNode(node))?;
        let path = self
            .files
            .get(&file_id)
            .map(|file| file.path().to_path_buf())
            .unwrap_or_default();

        let mut new_raw = raw;
        for (argument_index, value) in updates {
            if value.contains([',', ';', '；', '\r', '\n']) {
                return Err(CoreError::syntax(
                    &path,
                    line_number,
                    "replacement argument must not contain ',', ';', or a line break",
                ));
            }
            let invocation = parse_invocation(&new_raw).ok_or_else(|| {
                CoreError::syntax(&path, line_number, "expression is not a simple command")
            })?;
            new_raw = replace_argument(&new_raw, &invocation, *argument_index, value).ok_or_else(
                || CoreError::syntax(&path, line_number, "could not rewrite command argument"),
            )?;
        }

        let before_kind = self
            .index
            .command_at(node)
            .map(|command| std::mem::discriminant(&command.kind));
        let mut candidate = self.clone();
        candidate
            .files
            .get_mut(&file_id)
            .ok_or(CoreError::UnknownFile(file_id))?
            .replace_expr_raw(node, new_raw)
            .ok_or(CoreError::UnknownNode(node))?;
        candidate.reindex()?;
        if let Some(expected_kind) = before_kind {
            let still_recognized = candidate
                .index
                .command_at(node)
                .is_some_and(|command| std::mem::discriminant(&command.kind) == expected_kind);
            if !still_recognized {
                return Err(self.syntax_for_node(
                    node,
                    "patched command is no longer recognized with its original type; change reverted",
                ));
            }
        }
        *self = candidate;
        Ok(())
    }

    /// Restore CST snapshots from the same document, retaining the high-water
    /// mark of the ID allocator so a branched edit cannot reuse a stale ID.
    pub fn restore_files(&mut self, snapshots: &[CstFile]) -> Result<()> {
        let mut next = self.clone();
        for f in snapshots {
            let old = next
                .files
                .get_mut(&f.id())
                .filter(|v| v.path() == f.path())
                .ok_or(CoreError::UnknownFile(f.id()))?;
            *old = f.clone();
        }
        next.reindex()?;
        *self = next;
        Ok(())
    }

    /// Delete a track expression without removing its neighbours or position marker.
    pub fn delete_track_command(&mut self, node: CstNodeId) -> Result<()> {
        let id = self
            .index
            .track_nodes()
            .find(|(_, o)| o.node == node)
            .ok_or(CoreError::UnknownNode(node))?
            .1
            .span
            .file;
        let mut next = self.clone();
        let file = next.files.get_mut(&id).ok_or(CoreError::UnknownFile(id))?;
        if let Some(comment) = self.marker_comment(node) {
            file.remove_expr(comment.id());
        }
        file.remove_expr(node).ok_or(CoreError::UnknownNode(node))?;
        next.reindex()?;
        *self = next;
        Ok(())
    }

    /// Replace only the variable-length type list of a PatternObj command.
    pub fn set_pattern_types(&mut self, node: CstNodeId, types: &[u32]) -> Result<()> {
        if types.is_empty() || types.iter().any(|&i| i > i32::MAX as u32) {
            return Err(self.syntax_for_node(node, "invalid types"));
        }
        let mut next = self.clone();
        let f = next
            .files
            .values_mut()
            .find(|f| f.expr(node).is_some())
            .ok_or(CoreError::UnknownNode(node))?;
        let mut raw = f
            .expr(node)
            .ok_or(CoreError::UnknownNode(node))?
            .raw()
            .to_owned();
        let call = parse_invocation(&raw).ok_or(CoreError::UnknownNode(node))?;
        if !call
            .name
            .rsplit('.')
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case("PatternObj"))
        {
            return Err(self.syntax_for_node(node, "expected Track.PatternObj"));
        }
        let start = call.args.get(6).ok_or(CoreError::UnknownNode(node))?.start;
        let end = call.args.last().ok_or(CoreError::UnknownNode(node))?.end;
        raw.replace_range(
            start..end,
            &types
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(if f.rw { "," } else { ";" }),
        );
        f.replace_expr_raw(node, raw);
        next.reindex()?;
        *self = next;
        Ok(())
    }

    /// Replace the variable-length list on a native section, preserving call syntax.
    pub fn set_aspects(&mut self, node: CstNodeId, aspects: &[SignalAspect]) -> Result<()> {
        self.require_kind(node, "Section", |k| {
            matches!(k, RouteCommandKind::Section(_))
        })?;
        if aspects.is_empty() {
            return Err(self.syntax_for_node(node, "empty aspect list"));
        }
        let mut next = self.clone();
        let f = next
            .files
            .values_mut()
            .find(|f| f.expr(node).is_some())
            .ok_or(CoreError::UnknownNode(node))?;
        let mut raw = f
            .expr(node)
            .ok_or(CoreError::UnknownNode(node))?
            .raw()
            .to_owned();
        let call = parse_invocation(&raw).ok_or(CoreError::UnknownNode(node))?;
        let list = aspects
            .iter()
            .map(|v| v.0.to_string())
            .collect::<Vec<_>>()
            .join(if f.rw { "," } else { ";" });
        if let (Some(a), Some(b)) = (call.args_start, call.args_end) {
            raw.replace_range(a..b, &list);
        } else {
            raw.insert_str(call.core_end, &format!(" {list}"));
        }
        f.replace_expr_raw(node, raw);
        next.reindex()?;
        next.require_kind(
            node,
            "Section",
            |k| matches!(k,RouteCommandKind::Section(s) if s.aspects==aspects),
        )?;
        *self = next;
        Ok(())
    }

    fn marker_comment(&self, node: CstNodeId) -> Option<&crate::CstExpr> {
        let f = self
            .files
            .get(&self.index.command_at(node)?.origin.span.file)?;
        let (line, col) = f.locate_expr(node)?;
        f.line(line)?
            .exprs()
            .get(col + 1)
            .filter(|e| e.raw().starts_with(";@studio-pose "))
    }

    /// Editor-only offsets for commands whose native grammar has no pose fields.
    pub fn marker_pose(&self, node: CstNodeId) -> Option<Pose6> {
        let mut words = self.marker_comment(node)?.raw().split_whitespace().skip(1);
        let mut number = || words.next()?.parse::<f64>().ok().filter(|v| v.is_finite());
        Some(Pose6 {
            x: Meters(number()?),
            y: Meters(number()?),
            yaw: crate::AngleDegrees(number()?),
            pitch: crate::AngleDegrees(number()?),
            roll: crate::AngleDegrees(number()?),
        })
    }

    fn set_marker_pose(&mut self, node: CstNodeId, p: Pose6) -> Result<()> {
        let id = self
            .index
            .command_at(node)
            .ok_or(CoreError::UnknownNode(node))?
            .origin
            .span
            .file;
        let mut next = self.clone();
        let f = next.files.get_mut(&id).ok_or(CoreError::UnknownFile(id))?;
        let raw = format!(
            ";@studio-pose {} {} {} {} {}",
            p.x.0, p.y.0, p.yaw.0, p.pitch.0, p.roll.0
        );
        if let Some(old) = self.marker_comment(node) {
            f.replace_expr_raw(old.id(), raw);
        } else {
            if f.rw
                && f.locate_expr(node).is_some_and(|(line, col)| {
                    f.line(line).is_some_and(|l| col + 1 < l.exprs().len())
                })
            {
                return Err(self.syntax_for_node(
                    node,
                    "RW pose annotation would hide the following command or comment",
                ));
            }
            f.insert_after(node, raw, &mut next.allocator);
        }
        next.reindex()?;
        *self = next;
        Ok(())
    }

    /// Changes `Track.Curve`'s radius argument.
    pub fn set_curve_radius(&mut self, node: CstNodeId, radius: CurveRadius) -> Result<()> {
        self.require_kind(node, "Curve", |kind| {
            matches!(kind, RouteCommandKind::Curve(_))
        })?;
        self.require_finite_node(node, radius.0, "curve radius")?;
        self.set_argument(node, 0, &format_number(radius.0))
    }

    /// Changes `Track.Curve`'s raw cant argument (millimetres).
    pub fn set_curve_cant(&mut self, node: CstNodeId, cant: CantMm) -> Result<()> {
        self.require_kind(node, "Curve", |kind| {
            matches!(kind, RouteCommandKind::Curve(_))
        })?;
        self.require_finite_node(node, cant.0, "curve cant")?;
        self.set_argument(node, 1, &format_number(cant.0))
    }

    /// Changes `Track.Pitch`'s gradient argument (per-mille).
    pub fn set_pitch(&mut self, node: CstNodeId, permille: PitchPermille) -> Result<()> {
        self.require_kind(node, "Pitch", |kind| {
            matches!(kind, RouteCommandKind::Pitch(_))
        })?;
        self.require_finite_node(node, permille.0, "pitch")?;
        self.set_argument(node, 0, &format_number(permille.0))
    }

    /// Changes `Track.Height`'s height argument (metres).
    pub fn set_height(&mut self, node: CstNodeId, height: Meters) -> Result<()> {
        self.require_kind(node, "Height", |kind| {
            matches!(kind, RouteCommandKind::Height(_))
        })?;
        self.require_finite_node(node, height.0, "height")?;
        let native = if self
            .files
            .values()
            .any(|f| f.rw && f.locate_expr(node).is_some())
        {
            height.0 - crate::rw::RAIL_HEIGHT
        } else {
            height.0
        };
        let unit = self
            .index
            .options
            .units_of_length
            .last()
            .copied()
            .filter(|v| *v > 0.)
            .ok_or_else(|| self.syntax_for_node(node, "invalid length unit"))?;
        self.set_argument(node, 0, &format_number(native / unit))
    }

    /// Changes the lateral and vertical offsets of a rail command as one
    /// atomic CST patch and one semantic rebuild.
    pub fn set_rail_offset(&mut self, node: CstNodeId, x: Meters, y: Meters) -> Result<()> {
        self.require_kind(node, "RailStart/Rail/RailEnd", |kind| {
            matches!(
                kind,
                RouteCommandKind::Rail(rail)
                    if !matches!(rail.action, RailAction::TypeChange)
            )
        })?;
        self.require_finite_node(node, x.0, "rail X")?;
        self.require_finite_node(node, y.0, "rail Y")?;
        self.set_arguments(node, &[(1, format_number(x.0)), (2, format_number(y.0))])
    }

    /// Changes a beacon's `Type` argument.
    pub fn set_beacon_type(&mut self, node: CstNodeId, beacon_type: BeaconType) -> Result<()> {
        self.require_kind(node, "Beacon", |kind| {
            matches!(kind, RouteCommandKind::Beacon(_))
        })?;
        self.set_argument(node, 0, &beacon_type.0.to_string())
    }

    /// Changes a beacon's structure index (`-1` is the procedural fallback).
    pub fn set_beacon_structure(&mut self, node: CstNodeId, structure: StructureId) -> Result<()> {
        self.require_kind(node, "Beacon", |kind| {
            matches!(kind, RouteCommandKind::Beacon(_))
        })?;
        if structure.0 < -1 {
            return Err(
                self.syntax_for_node(node, "BeaconStructureIndex must be -1 or non-negative")
            );
        }
        self.set_argument(node, 1, &structure.0.to_string())
    }

    /// Changes a beacon's signed/asymmetric section offset.
    pub fn set_beacon_section(&mut self, node: CstNodeId, section: SectionOffset) -> Result<()> {
        self.require_kind(node, "Beacon", |kind| {
            matches!(kind, RouteCommandKind::Beacon(_))
        })?;
        if section.0 < -1 {
            return Err(self.syntax_for_node(node, "Section must be -1 or non-negative"));
        }
        self.set_argument(node, 2, &section.0.to_string())
    }

    /// Changes a beacon's raw signed 32-bit payload.
    pub fn set_beacon_payload(&mut self, node: CstNodeId, payload: BeaconPayload) -> Result<()> {
        self.require_kind(node, "Beacon", |kind| {
            matches!(kind, RouteCommandKind::Beacon(_))
        })?;
        self.set_argument(node, 3, &payload.0.to_string())
    }

    /// Changes all five placement arguments of a Beacon, FreeObj, SigF, or
    /// functional signal.
    pub fn set_entity_pose(&mut self, node: CstNodeId, pose: Pose6) -> Result<()> {
        if !pose.is_finite() {
            return Err(self.syntax_for_node(node, "pose components must be finite"));
        }
        let Some(kind) = self.index.command_at(node).map(|command| &command.kind) else {
            return Err(self.wrong_kind(node, "placed structure"));
        };
        let base = match kind {
            RouteCommandKind::Limit(_)
            | RouteCommandKind::Stop(_)
            | RouteCommandKind::Station(_) => return self.set_marker_pose(node, pose),
            RouteCommandKind::FreeObj(_) => 2,
            RouteCommandKind::Beacon(_) => 4,
            RouteCommandKind::SigF(_) | RouteCommandKind::FunctionalSignal(_) => 2,
            _ => return Err(self.wrong_kind(node, "placed structure")),
        };
        let updates = [
            (base, format_number(pose.x.0)),
            (base + 1, format_number(pose.y.0)),
            (base + 2, format_number(pose.yaw.0)),
            (base + 3, format_number(pose.pitch.0)),
            (base + 4, format_number(pose.roll.0)),
        ];
        self.set_arguments(node, &updates)
    }

    /// Changes a `Track.FreeObj` rail index argument.
    pub fn set_free_obj_rail(&mut self, node: CstNodeId, rail: RailIndex) -> Result<()> {
        self.require_kind(node, "FreeObj", |kind| {
            matches!(kind, RouteCommandKind::FreeObj(_))
        })?;
        self.set_argument(node, 0, &rail.0.to_string())
    }

    /// Changes a `Track.FreeObj` structure index argument.
    pub fn set_free_obj_structure(
        &mut self,
        node: CstNodeId,
        structure: StructureId,
    ) -> Result<()> {
        self.require_kind(node, "FreeObj", |kind| {
            matches!(kind, RouteCommandKind::FreeObj(_))
        })?;
        if !structure.is_present() {
            return Err(self.syntax_for_node(node, "FreeObj structure index must be non-negative"));
        }
        self.set_argument(node, 1, &structure.0.to_string())
    }

    /// Changes a `Track.SigF` signal lookup index and section offset together.
    pub fn set_sigf_signal_and_section(
        &mut self,
        node: CstNodeId,
        signal: SignalIndex,
        section: SectionOffset,
    ) -> Result<()> {
        self.require_kind(node, "SigF", |kind| {
            matches!(kind, RouteCommandKind::SigF(_))
        })?;
        if section.0 < 0 {
            return Err(self.syntax_for_node(node, "SigF Section offset must be non-negative"));
        }
        self.set_arguments(
            node,
            &[(0, signal.0.to_string()), (1, section.0.to_string())],
        )
    }

    /// Moves a recognized command expression to `new_pos`, inserting a new
    /// explicit-position line in the root CST at the sorted root block and
    /// removing the original expression. Leading-dot `With` commands are
    /// expanded to their canonical `Track.*` name so the moved line stays
    /// self-contained. Returns expression identifiers of the inserted line.
    pub fn relocate_command(
        &mut self,
        node: CstNodeId,
        new_pos: TrackPos,
    ) -> Result<Vec<CstNodeId>> {
        let mut candidate = self.clone();
        let marker = self.marker_comment(node).map(|e| e.id());
        if let Some(id) = marker {
            for file in candidate.files.values_mut() {
                if file.remove_expr(id).is_some() {
                    break;
                }
            }
        }
        let ids = candidate.relocate_command_in_place(node, new_pos)?;
        if let (Some(pose), Some(&new_node)) = (self.marker_pose(node), ids.get(1)) {
            candidate.set_marker_pose(new_node, pose)?;
        }
        let command_node = ids.get(1).copied().ok_or_else(|| {
            self.syntax_for_node(node, "relocated line did not contain a command expression")
        })?;
        if candidate.index.command_at(command_node).is_none() {
            return Err(candidate.syntax_for_node(
                command_node,
                "relocated command is not recognized; relocation reverted",
            ));
        }
        *self = candidate;
        Ok(ids)
    }

    fn relocate_command_in_place(
        &mut self,
        node: CstNodeId,
        new_pos: TrackPos,
    ) -> Result<Vec<CstNodeId>> {
        if !new_pos.0.is_finite() || new_pos.0 < 0.0 {
            return Err(
                self.syntax_for_node(node, "track position must be finite and non-negative")
            );
        }
        let expansions = self
            .index
            .commands
            .iter()
            .filter(|command| command.origin.node == node)
            .count();
        if expansions > 1 {
            return Err(self.syntax_for_node(
                node,
                "command is expanded multiple times by $Include and cannot be relocated by source node",
            ));
        }
        let Some(command) = self.index.command_at(node) else {
            return Err(self.wrong_kind(node, "known Track"));
        };
        let canonical_name = command.kind.canonical_name();
        let (file_id, old_line, old_expr_index, line_only_expression, raw, line_number, line_exprs) =
            self.files
                .iter()
                .find_map(|(id, file)| {
                    file.locate_expr(node).and_then(|(line, expr)| {
                        let line_data = file.line(line)?;
                        let expression = line_data.exprs().get(expr)?;
                        let line_exprs = line_data
                            .exprs()
                            .iter()
                            .map(|expression| expression.raw().to_owned())
                            .collect::<Vec<_>>();
                        Some((
                            *id,
                            line,
                            expr,
                            line_data.exprs().len() == 1,
                            expression.raw().to_owned(),
                            line.saturating_add(1),
                            line_exprs,
                        ))
                    })
                })
                .ok_or(CoreError::UnknownNode(node))?;

        let mut moved_raw = raw;
        if let Some(invocation) = parse_invocation(&moved_raw) {
            if invocation.name.starts_with('.') {
                let mut rewritten = String::with_capacity(moved_raw.len() + canonical_name.len());
                rewritten.push_str(canonical_name);
                rewritten.push_str(&moved_raw[invocation.name_end..]);
                moved_raw = rewritten;
            }
        } else {
            let path = self
                .files
                .get(&file_id)
                .map(|file| file.path().to_path_buf())
                .unwrap_or_default();
            return Err(CoreError::syntax(
                &path,
                line_number,
                "expression is not a simple command",
            ));
        }

        let mut target_line = self.first_root_line_after(new_pos);
        let units = self.index.options.units_of_length.clone();
        let mut remove_whole_line = line_only_expression;
        if !line_only_expression {
            let mut semantic_others = line_exprs
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != old_expr_index)
                .map(|(_, raw)| raw.trim())
                .filter(|text| !text.is_empty() && !text.starts_with(';'));
            let first = semantic_others.next();
            let second = semantic_others.next();
            let only_position_remains = first.is_some_and(|text| {
                !text.starts_with('$')
                    && parse_position_value(text, &units).ok().flatten().is_some()
            }) && second.is_none();
            remove_whole_line = only_position_remains
                && self.following_source_starts_with_position(file_id, old_line.saturating_add(1));
        }

        let file = self
            .files
            .get_mut(&file_id)
            .ok_or(CoreError::UnknownFile(file_id))?;
        if remove_whole_line {
            file.remove_line(old_line)
                .ok_or(CoreError::UnknownNode(node))?;
        } else {
            file.remove_expr(node).ok_or(CoreError::UnknownNode(node))?;
        }
        if file_id == self.root && remove_whole_line {
            if let Some(target) = target_line.as_mut() {
                if *target > old_line {
                    *target = target.saturating_sub(1);
                }
            }
        }
        let ids = self.insert_root_line(target_line, new_pos, moved_raw.trim())?;
        self.reindex()?;
        Ok(ids)
    }

    /// Alias for [`RouteDocument::relocate_command`] that discards the
    /// inserted-line identifiers.
    pub fn set_track_pos(&mut self, node: CstNodeId, new_pos: TrackPos) -> Result<()> {
        self.relocate_command(node, new_pos).map(|_| ())
    }

    /// Inserts a new canonical `"pos, command"` line into the root CST at the
    /// sorted root TrackPos block and rebuilds the index. The command must be
    /// one recognized Track expression (commas inside parentheses are allowed,
    /// but top-level comma-separated commands are rejected). On error the
    /// document is left unchanged.
    pub fn insert_track_command(
        &mut self,
        track_pos: TrackPos,
        command: &str,
    ) -> Result<Vec<CstNodeId>> {
        let mut candidate = self.clone();
        let ids = candidate.insert_track_command_in_place(track_pos, command)?;
        if ids.len() != 2 {
            return Err(CoreError::syntax(
                candidate
                    .files
                    .get(&candidate.root)
                    .map(|file| file.path())
                    .unwrap_or_else(|| Path::new("<route>")),
                1,
                "inserted command must be a single top-level expression; insertion reverted",
            ));
        }
        let Some(command_node) = ids.get(1).copied() else {
            return Err(CoreError::syntax(
                candidate
                    .files
                    .get(&candidate.root)
                    .map(|file| file.path())
                    .unwrap_or_else(|| Path::new("<route>")),
                1,
                "inserted line did not contain a command expression",
            ));
        };
        if !candidate
            .index
            .track_nodes()
            .any(|(_, o)| o.node == command_node)
        {
            return Err(candidate.syntax_for_node(
                command_node,
                "inserted text is not a recognized Track command; insertion reverted",
            ));
        }
        *self = candidate;
        Ok(ids)
    }

    fn insert_track_command_in_place(
        &mut self,
        track_pos: TrackPos,
        command: &str,
    ) -> Result<Vec<CstNodeId>> {
        if !track_pos.0.is_finite() || track_pos.0 < 0.0 {
            return Err(CoreError::syntax(
                self.files
                    .get(&self.root)
                    .map(|file| file.path())
                    .unwrap_or_else(|| Path::new("<route>")),
                1,
                "track position must be finite and non-negative",
            ));
        }
        if command.contains(['\r', '\n']) {
            return Err(CoreError::syntax(
                self.files
                    .get(&self.root)
                    .map(|file| file.path())
                    .unwrap_or_else(|| Path::new("<route>")),
                1,
                "inserted command must be a single line",
            ));
        }
        let target_line = self.first_root_line_after(track_pos);
        let ids = self.insert_root_line(target_line, track_pos, command.trim())?;
        self.reindex()?;
        Ok(ids)
    }

    fn first_root_line_after(&self, track_pos: TrackPos) -> Option<usize> {
        let root_file = self.files.get(&self.root)?;
        let locate = |(position, origin): (TrackPos, CommandOrigin)| {
            if position <= track_pos || origin.span.file != self.root {
                return None;
            }
            // Position markers may live on a separate line. Inserting
            // between one and its first command silently moves the latter.
            let (line, _) = root_file.locate_expr(origin.node)?;
            (0..=line)
                .rev()
                .find(|&i| {
                    root_file.line(i).is_some_and(|l| {
                        l.exprs().iter().any(|e| {
                            let raw = e.raw().split(";;").next().unwrap_or_default().trim();
                            parse_position_value(raw, &self.index.options.units_of_length)
                                .ok()
                                .flatten()
                                .is_some_and(|p| (p - position.0).abs() < 1e-7)
                        })
                    })
                })
                .or(Some(line))
        };
        let command = self
            .index
            .commands
            .iter()
            .map(|v| (v.track_pos, v.origin))
            .find_map(locate);
        // Ignore removed expressions when anchoring a batch move.
        let marker = self.index.extra_track.iter().copied().find_map(locate);
        command.into_iter().chain(marker).min()
    }

    /// Checks whether the next semantic expression in a file explicitly sets a
    /// track position. Used by relocation cleanup to decide whether a line
    /// that would become position-only can be removed without changing the
    /// position inherited by following commands. At file end, only the root is
    /// known to have no continuation; included files are treated
    /// conservatively.
    fn following_source_starts_with_position(&self, file_id: FileId, start_line: usize) -> bool {
        let Some(file) = self.files.get(&file_id) else {
            return false;
        };
        let units = self.index.options.units_of_length.as_slice();
        for line in file.lines().iter().skip(start_line) {
            for expression in line.exprs() {
                let text = expression.raw().trim();
                if text.is_empty() || text.starts_with(';') {
                    continue;
                }
                if text.starts_with('$') {
                    return false;
                }
                return parse_position_value(text, units).ok().flatten().is_some();
            }
        }
        file_id == self.root
    }

    fn insert_root_line(
        &mut self,
        target_line: Option<usize>,
        track_pos: TrackPos,
        command: &str,
    ) -> Result<Vec<CstNodeId>> {
        let unit = self
            .index
            .options
            .units_of_length
            .last()
            .copied()
            .unwrap_or(1.);
        let position = format_number(track_pos.0 / unit);
        let root_id = self.root;
        let root = self
            .files
            .get_mut(&root_id)
            .ok_or(CoreError::UnknownFile(root_id))?;
        let content = if root.rw {
            crate::rw::track_line(&position, command, unit)
                .ok_or_else(|| CoreError::syntax(root.path(), 1, "invalid RW track insertion"))?
        } else {
            format!("{position}, {}", command.trim())
        };
        let default_terminator = root.dominant_terminator();
        let (index, terminator) = match target_line {
            Some(target) if target < root.line_count() => {
                let target_terminator = root
                    .line(target)
                    .map(|line| line.terminator().to_owned())
                    .unwrap_or_default();
                let terminator = if target_terminator.is_empty() {
                    default_terminator.to_owned()
                } else {
                    target_terminator
                };
                (target, terminator)
            }
            _ => {
                let count = root.line_count();
                if count == 0 {
                    (0, String::new())
                } else {
                    let last_terminator = root
                        .line(count.saturating_sub(1))
                        .map(|line| line.terminator().to_owned())
                        .unwrap_or_default();
                    if last_terminator.is_empty() {
                        root.set_last_terminator(default_terminator);
                        (count, String::new())
                    } else {
                        (count, last_terminator)
                    }
                }
            }
        };
        Ok(root.insert_line(index, &content, &terminator, &mut self.allocator))
    }

    fn require_kind(
        &self,
        node: CstNodeId,
        expected: &'static str,
        predicate: impl FnOnce(&RouteCommandKind) -> bool,
    ) -> Result<()> {
        match self.index.command_at(node) {
            Some(command) if predicate(&command.kind) => Ok(()),
            _ => Err(self.wrong_kind(node, expected)),
        }
    }

    fn wrong_kind(&self, node: CstNodeId, expected: &'static str) -> CoreError {
        let (path, line) = self.location_of_node(node);
        CoreError::WrongCommandKind {
            path,
            line,
            node,
            expected,
        }
    }

    fn syntax_for_node(&self, node: CstNodeId, message: impl Into<String>) -> CoreError {
        let (path, line) = self.location_of_node(node);
        CoreError::syntax(&path, line, message)
    }

    fn require_finite_node(&self, node: CstNodeId, value: f64, label: &'static str) -> Result<()> {
        if value.is_finite() {
            Ok(())
        } else {
            Err(self.syntax_for_node(node, format!("{label} must be finite")))
        }
    }

    fn location_of_node(&self, node: CstNodeId) -> (PathBuf, usize) {
        for file in self.files.values() {
            if let Some(line) = file.line_number_of_node(node) {
                return (file.path().to_path_buf(), line);
            }
        }
        (PathBuf::from("<unknown>"), 1)
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = fs::canonicalize(path) {
        return canonical;
    }
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

fn parse_include_candidates<'a>(
    expanded: &'a str,
    including_path: &Path,
    line: usize,
) -> Result<Vec<(&'a str, f64)>> {
    let fields = expanded.split(';').map(str::trim).collect::<Vec<_>>();
    if fields.is_empty() || fields.first().is_none_or(|field| field.is_empty()) {
        return Err(CoreError::InvalidInclude {
            path: including_path.to_path_buf(),
            line,
            message: "expected a file name".to_owned(),
        });
    }
    let mut candidates = Vec::new();
    let mut index = 0usize;
    while index < fields.len() {
        let file = fields[index];
        index = index.saturating_add(1);
        if file.is_empty() {
            return Err(CoreError::InvalidInclude {
                path: including_path.to_path_buf(),
                line,
                message: "file name is empty".to_owned(),
            });
        }
        let weight = if index < fields.len() {
            let text = fields[index];
            index = index.saturating_add(1);
            let parsed = text.parse::<f64>().map_err(|_| CoreError::InvalidInclude {
                path: including_path.to_path_buf(),
                line,
                message: format!("invalid include weight `{text}`"),
            })?;
            if !parsed.is_finite() || parsed <= 0.0 {
                return Err(CoreError::InvalidInclude {
                    path: including_path.to_path_buf(),
                    line,
                    message: "include weights must be finite and positive".to_owned(),
                });
            }
            parsed
        } else {
            1.0
        };
        candidates.push((file, weight));
    }
    Ok(candidates)
}

fn split_include_offset(text: &str) -> std::result::Result<(&str, f64), String> {
    let Some(colon) = text.rfind(':') else {
        return Ok((text, 0.0));
    };
    let (file, suffix) = text.split_at(colon);
    let suffix = &suffix[1..];
    match suffix.trim().parse::<f64>() {
        Ok(offset) if offset.is_finite() => Ok((file, offset)),
        Ok(_) => Err("include position offset must be finite".to_owned()),
        Err(_) => Ok((text, 0.0)),
    }
}

fn format_number(value: f64) -> String {
    if value == 0.0 {
        "0".to_owned()
    } else {
        format!("{value}")
    }
}

// ---------------------------------------------------------------------------
// Index builder and expression semantics
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct ConditionFrame {
    parent_active: bool,
    branch_taken: bool,
}

#[derive(Clone, Copy, Debug)]
struct RailState {
    x: Meters,
    y: Meters,
    rail_type: StructureId,
}

impl Default for RailState {
    fn default() -> Self {
        Self {
            x: Meters::ZERO,
            y: Meters::ZERO,
            rail_type: StructureId(0),
        }
    }
}

enum RailIntentAction {
    Start {
        x: Option<Meters>,
        y: Option<Meters>,
        rail_type: Option<StructureId>,
    },
    Update {
        x: Option<Meters>,
        y: Option<Meters>,
        rail_type: Option<StructureId>,
    },
    End {
        x: Option<Meters>,
        y: Option<Meters>,
    },
    TypeChange {
        rail_type: Option<StructureId>,
    },
}

struct RailIntent {
    origin: CommandOrigin,
    track_pos: TrackPos,
    rail: RailIndex,
    action: RailIntentAction,
}

enum PendingKind {
    Built(RouteCommandKind),
    Rail(RailIntent),
}

struct PendingTrack {
    track_pos: TrackPos,
    kind: PendingKind,
}

struct IndexBuilder {
    turns: Vec<(TrackPos, crate::AngleRadians)>,
    extra_track: Vec<(TrackPos, CommandOrigin)>,
    ground_cycles: BTreeMap<StructureId, Vec<StructureId>>,
    rail_cycles: BTreeMap<StructureId, Vec<StructureId>>,
    warnings: Vec<RouteWarning>,
    units_of_length: Vec<f64>,
    unit_of_speed: f64,
    block_length: Meters,
    cant_behavior: CantBehavior,
    section_behavior: SectionBehavior,
    object_visibility: Option<u8>,
    run_sounds: BTreeMap<i32, i32>,
    flange_sounds: BTreeMap<i32, i32>,
    signal_speeds: BTreeMap<i32, f64>,
    gauge: Meters,
    with_prefix: Option<String>,
    current_track_pos: f64,
    conditions: Vec<ConditionFrame>,
    active: bool,
    substitutions: HashMap<u32, String>,
    rng_state: u64,
    pending: Vec<PendingTrack>,
    asset_roots: AssetRoots,
    environment: Environment,
    traffic: Vec<crate::traffic::Directive>,
    settings: Vec<(String, CommandOrigin)>,
    header_sources: Vec<(String, CommandOrigin, usize)>,
    initial_yaw: crate::AngleRadians,
    assets: Vec<(AssetDeclaration, CommandOrigin)>,
}

impl Default for IndexBuilder {
    fn default() -> Self {
        Self {
            units_of_length: DEFAULT_UNITS.to_vec(),
            unit_of_speed: 1.0,
            block_length: DEFAULT_BLOCK_LENGTH,
            cant_behavior: CantBehavior::Unsigned,
            section_behavior: SectionBehavior::Default,
            object_visibility: Default::default(),
            run_sounds: Default::default(),
            flange_sounds: Default::default(),
            signal_speeds: Default::default(),
            gauge: DEFAULT_RAIL_GAUGE,
            with_prefix: None,
            current_track_pos: 0.0,
            conditions: Vec::new(),
            active: true,
            substitutions: HashMap::new(),
            rng_state: 0x9E37_79B9_7F4A_7C15,
            ground_cycles: BTreeMap::new(),
            rail_cycles: BTreeMap::new(),
            warnings: Vec::new(),
            pending: Vec::new(),
            turns: Vec::new(),
            extra_track: Vec::new(),
            asset_roots: AssetRoots::default(),
            environment: Environment::default(),
            traffic: Vec::new(),
            settings: Vec::new(),
            header_sources: Vec::new(),
            initial_yaw: crate::AngleRadians(0.),
            assets: Vec::new(),
        }
    }
}

impl IndexBuilder {
    fn with_roots(asset_roots: AssetRoots) -> Self {
        Self {
            asset_roots,
            ..Self::default()
        }
    }

    fn next_random_u64(&mut self) -> u64 {
        self.rng_state = self
            .rng_state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.rng_state
    }

    fn next_unit_f64(&mut self) -> f64 {
        ((self.next_random_u64() >> 11) as f64) * (1.0 / 9_007_199_254_740_992.0)
    }

    fn handle_if(&mut self, argument: &str, source: &mut Source<'_>) -> Result<()> {
        let parent = self.active;
        let condition = if parent {
            self.evaluate_condition(argument, source)?
        } else {
            false
        };
        self.conditions.push(ConditionFrame {
            parent_active: parent,
            branch_taken: parent && condition,
        });
        self.active = parent && condition;
        Ok(())
    }

    fn handle_else_if(&mut self, argument: &str, source: &mut Source<'_>) -> Result<()> {
        let Some(frame) = self.conditions.last().copied() else {
            return Err(source.error("$ElseIf() without $If()"));
        };
        let condition = if frame.parent_active && !frame.branch_taken {
            self.evaluate_condition(argument, source)?
        } else {
            false
        };
        let active = frame.parent_active && !frame.branch_taken && condition;
        if let Some(current) = self.conditions.last_mut() {
            current.branch_taken |= active;
        }
        self.active = active;
        Ok(())
    }

    fn handle_else(&mut self, path: &Path, line: usize) -> Result<()> {
        let Some(frame) = self.conditions.last_mut() else {
            return Err(CoreError::syntax(path, line, "$Else() without $If()"));
        };
        let parent = frame.parent_active;
        let already_taken = frame.branch_taken;
        frame.branch_taken = true;
        self.active = parent && !already_taken;
        Ok(())
    }

    fn handle_endif(&mut self, path: &Path, line: usize) -> Result<()> {
        let Some(frame) = self.conditions.pop() else {
            return Err(CoreError::syntax(path, line, "$EndIf() without $If()"));
        };
        self.active = frame.parent_active;
        Ok(())
    }

    fn evaluate_condition(&mut self, argument: &str, source: &mut Source<'_>) -> Result<bool> {
        // Invalid conditions still need a stack frame for the matching Else / EndIf.
        let result = expand_inline(argument, self, source.path, source.line)
            .and_then(|expanded| source.number(expanded.trim(), "condition"));
        match result {
            Ok(value) => Ok(value != 0.),
            Err(CoreError::Syntax { message, .. }) if !source.strict => {
                source
                    .notes
                    .push(format!("Condition treated as false. {message}"));
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    fn assign_substitution(
        &mut self,
        argument: &str,
        rhs: &str,
        path: &Path,
        line: usize,
    ) -> Result<()> {
        let expanded_index = expand_inline(argument, self, path, line)?;
        let index = parse_nonnegative(
            expanded_index.trim(),
            "substitution index",
            &mut Source::new(path, line, true),
        )?;
        let and_index = u32::try_from(index)
            .map_err(|_| CoreError::syntax(path, line, "substitution index is out of range"))?;
        let value = expand_inline(rhs.trim(), self, path, line)?;
        self.substitutions.insert(and_index, value);
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn handle_expression(
        &mut self,
        expanded: &str,
        origin: CommandOrigin,
        source: &mut Source<'_>,
        position_offset: f64,
    ) -> Result<()> {
        // Some legacy position markers have a station comment in the same
        // CSV field (e.g. 41325;;DIH). Keep it on the original CST line.
        let marker = expanded
            .split_once(";;")
            .map_or(expanded, |(head, _)| head.trim_end());
        if let Some(position) = parse_position_value(marker, &self.units_of_length)
            .map_err(|message| source.error(message))?
        {
            let absolute = position + position_offset;
            if !absolute.is_finite() || absolute < 0.0 {
                return Err(source
                    .error("track position plus include offset must be finite and non-negative"));
            }
            if (absolute / self.block_length.0).floor() > 2_000_000.0 {
                return Err(source.error("position exceeds supported block count"));
            }
            self.current_track_pos = absolute;
            return Ok(());
        }

        // Standalone include fragments can lack the parent's With directive.
        // A path after an indexed head distinguishes .Rail(1) path from .Rail(1).
        if !source.strict
            && self.with_prefix.is_none()
            && expanded.starts_with('.')
            && expanded
                .as_bytes()
                .get(1)
                .is_some_and(u8::is_ascii_alphabetic)
        {
            let indexed_path = expanded.split_once('(').is_some_and(|(head, args)| {
                !head.trim_end().contains(char::is_whitespace)
                    && args
                        .split_once(')')
                        .is_some_and(|(_, tail)| !tail.trim().is_empty())
            });
            let namespace = if indexed_path { "Structure" } else { "Track" };
            self.with_prefix = Some(namespace.to_owned());
            source.notes.push(format!(
                "Inferred With {namespace} for a standalone fragment"
            ));
        }
        // Record active declarations before the per-namespace parsers consume
        // them. A With directive can span includes and conditional branches.
        let namespace = if expanded.starts_with('.') {
            self.with_prefix.as_deref().unwrap_or_default()
        } else {
            expanded.split(['.', '(', ' ']).next().unwrap_or_default()
        };
        if [
            "Options",
            "Route",
            "Train",
            "Signal",
            "Structure",
            "Texture",
            "Cycle",
        ]
        .iter()
        .any(|s| namespace.eq_ignore_ascii_case(s))
        {
            self.header_sources
                .push((namespace.to_owned(), origin, source.line));
        }
        if let Some(declaration) =
            parse_asset_declaration(source, expanded, self.with_prefix.as_deref())
        {
            match declaration {
                Ok(declaration) => self.assets.push((declaration, origin)),
                Err(message) => return Err(source.error(message)),
            }
            return Ok(());
        }

        // Indexed declarations have two separate pieces of data, e.g.
        // Train.Run(5) 2. Do not feed them to the simple Track argument parser.
        if (namespace.eq_ignore_ascii_case("Train") || namespace.eq_ignore_ascii_case("Route"))
            && expanded.contains('(')
        {
            if let Some((head, _)) = expanded.split_once('(') {
                let key = head
                    .trim_end()
                    .split_once('.')
                    .map(|(_, s)| s.to_ascii_lowercase())
                    .unwrap_or_default();
                let signal = namespace.eq_ignore_ascii_case("Route") && key == "signal";
                if signal
                    || (namespace.eq_ignore_ascii_case("Train")
                        && matches!(key.as_str(), "run" | "rail" | "flange"))
                {
                    let (index, tail) = crate::assets::parse_indexed_head(
                        source,
                        &expanded[head.len()..],
                        "declaration index",
                    )
                    .map_err(|e| source.error(e))?;
                    let value = tail
                        .trim_start_matches('=')
                        .split(';')
                        .next()
                        .unwrap_or_default()
                        .trim();
                    // parse_indexed_head validates a nonnegative i32.
                    let index = index as i32;
                    if signal {
                        let limit = source.number(value, "signal speed")?;
                        if limit < 0. {
                            return Err(source.error("negative signal speed"));
                        }
                        self.signal_speeds.insert(index, limit);
                    } else {
                        let sound = if value.is_empty() {
                            0
                        } else {
                            parse_i32(value, "sound index", source)?
                        };
                        if sound < 0 {
                            return Err(source.error("negative sound index"));
                        }
                        let table = if key == "flange" {
                            &mut self.flange_sounds
                        } else {
                            &mut self.run_sounds
                        };
                        table.insert(index, sound);
                    }
                    return Ok(());
                }
            }
        }
        if self.parse_cycle(expanded, source)?
            || self
                .environment
                .background_option(expanded, self.with_prefix.as_deref(), source)?
        {
            return Ok(());
        }
        let Some(invocation) = parse_invocation(expanded) else {
            if expanded.starts_with('.')
                || expanded.contains('(')
                || expanded.as_bytes().first().is_some_and(u8::is_ascii_digit)
            {
                source
                    .notes
                    .push("Unrecognized expression preserved in CST".into());
            }
            return Ok(());
        };
        let raw_name = invocation.name.as_str();
        let effective = if raw_name.starts_with('.') {
            let Some(prefix) = self.with_prefix.as_deref() else {
                source.notes.push("Missing With namespace".into());
                return Ok(());
            };
            format!("{prefix}{raw_name}").to_ascii_lowercase()
        } else {
            raw_name.to_ascii_lowercase()
        };

        if let Some(name) = effective.strip_prefix("track.") {
            if TRACK_EXTENSIONS
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case(name))
            {
                self.extra_track
                    .push((TrackPos(self.current_track_pos), origin));
                if !matches!(
                    name,
                    "back" | "background" | "turn" | "pretrain" | "announce" | "announceall"
                ) {
                    // Do not reject a legacy file for optional preview fields.
                    let number = |i, default| {
                        invocation
                            .arg(expanded, i)
                            .and_then(|v| v.trim().parse::<f64>().ok())
                            .filter(|n| n.is_finite())
                            .unwrap_or(default)
                    };
                    let rgb = |offset: usize, default: f64| {
                        std::array::from_fn(|i| number(i + offset, default).clamp(0., 255.) as u8)
                    };
                    let change = match name {
                        "fog" => AtmosphereChange::Fog(RouteFog {
                            range: [number(0, 0.), number(1, 0.)],
                            color: rgb(2, 128.),
                        }),
                        "ambientlight" => AtmosphereChange::Ambient(rgb(0, 255.)),
                        "directionallight" => AtmosphereChange::Diffuse(rgb(0, 255.)),
                        "lightdirection" => AtmosphereChange::Direction(
                            AngleDegrees(number(0, 60.)),
                            AngleDegrees(number(1, -0.5_f64.atan().to_degrees())),
                        ),
                        _ => return Ok(()),
                    };
                    self.environment
                        .changes
                        .push((TrackPos(self.current_track_pos), change));
                    return Ok(());
                }
            }
        }

        let effective = match effective.as_str() {
            "train.gauge" => "route.gauge".to_owned(),
            "train.file" => "train.folder".to_owned(),
            "route.runinterval" | "train.runinterval" => "train.interval".to_owned(),
            _ => effective,
        };
        if matches!(
            effective.as_str(),
            "train.folder"
                | "train.interval"
                | "track.pretrain"
                | "track.announce"
                | "track.announceall"
                | "route.tfoxml"
                | "track.tfoxml"
        ) || effective.starts_with("train.timetable")
            || effective.starts_with("timetable.")
        {
            self.traffic.push(crate::traffic::Directive {
                origin,
                position: TrackPos(self.current_track_pos),
                name: effective,
                values: (0..invocation.args.len())
                    .map(|i| {
                        invocation
                            .arg(expanded, i)
                            .unwrap_or_default()
                            .trim()
                            .to_string()
                    })
                    .collect(),
            });
            return Ok(());
        }
        if effective == "with" {
            let prefix = invocation
                .arg(expanded, 0)
                .map(str::trim)
                .unwrap_or("")
                .trim_matches('.');
            self.with_prefix = if prefix.is_empty() {
                None
            } else {
                Some(prefix.to_owned())
            };
            return Ok(());
        }

        let setting = match effective.as_str() {
            "light.ambient" | "route.ambientlight" => Some("route.ambientlight"),
            "light.diffuse" | "route.directionallight" => Some("route.directionallight"),
            "light.direction" | "route.lightdirection" => Some("route.lightdirection"),
            "route.gauge"
            | "options.blocklength"
            | "options.cantbehavior"
            | "options.sectionbehavior" => Some(effective.as_str()),
            _ => None,
        };
        if let Some(key) = setting {
            self.settings.push((key.to_owned(), origin));
        }
        if effective.starts_with("options.") {
            self.handle_option(&effective, expanded, &invocation, source)?;
            return Ok(());
        }
        match effective.as_str() {
            "light.ambient" | "route.ambientlight" | "light.diffuse" | "route.directionallight" => {
                let mut rgb = [160; 3];
                for (i, c) in rgb.iter_mut().enumerate() {
                    *c = optional_i32(&invocation, expanded, i, 160, "light channel", source)?
                        .clamp(0, 255) as u8;
                }
                if effective.contains("ambient") {
                    self.environment.ambient = rgb;
                } else {
                    self.environment.diffuse = rgb;
                }
                return Ok(());
            }
            "light.direction" | "route.lightdirection" => {
                let pitch = AngleDegrees(optional_f64(
                    &invocation,
                    expanded,
                    0,
                    60.,
                    "pitch",
                    source,
                )?);
                let yaw = AngleDegrees(optional_f64(
                    &invocation,
                    expanded,
                    1,
                    -0.5_f64.atan().to_degrees(),
                    "yaw",
                    source,
                )?);
                self.environment.pitch = pitch;
                self.environment.yaw = yaw;
                return Ok(());
            }
            "track.turn" => {
                let ratio = optional_f64(&invocation, expanded, 0, 0., "turn ratio", source)?;
                self.turns.push((
                    TrackPos(self.current_track_pos),
                    crate::AngleRadians(ratio.atan()),
                ));
                return Ok(());
            }
            "track.back" | "track.background" => {
                let i = optional_i32(&invocation, expanded, 0, 0, "BackgroundIndex", source)?;
                if i < 0 {
                    return Err(source.error("BackgroundIndex must be non-negative"));
                }
                self.environment
                    .backgrounds
                    .push((TrackPos(self.current_track_pos), BackgroundIndex(i as u32)));
                return Ok(());
            }
            _ => {}
        }
        if effective == "route.gauge" {
            let millimetres = required_f64(&invocation, expanded, 0, "gauge", source)?;
            if millimetres <= 0.0 {
                return Err(source.error("Route.Gauge must be greater than zero"));
            }
            self.gauge = Meters(millimetres / 1000.0);
            return Ok(());
        }
        if !effective.starts_with("track.") {
            if !effective.starts_with("route.") && !effective.starts_with("train.") {
                source
                    .notes
                    .push("Unsupported command preserved in CST".into());
            }
            return Ok(());
        }

        let track_pos = TrackPos(self.current_track_pos);
        let Some(kind) =
            self.parse_track_command(&effective, expanded, &invocation, origin, track_pos, source)?
        else {
            return Ok(());
        };
        self.pending.push(PendingTrack { track_pos, kind });
        Ok(())
    }

    fn parse_cycle(&mut self, raw: &str, source: &mut Source<'_>) -> Result<bool> {
        let Some((head, _)) = raw.split_once('(') else {
            return Ok(false);
        };
        let name = head.trim().to_ascii_lowercase();
        let kind = if let Some(k) = name.strip_prefix("cycle.") {
            k
        } else if self
            .with_prefix
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case("cycle"))
        {
            name.trim_start_matches('.')
        } else {
            return Ok(false);
        };
        let table = match kind {
            "rail" => &mut self.rail_cycles,
            "ground" => &mut self.ground_cycles,
            _ => return Ok(false),
        };
        let (id, tail) =
            crate::assets::parse_indexed_head(source, &raw[head.len()..], "cycle index")
                .map_err(|m| source.error(m))?;
        let tail = tail.trim_start();
        let tail = if tail
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case(".params"))
        {
            tail[7..].trim_start()
        } else {
            tail
        };
        let mut entries = Vec::new();
        for value in tail
            .trim_start_matches('=')
            .trim()
            .trim_end_matches(';')
            .split(';')
        {
            let index = if value.trim().is_empty() {
                0
            } else {
                parse_i32(value, "cycle member", source)?
            };
            if index < 0 {
                return Err(source.error("negative cycle member"));
            }
            entries.push(StructureId(index));
        }
        table.insert(StructureId(id as i32), entries);
        Ok(true)
    }

    fn handle_option(
        &mut self,
        name: &str,
        raw: &str,
        invocation: &Invocation,
        source: &mut Source<'_>,
    ) -> Result<()> {
        match name {
            "options.startingdirection" => {
                let x = required_f64(invocation, raw, 0, "X", source)?;
                let z = required_f64(invocation, raw, 1, "Z", source)?;
                if x == 0. && z == 0. {
                    return Err(source.error("Options.StartingDirection requires a nonzero vector"));
                }
                self.initial_yaw = crate::AngleRadians(x.atan2(z));
            }
            "options.unitoflength" => {
                let count = (0..invocation.args.len())
                    .rfind(|&i| arg_text(invocation, raw, i).is_some())
                    .map_or(0, |i| i + 1);
                if count == 0 {
                    self.units_of_length = DEFAULT_UNITS.to_vec();
                    return Ok(());
                }
                let mut factors = Vec::with_capacity(count);
                for index in 0..count {
                    let value = match arg_text(invocation, raw, index) {
                        Some(text) => source.number(text, "length unit factor")?,
                        None => {
                            if index == 0 {
                                1.0
                            } else {
                                0.0
                            }
                        }
                    };
                    if !value.is_finite() || value < 0.0 {
                        return Err(source.error(
                            "Options.UnitOfLength factors must be finite and non-negative",
                        ));
                    }
                    factors.push(value);
                }
                self.units_of_length = factors;
            }
            "options.unitofspeed" => {
                let factor = optional_f64(invocation, raw, 0, 1.0, "speed unit factor", source)?;
                if factor <= 0.0 || !factor.is_finite() {
                    return Err(
                        source.error("Options.UnitOfSpeed must be finite and greater than zero")
                    );
                }
                self.unit_of_speed = factor;
            }
            "options.blocklength" => {
                let value = optional_length(
                    invocation,
                    raw,
                    0,
                    &self.units_of_length,
                    "block length",
                    source,
                )?
                .unwrap_or(DEFAULT_BLOCK_LENGTH);
                if value.0 <= 0.0 {
                    return Err(source.error("Options.BlockLength must be greater than zero"));
                }
                if (self.current_track_pos / value.0).floor() > 2_000_000.0
                    || self
                        .pending
                        .iter()
                        .any(|cmd| (cmd.track_pos.0 / value.0).floor() > 2_000_000.0)
                {
                    return Err(source.error("block length exceeds supported block count"));
                }
                self.block_length = value;
            }
            "options.cantbehavior" => {
                let value = optional_i64(invocation, raw, 0, 0, "cant behavior", source)?;
                self.cant_behavior = match value {
                    0 => CantBehavior::Unsigned,
                    1 => CantBehavior::Signed,
                    _ => {
                        return Err(source.error("Options.CantBehavior must be 0 or 1"));
                    }
                };
            }
            "options.objectvisibility" => {
                let mode = optional_i64(invocation, raw, 0, 0, "object visibility", source)?;
                if !(0..=3).contains(&mode) {
                    return Err(source.error("Options.ObjectVisibility must be 0–3"));
                }
                self.object_visibility = Some(mode as u8);
            }
            "options.sectionbehavior" => {
                let value = optional_i64(invocation, raw, 0, 0, "section behavior", source)?;
                self.section_behavior = match value {
                    0 => SectionBehavior::Default,
                    1 => SectionBehavior::Simplified,
                    _ => {
                        return Err(source.error("Options.SectionBehavior must be 0 or 1"));
                    }
                };
            }
            _ => source
                .notes
                .push("Unsupported option preserved in CST".into()),
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn parse_track_command(
        &self,
        name: &str,
        raw: &str,
        invocation: &Invocation,
        origin: CommandOrigin,
        track_pos: TrackPos,
        source: &mut Source<'_>,
    ) -> Result<Option<PendingKind>> {
        let units = self.units_of_length.as_slice();
        let kind = match name {
            "track.curve" => {
                let radius = optional_length(invocation, raw, 0, units, "Radius", source)?
                    .unwrap_or(Meters(0.));
                let cant = CantMm(optional_f64(
                    invocation,
                    raw,
                    1,
                    0.0,
                    "CantInMillimeters",
                    source,
                )?);
                PendingKind::Built(RouteCommandKind::Curve(CurveCommand {
                    origin,
                    track_pos,
                    radius: CurveRadius(radius.0),
                    cant,
                }))
            }
            "track.pitch" => PendingKind::Built(RouteCommandKind::Pitch(PitchCommand {
                origin,
                track_pos,
                permille: PitchPermille(optional_f64(
                    invocation,
                    raw,
                    0,
                    0.0,
                    "ValueInPermille",
                    source,
                )?),
            })),
            "track.height" => {
                let height =
                    optional_length(invocation, raw, 0, units, "Y", source)?.unwrap_or(Meters(0.));
                PendingKind::Built(RouteCommandKind::Height(HeightCommand {
                    origin,
                    track_pos,
                    height,
                }))
            }
            "track.railstart" | "track.rail" => {
                let rail = required_rail_index(invocation, raw, 0, source)?;
                require_secondary_rail(rail, source)?;
                let x = optional_length(invocation, raw, 1, units, "X", source)?;
                let y = optional_length(invocation, raw, 2, units, "Y", source)?;
                // Keep valid offsets even if only the optional type is bad.
                let rail_type =
                    match optional_structure(invocation, raw, 3, false, "RailType", source) {
                        Err(CoreError::Syntax { message, .. }) if !source.strict => {
                            source.notes.push(format!("Ignored RailType. {message}"));
                            None
                        }
                        other => other?,
                    };
                let action = if name == "track.railstart" {
                    RailIntentAction::Start { x, y, rail_type }
                } else {
                    RailIntentAction::Update { x, y, rail_type }
                };
                PendingKind::Rail(RailIntent {
                    origin,
                    track_pos,
                    rail,
                    action,
                })
            }
            "track.railend" => {
                let rail = required_rail_index(invocation, raw, 0, source)?;
                require_secondary_rail(rail, source)?;
                let x = optional_length(invocation, raw, 1, units, "X", source)?;
                let y = optional_length(invocation, raw, 2, units, "Y", source)?;
                PendingKind::Rail(RailIntent {
                    origin,
                    track_pos,
                    rail,
                    action: RailIntentAction::End { x, y },
                })
            }
            "track.railtype" => {
                let rail =
                    optional_rail_index(invocation, raw, 0, source)?.unwrap_or(RailIndex::PRIMARY);
                let rail_type = optional_structure(invocation, raw, 1, false, "RailType", source)?;
                PendingKind::Rail(RailIntent {
                    origin,
                    track_pos,
                    rail,
                    action: RailIntentAction::TypeChange { rail_type },
                })
            }
            "track.pole" | "track.poleend" => {
                let rail =
                    optional_rail_index(invocation, raw, 0, source)?.unwrap_or(RailIndex::PRIMARY);
                let spec = if name == "track.poleend" {
                    None
                } else {
                    let additional_rails = optional_rail_index(invocation, raw, 1, source)?
                        .unwrap_or(RailIndex::PRIMARY);
                    let location = optional_f64(invocation, raw, 2, 0., "Location", source)?;
                    let interval = optional_length(invocation, raw, 3, units, "Interval", source)?
                        .unwrap_or(self.block_length);
                    if interval.0 <= 0. {
                        return Err(source.error("pole interval must be positive"));
                    }
                    let structure =
                        optional_structure(invocation, raw, 4, false, "PoleIndex", source)?
                            .unwrap_or(StructureId(0));
                    Some(crate::PoleSpec {
                        additional_rails,
                        location,
                        interval,
                        structure,
                    })
                };
                PendingKind::Built(RouteCommandKind::Pole(crate::PoleCommand {
                    origin,
                    track_pos,
                    rail,
                    spec,
                }))
            }
            "track.wall" | "track.dike" => {
                let rail =
                    optional_rail_index(invocation, raw, 0, source)?.unwrap_or(RailIndex::PRIMARY);
                let direction = optional_direction(invocation, raw, 1, 0, "Direction", source)?;
                let structure =
                    optional_structure(invocation, raw, 2, false, "StructureIndex", source)?
                        .unwrap_or(StructureId(0));
                let action = WallAction::Set {
                    direction,
                    structure,
                };
                if name == "track.wall" {
                    PendingKind::Built(RouteCommandKind::Wall(WallCommand {
                        origin,
                        track_pos,
                        rail,
                        action,
                    }))
                } else {
                    PendingKind::Built(RouteCommandKind::Dike(DikeCommand {
                        origin,
                        track_pos,
                        rail,
                        action,
                    }))
                }
            }
            "track.wallend" | "track.dikeend" => {
                let rail =
                    optional_rail_index(invocation, raw, 0, source)?.unwrap_or(RailIndex::PRIMARY);
                let action = WallAction::End;
                if name == "track.wallend" {
                    PendingKind::Built(RouteCommandKind::Wall(WallCommand {
                        origin,
                        track_pos,
                        rail,
                        action,
                    }))
                } else {
                    PendingKind::Built(RouteCommandKind::Dike(DikeCommand {
                        origin,
                        track_pos,
                        rail,
                        action,
                    }))
                }
            }
            "track.ground" => {
                let structure =
                    optional_structure(invocation, raw, 0, false, "CycleIndex", source)?
                        .unwrap_or(StructureId(0));
                PendingKind::Built(RouteCommandKind::Ground(crate::GroundCommand {
                    origin,
                    track_pos,
                    structure,
                }))
            }
            "track.crack" => {
                let rail1 =
                    optional_rail_index(invocation, raw, 0, source)?.unwrap_or(RailIndex::PRIMARY);
                let rail2 =
                    optional_rail_index(invocation, raw, 1, source)?.unwrap_or(RailIndex::PRIMARY);
                let structure =
                    optional_structure(invocation, raw, 2, false, "CrackStructureIndex", source)?
                        .unwrap_or(StructureId(0));
                if rail1 == rail2 {
                    return Err(source.error("Track.Crack needs two different rails"));
                }
                PendingKind::Built(RouteCommandKind::Crack(crate::CrackCommand {
                    origin,
                    track_pos,
                    rail1,
                    rail2,
                    structure,
                }))
            }
            "track.form" => {
                let rail1 =
                    optional_rail_index(invocation, raw, 0, source)?.unwrap_or(RailIndex::PRIMARY);
                let side = match arg_text(invocation, raw, 1) {
                    Some(v) if v.eq_ignore_ascii_case("L") => Some(crate::FormSide::Left),
                    Some(v) if v.eq_ignore_ascii_case("R") => Some(crate::FormSide::Right),
                    _ => None,
                };
                let rail2 = if side.is_some() {
                    RailIndex::PRIMARY
                } else {
                    optional_rail_index(invocation, raw, 1, source)?.unwrap_or(RailIndex::PRIMARY)
                };
                let roof_structure =
                    optional_structure(invocation, raw, 2, false, "RoofStructureIndex", source)?
                        .unwrap_or(StructureId(0));
                let form_structure =
                    optional_structure(invocation, raw, 3, false, "FormStructureIndex", source)?
                        .unwrap_or(StructureId(0));
                PendingKind::Built(RouteCommandKind::Form(FormCommand {
                    origin,
                    track_pos,
                    rail1,
                    rail2,
                    side,
                    roof_structure,
                    form_structure,
                }))
            }
            "track.freeobj" => {
                let rail =
                    optional_rail_index(invocation, raw, 0, source)?.unwrap_or(RailIndex::PRIMARY);
                if invocation.args.len() < 2 {
                    return Err(source.error("Track.FreeObj requires rail and structure slots"));
                }
                let structure =
                    optional_structure(invocation, raw, 1, false, "FreeObjStructureIndex", source)?
                        .unwrap_or(StructureId(0));
                let pose = parse_pose(invocation, raw, 2, units, source)?;
                PendingKind::Built(RouteCommandKind::FreeObj(FreeObj {
                    origin,
                    track_pos,
                    rail,
                    structure,
                    pose,
                }))
            }
            "track.beacon" => {
                // openBVE treats omitted and empty Beacon arguments as zero
                // (`Track.Beacon 80;;;1` is common in modern routes).
                let beacon_type = BeaconType(optional_i32(invocation, raw, 0, 0, "Type", source)?);
                let structure_value =
                    optional_i32(invocation, raw, 1, 0, "BeaconStructureIndex", source)?;
                if structure_value < -1 {
                    return Err(source.error("BeaconStructureIndex must be -1 or non-negative"));
                }
                let section_value = optional_i32(invocation, raw, 2, 0, "Section", source)?;
                if section_value < -1 {
                    return Err(source.error("Section must be -1 or non-negative"));
                }
                let payload = BeaconPayload(optional_i32(invocation, raw, 3, 0, "Data", source)?);
                let pose = parse_pose(invocation, raw, 4, units, source)?;
                PendingKind::Built(RouteCommandKind::Beacon(Beacon {
                    origin,
                    track_pos,
                    beacon_type,
                    structure: StructureId(structure_value),
                    section_offset: SectionOffset(section_value),
                    section_anchor: SectionIndex::default(),
                    payload,
                    pose,
                }))
            }
            "track.section" | "track.sectionp" | "track.sections" => {
                if invocation.args.is_empty() {
                    return Err(source.error("Track.Section requires at least one aspect"));
                }
                let mut aspects = Vec::with_capacity(invocation.args.len());
                for index in 0..invocation.args.len() {
                    let Some(text) = arg_text(invocation, raw, index) else {
                        continue;
                    };
                    let value = parse_nonnegative(text, "Aspect", source)?;
                    let aspect = u32::try_from(value)
                        .map_err(|_| source.error("Aspect value is out of range"))?;
                    aspects.push(SignalAspect(aspect));
                }
                if aspects.is_empty() {
                    return Err(source.error("Track.Section requires at least one aspect"));
                }
                PendingKind::Built(RouteCommandKind::Section(Section {
                    origin,
                    track_pos,
                    block_index: SectionIndex::default(),
                    source: SectionSource::Explicit,
                    aspects,
                }))
            }
            "track.sigf" => {
                let signal_index = optional_i32(invocation, raw, 0, 0, "SignalIndex", source)?;
                let signal_index = usize::try_from(signal_index)
                    .map_err(|_| source.error("SignalIndex must be non-negative"))?;
                let section_offset = optional_i32(invocation, raw, 1, 0, "Section", source)?;
                if section_offset < 0 {
                    return Err(source.error("Section must be non-negative"));
                }
                let pose = parse_pose(invocation, raw, 2, units, source)?;
                PendingKind::Built(RouteCommandKind::SigF(SigF {
                    origin,
                    track_pos,
                    signal_index: SignalIndex(signal_index),
                    section_offset: SectionOffset(section_offset),
                    section_anchor: SectionIndex::default(),
                    pose,
                }))
            }
            "track.signal" | "track.sig" => {
                let aspects_code = optional_i32(invocation, raw, 0, -2, "Aspects", source)?;
                let unused = match arg_text(invocation, raw, 1) {
                    Some(text) => text.parse().ok(),
                    None => None,
                };
                let pose = parse_pose(invocation, raw, 2, units, source)?;
                PendingKind::Built(RouteCommandKind::FunctionalSignal(FunctionalSignal {
                    origin,
                    track_pos,
                    aspects_code,
                    unused,
                    governed_section: SectionIndex::default(),
                    pose,
                }))
            }
            "track.limit" => {
                let speed = optional_f64(invocation, raw, 0, 0.0, "Speed", source)?;
                if speed < 0.0 {
                    return Err(source.error("Track.Limit Speed must be non-negative"));
                }
                let post = optional_direction(invocation, raw, 1, 0, "Post", source)?;
                let course = optional_direction(invocation, raw, 2, 0, "Course", source)?;
                PendingKind::Built(RouteCommandKind::Limit(SpeedLimit {
                    origin,
                    track_pos,
                    speed: SpeedKph(speed * self.unit_of_speed),
                    post,
                    course,
                }))
            }
            "track.stop" | "track.stoppos" => {
                let direction = optional_direction(invocation, raw, 0, 0, "Direction", source)?;
                let backward_tolerance =
                    optional_length(invocation, raw, 1, units, "BackwardTolerance", source)?
                        .unwrap_or(Meters(5.0));
                let forward_tolerance =
                    optional_length(invocation, raw, 2, units, "ForwardTolerance", source)?
                        .unwrap_or(Meters(5.0));
                if backward_tolerance.0 <= 0.0 || forward_tolerance.0 <= 0.0 {
                    return Err(source.error("Track.Stop tolerances must be greater than zero"));
                }
                let cars_value = optional_i64(invocation, raw, 3, 0, "Cars", source)?;
                let cars = u16::try_from(cars_value)
                    .map_err(|_| source.error("Cars must be a non-negative 16-bit integer"))?;
                PendingKind::Built(RouteCommandKind::Stop(StationStop {
                    origin,
                    track_pos,
                    direction,
                    backward_tolerance,
                    forward_tolerance,
                    cars,
                }))
            }
            "track.sta" | "track.station" => {
                let station = parse_station(
                    name == "track.station",
                    invocation,
                    raw,
                    origin,
                    track_pos,
                    source,
                )?;
                PendingKind::Built(RouteCommandKind::Station(station))
            }
            _ => {
                source
                    .notes
                    .push("Unsupported track command preserved in CST".into());
                return Ok(None);
            }
        };
        Ok(Some(kind))
    }

    fn finish(mut self, files: &BTreeMap<FileId, CstFile>) -> RouteIndex {
        self.pending
            .sort_by(|left, right| left.track_pos.0.total_cmp(&right.track_pos.0));

        let options = RouteOptions {
            units_of_length: self.units_of_length,
            unit_of_speed: self.unit_of_speed,
            block_length: self.block_length,
            cant_behavior: self.cant_behavior,
            section_behavior: self.section_behavior,
            object_visibility: self.object_visibility,
            run_sounds: self.run_sounds,
            flange_sounds: self.flange_sounds,
            signal_speeds: self.signal_speeds,
            gauge: self.gauge,
        };
        self.environment
            .backgrounds
            .sort_by(|a, b| a.0 .0.total_cmp(&b.0 .0));
        self.environment
            .changes
            .sort_by(|a, b| a.0 .0.total_cmp(&b.0 .0));
        self.extra_track.sort_by(|a, b| a.0 .0.total_cmp(&b.0 .0));
        self.turns.sort_by(|a, b| a.0 .0.total_cmp(&b.0 .0));
        let mut index = RouteIndex {
            turns: self.turns,
            extra_track: self.extra_track,
            ground_cycles: self.ground_cycles,
            rail_cycles: self.rail_cycles,
            warnings: self.warnings,
            environment: self.environment,
            traffic: self.traffic,
            settings: self.settings,
            header_sources: self.header_sources,
            initial_yaw: self.initial_yaw,
            options: options.clone(),
            ..RouteIndex::default()
        };
        let mut curves = Vec::new();
        let mut pitches = Vec::new();
        let mut heights = Vec::new();
        let mut last_rails: BTreeMap<u32, RailState> = BTreeMap::new();

        for pending in self.pending {
            let mut kind = match pending.kind {
                PendingKind::Built(kind) => kind,
                PendingKind::Rail(intent) => {
                    RouteCommandKind::Rail(resolve_rail_intent(intent, &mut last_rails))
                }
            };
            match &mut kind {
                RouteCommandKind::Section(section) => {
                    section.block_index = SectionIndex(index.sections.len());
                }
                RouteCommandKind::SigF(signal) => {
                    signal.section_anchor = SectionIndex(index.sections.len());
                }
                RouteCommandKind::Beacon(beacon) => {
                    beacon.section_anchor = SectionIndex(index.sections.len());
                }
                RouteCommandKind::FunctionalSignal(signal) => {
                    let block_index = SectionIndex(index.sections.len());
                    index.sections.push(Section {
                        origin: signal.origin,
                        track_pos: signal.track_pos,
                        block_index,
                        source: SectionSource::ImplicitSignal,
                        aspects: implicit_signal_aspects(signal.aspects_code),
                    });
                    signal.governed_section = SectionIndex(index.sections.len());
                }
                _ => {}
            }
            let command = RouteCommand::from_kind(kind);
            match &command.kind {
                RouteCommandKind::Curve(curve) => curves.push(CurveEvent {
                    track_pos: curve.track_pos,
                    radius: curve.radius,
                    cant: curve.cant,
                }),
                RouteCommandKind::Pitch(pitch) => pitches.push(PitchEvent {
                    track_pos: pitch.track_pos,
                    permille: pitch.permille,
                }),
                RouteCommandKind::Height(height) => heights.push(HeightEvent {
                    track_pos: height.track_pos,
                    height: height.height,
                }),
                RouteCommandKind::Rail(rail) => index.rails.push(rail.clone()),
                RouteCommandKind::Wall(wall) => index.walls.push(wall.clone()),
                RouteCommandKind::Pole(pole) => index.poles.push(pole.clone()),
                RouteCommandKind::Dike(dike) => index.dikes.push(dike.clone()),
                RouteCommandKind::Ground(ground) => index.grounds.push(ground.clone()),
                RouteCommandKind::Crack(crack) => index.cracks.push(crack.clone()),
                RouteCommandKind::Form(form) => index.forms.push(form.clone()),
                RouteCommandKind::FreeObj(object) => index.free_objects.push(object.clone()),
                RouteCommandKind::Beacon(beacon) => index.beacons.push(beacon.clone()),
                RouteCommandKind::Section(section) => index.sections.push(section.clone()),
                RouteCommandKind::SigF(signal) => index.sigfs.push(signal.clone()),
                RouteCommandKind::FunctionalSignal(signal) => {
                    index.functional_signals.push(signal.clone());
                }
                RouteCommandKind::Limit(limit) => index.limits.push(limit.clone()),
                RouteCommandKind::Stop(stop) => index.stops.push(stop.clone()),
                RouteCommandKind::Station(station) => index.stations.push(station.clone()),
            }
            index.commands.push(command);
        }

        index.alignment = TrackAlignment {
            curves,
            pitches,
            heights,
            cant_behavior: options.cant_behavior,
            gauge: options.gauge,
        };
        index.secondary_rails = SecondaryRailSchedule::from_commands(&index.rails);
        index.assets = AssetDictionary::from_declarations(self.asset_roots, self.assets, files);
        index
    }
}

fn resolve_rail_intent(
    intent: RailIntent,
    last_rails: &mut BTreeMap<u32, RailState>,
) -> RailCommand {
    let previous = last_rails.get(&intent.rail.0).copied().unwrap_or_default();
    let resets_cycle = !matches!(
        intent.action,
        RailIntentAction::Update {
            rail_type: None,
            ..
        } | RailIntentAction::End { .. }
    );
    let (x, y, rail_type, action) = match intent.action {
        RailIntentAction::Start { x, y, rail_type } => (
            x.unwrap_or(previous.x),
            y.unwrap_or(previous.y),
            rail_type.unwrap_or(previous.rail_type),
            RailAction::Start,
        ),
        RailIntentAction::Update { x, y, rail_type } => (
            x.unwrap_or(previous.x),
            y.unwrap_or(previous.y),
            rail_type.unwrap_or(previous.rail_type),
            RailAction::Update,
        ),
        RailIntentAction::End { x, y } => (
            x.unwrap_or(previous.x),
            y.unwrap_or(previous.y),
            previous.rail_type,
            RailAction::End,
        ),
        RailIntentAction::TypeChange { rail_type } => (
            previous.x,
            previous.y,
            rail_type.unwrap_or(StructureId(0)),
            RailAction::TypeChange,
        ),
    };
    let state = RailState { x, y, rail_type };
    last_rails.insert(intent.rail.0, state);
    RailCommand {
        origin: intent.origin,
        track_pos: intent.track_pos,
        rail: intent.rail,
        x,
        y,
        rail_type,
        resets_cycle,
        action,
    }
}

/// Aspect list for the implicit section created by `Track.Signal` / `Track.Sig`.
/// The mapping mirrors openBVE's built-in signal table, including normalising
/// unsupported codes the same way as the CSV/RW parser.
fn implicit_signal_aspects(code: i32) -> Vec<SignalAspect> {
    let normalized = match code {
        1 | 2 | -2 | -3 | 3 | 4 | -4 | 5 | -5 | 6 => code,
        -6 => 6,
        -1 => 1,
        _ => -4,
    };
    let numbers: &[u32] = match normalized {
        1 => &[0, 2, 3],
        2 => &[0, 2],
        -2 => &[0, 4],
        -3 | 3 => &[0, 2, 4],
        4 => &[0, 1, 2, 4],
        -4 => &[0, 2, 3, 4],
        5 => &[0, 1, 2, 3, 4],
        -5 => &[0, 2, 3, 4, 5],
        6 => &[0, 1, 2, 3, 4, 5],
        _ => &[0, 2],
    };
    numbers.iter().copied().map(SignalAspect).collect()
}

fn arg_text<'a>(invocation: &Invocation, raw: &'a str, index: usize) -> Option<&'a str> {
    invocation
        .arg(raw, index)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn required_arg<'a>(
    invocation: &Invocation,
    raw: &'a str,
    index: usize,
    field: &str,
    source: &mut Source<'_>,
) -> Result<&'a str> {
    arg_text(invocation, raw, index).ok_or_else(|| source.error(format!("{field} is required")))
}

fn required_f64(
    invocation: &Invocation,
    raw: &str,
    index: usize,
    field: &str,
    source: &mut Source<'_>,
) -> Result<f64> {
    let text = required_arg(invocation, raw, index, field, source)?;
    source.number(text, field)
}

fn optional_f64(
    invocation: &Invocation,
    raw: &str,
    index: usize,
    default: f64,
    field: &str,
    source: &mut Source<'_>,
) -> Result<f64> {
    match arg_text(invocation, raw, index) {
        Some(text) => source.number(text, field),
        None => Ok(default),
    }
}

fn parse_i32(text: &str, field: &str, source: &mut Source<'_>) -> Result<i32> {
    source.integer(text, field).map_err(|msg| source.error(msg))
}

fn optional_i32(
    invocation: &Invocation,
    raw: &str,
    index: usize,
    default: i32,
    field: &str,
    source: &mut Source<'_>,
) -> Result<i32> {
    match arg_text(invocation, raw, index) {
        None => Ok(default),
        Some(text) => parse_i32(text, field, source),
    }
}

fn optional_i64(
    invocation: &Invocation,
    raw: &str,
    index: usize,
    default: i64,
    field: &str,
    source: &mut Source<'_>,
) -> Result<i64> {
    match arg_text(invocation, raw, index) {
        Some(text) => parse_i32(text, field, source).map(i64::from),
        None => Ok(default),
    }
}

fn parse_nonnegative(text: &str, field: &str, source: &mut Source<'_>) -> Result<u64> {
    let value = parse_i32(text, field, source)?;
    u64::try_from(value).map_err(|_| source.error(format!("{field} must be non-negative")))
}

fn parse_length_value(
    text: &str,
    units: &[f64],
    field: &str,
    source: &mut Source<'_>,
) -> Result<Meters> {
    let parts = text.split(':').map(str::trim).collect::<Vec<_>>();
    if parts.is_empty() || parts.len() > units.len() {
        return Err(source.error(format!("{field} has too many colon-separated components")));
    }
    let mut values = Vec::with_capacity(parts.len());
    for part in &parts {
        values.push(source.number(part, field)?);
    }
    let unit_start = units.len().saturating_sub(values.len());
    let mut total = 0.0;
    for (offset, value) in values.iter().enumerate() {
        total += value * units.get(unit_start + offset).copied().unwrap_or(0.0);
    }
    if !total.is_finite() {
        return Err(source.error(format!("{field} is out of range")));
    }
    Ok(Meters(total))
}

fn parse_position_value(text: &str, units: &[f64]) -> std::result::Result<Option<f64>, String> {
    let parts = text.split(':').map(str::trim).collect::<Vec<_>>();
    let mut values = Vec::with_capacity(parts.len());
    for part in &parts {
        match part.parse::<f64>() {
            Ok(value) if value.is_finite() => values.push(value),
            Ok(_) => return Err("track position must be finite".to_owned()),
            Err(_) => {
                let prefix = text.split(':').next().unwrap_or("");
                let position_like_prefix = prefix
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'+'));
                if text.contains(':') && (!values.is_empty() || position_like_prefix) {
                    return Err(format!("invalid track position component `{part}`"));
                }
                return Ok(None);
            }
        }
    }
    if values.is_empty() {
        return Ok(None);
    }
    if values.len() > units.len() {
        return Err(
            "track position has too many colon-separated components for Options.UnitOfLength"
                .to_owned(),
        );
    }
    let unit_start = units.len().saturating_sub(values.len());
    let mut total = 0.0;
    for (offset, value) in values.iter().enumerate() {
        total += value * units.get(unit_start + offset).copied().unwrap_or(0.0);
    }
    if !total.is_finite() || total < 0.0 {
        return Err("track position must be finite and non-negative".to_owned());
    }
    Ok(Some(total))
}

fn optional_length(
    invocation: &Invocation,
    raw: &str,
    index: usize,
    units: &[f64],
    field: &str,
    source: &mut Source<'_>,
) -> Result<Option<Meters>> {
    match arg_text(invocation, raw, index) {
        Some(text) => Ok(Some(parse_length_value(text, units, field, source)?)),
        None => Ok(None),
    }
}

fn optional_rail_index(
    invocation: &Invocation,
    raw: &str,
    index: usize,
    source: &mut Source<'_>,
) -> Result<Option<RailIndex>> {
    match arg_text(invocation, raw, index) {
        Some(text) => Ok(Some(parse_rail_index(text, source)?)),
        None => Ok(None),
    }
}

fn required_rail_index(
    invocation: &Invocation,
    raw: &str,
    index: usize,
    source: &mut Source<'_>,
) -> Result<RailIndex> {
    let text = required_arg(invocation, raw, index, "RailIndex", source)?;
    parse_rail_index(text, source)
}

fn parse_rail_index(text: &str, source: &mut Source<'_>) -> Result<RailIndex> {
    if let Ok(id) = text.trim().parse::<u32>() {
        return Ok(RailIndex(id));
    }
    let value = parse_nonnegative(text, "RailIndex", source)?;
    let rail = u32::try_from(value)
        .map_err(|_| source.error(format!("RailIndex {value} must fit in 0..=4294967295")))?;
    Ok(RailIndex::new(rail))
}

fn require_secondary_rail(rail: RailIndex, source: &mut Source<'_>) -> Result<()> {
    if rail.is_primary() {
        Err(source.error("RailIndex 0 is the implicit primary rail and cannot be started or ended"))
    } else {
        Ok(())
    }
}

fn optional_structure(
    invocation: &Invocation,
    raw: &str,
    index: usize,
    allow_minus_one: bool,
    field: &str,
    source: &mut Source<'_>,
) -> Result<Option<StructureId>> {
    let Some(text) = arg_text(invocation, raw, index) else {
        return Ok(None);
    };
    let value = parse_i32(text, field, source)?;
    if value < 0 && !(allow_minus_one && value == -1) {
        return Err(source.error(format!("{field} must be non-negative")));
    }
    Ok(Some(StructureId(value)))
}

fn optional_direction(
    invocation: &Invocation,
    raw: &str,
    index: usize,
    default: i64,
    field: &str,
    source: &mut Source<'_>,
) -> Result<i8> {
    match arg_text(invocation, raw, index) {
        Some(v) if v.eq_ignore_ascii_case("L") => return Ok(-1),
        Some(v) if v.eq_ignore_ascii_case("R") => return Ok(1),
        Some(v) if v.eq_ignore_ascii_case("B") => return Ok(0),
        _ => {}
    }
    let value = optional_i64(invocation, raw, index, default, field, source)?;
    let direction =
        i8::try_from(value).map_err(|_| source.error(format!("{field} must be -1, 0, or 1")))?;
    if !(-1..=1).contains(&direction) {
        return Err(source.error(format!("{field} must be -1, 0, or 1")));
    }
    Ok(direction)
}

fn parse_pose(
    invocation: &Invocation,
    raw: &str,
    base: usize,
    units: &[f64],
    source: &mut Source<'_>,
) -> Result<Pose6> {
    let x = optional_length(invocation, raw, base, units, "X", source)?.unwrap_or(Meters(0.0));
    let y = optional_length(invocation, raw, base + 1, units, "Y", source)?.unwrap_or(Meters(0.0));
    let yaw = optional_f64(invocation, raw, base + 2, 0.0, "Yaw", source)?;
    let pitch = optional_f64(invocation, raw, base + 3, 0.0, "Pitch", source)?;
    let roll = optional_f64(invocation, raw, base + 4, 0.0, "Roll", source)?;
    Ok(Pose6 {
        x,
        y,
        yaw: AngleDegrees(yaw),
        pitch: AngleDegrees(pitch),
        roll: AngleDegrees(roll),
    })
}

fn bool_arg(
    invocation: &Invocation,
    raw: &str,
    index: usize,
    source: &mut Source<'_>,
) -> Result<bool> {
    let value = optional_i64(invocation, raw, index, 0, "boolean flag", source)?;
    match value {
        0 => Ok(false),
        1 => Ok(true),
        _ if !source.strict => {
            source
                .notes
                .push(format!("Station flag {value} treated as false"));
            Ok(false)
        }
        _ => Err(source.error("boolean flag must be 0 or 1")),
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_station(
    short_form: bool,
    invocation: &Invocation,
    raw: &str,
    origin: CommandOrigin,
    track_pos: TrackPos,
    source: &mut Source<'_>,
) -> Result<Station> {
    let name = arg_text(invocation, raw, 0).unwrap_or_default().to_owned();
    let text = |index: usize| -> String {
        invocation
            .arg(raw, index)
            .map(str::trim)
            .unwrap_or("")
            .to_owned()
    };
    if short_form {
        let forced_red = bool_arg(invocation, raw, 3, source)?;
        return Ok(Station {
            origin,
            track_pos,
            name,
            arrival_time: text(1),
            departure_time: text(2),
            pass_alarm: false,
            doors: "B".to_owned(),
            forced_red_signal: forced_red,
            system: text(4),
            arrival_sound: String::new(),
            stop_duration: Some(Seconds(15.0)),
            passenger_ratio: Some(Percent(100.0)),
            departure_sound: text(5),
            timetable_index: None,
        });
    }

    let pass_alarm = bool_arg(invocation, raw, 3, source)?;
    let forced_red_signal = bool_arg(invocation, raw, 5, source)?;
    let mut stop_seconds = match arg_text(invocation, raw, 8) {
        Some(value) => source.number(value, "StopDuration")?,
        None => 15.0,
    };
    if stop_seconds < 0.0 {
        return Err(source.error("StopDuration must be non-negative"));
    }
    if stop_seconds < 5.0 {
        stop_seconds = 5.0;
    }
    let passenger_percent = match arg_text(invocation, raw, 9) {
        Some(value) => source.number(value, "PassengerRatio")?,
        None => 100.0,
    };
    if passenger_percent < 0.0 {
        return Err(source.error("PassengerRatio must be non-negative"));
    }
    let doors = match arg_text(invocation, raw, 4) {
        Some(_) => text(4),
        None => "B".to_owned(),
    };
    let timetable_index = match arg_text(invocation, raw, 11) {
        Some(value) => {
            let parsed = parse_nonnegative(value, "TimetableIndex", source)?;
            Some(
                u32::try_from(parsed)
                    .map_err(|_| source.error("TimetableIndex is out of range"))?,
            )
        }
        None => None,
    };
    Ok(Station {
        origin,
        track_pos,
        name,
        arrival_time: text(1),
        departure_time: text(2),
        pass_alarm,
        doors,
        forced_red_signal,
        system: text(6),
        arrival_sound: text(7),
        stop_duration: Some(Seconds(stop_seconds)),
        passenger_ratio: Some(Percent(passenger_percent)),
        departure_sound: text(10),
        timetable_index,
    })
}

// ---------------------------------------------------------------------------
// Inline preprocessor expansion ($Chr, $Rnd, $Sub)
// ---------------------------------------------------------------------------

fn expand_inline(
    input: &str,
    builder: &mut IndexBuilder,
    path: &Path,
    line: usize,
) -> Result<String> {
    expand_inline_depth(input, builder, path, line, 0)
}

fn expand_inline_depth(
    input: &str,
    builder: &mut IndexBuilder,
    path: &Path,
    line: usize,
    depth: usize,
) -> Result<String> {
    if depth > 16 {
        return Err(CoreError::syntax(
            path,
            line,
            "directive expansion exceeded 16 nested substitutions",
        ));
    }
    let mut out = String::with_capacity(input.len());
    let mut index = 0usize;
    while index < input.len() {
        let rest = &input[index..];
        let Some(relative) = rest.find('$') else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..relative]);
        index += relative;
        if let Some((name, argument, end)) = read_inline_call(input, index) {
            match name.to_ascii_lowercase().as_str() {
                "chr" => {
                    let expanded = expand_inline_depth(argument, builder, path, line, depth + 1)?;
                    let value = expanded.trim().parse::<u32>().map_err(|_| {
                        CoreError::syntax(path, line, "$Chr expects a Unicode scalar integer")
                    })?;
                    let character = char::from_u32(value).ok_or_else(|| {
                        CoreError::syntax(path, line, "$Chr argument is not a Unicode scalar")
                    })?;
                    out.push(character);
                    index = end;
                }
                "rnd" => {
                    let expanded = expand_inline_depth(argument, builder, path, line, depth + 1)?;
                    let parts = expanded.split(';').collect::<Vec<_>>();
                    if parts.len() != 2 {
                        return Err(CoreError::syntax(
                            path,
                            line,
                            "$Rnd expects exactly two bounds",
                        ));
                    }
                    let low = parts[0].trim().parse::<i64>().map_err(|_| {
                        CoreError::syntax(path, line, "$Rnd lower bound is not an integer")
                    })?;
                    let high = parts[1].trim().parse::<i64>().map_err(|_| {
                        CoreError::syntax(path, line, "$Rnd upper bound is not an integer")
                    })?;
                    if high < low {
                        return Err(CoreError::syntax(
                            path,
                            line,
                            "$Rnd upper bound must be >= lower bound",
                        ));
                    }
                    let width = (i128::from(high) - i128::from(low) + 1) as u128;
                    let offset = u128::from(builder.next_random_u64()) % width;
                    let value = i128::from(low) + offset as i128;
                    let value = i64::try_from(value).map_err(|_| {
                        CoreError::syntax(path, line, "$Rnd result is out of range")
                    })?;
                    out.push_str(&value.to_string());
                    index = end;
                }
                "sub" => {
                    let expanded = expand_inline_depth(argument, builder, path, line, depth + 1)?;
                    let key = expanded.trim().parse::<u32>().map_err(|_| {
                        CoreError::syntax(path, line, "$Sub expects a non-negative index")
                    })?;
                    let Some(value) = builder.substitutions.get(&key).cloned() else {
                        return Err(CoreError::syntax(
                            path,
                            line,
                            format!("$Sub({key}) is not defined"),
                        ));
                    };
                    out.push_str(&value);
                    index = end;
                }
                _ => {
                    out.push('$');
                    index += 1;
                }
            }
        } else {
            out.push('$');
            index += 1;
        }
    }
    if out != input && out.contains('$') {
        return expand_inline_depth(&out, builder, path, line, depth + 1);
    }
    Ok(out)
}

fn read_inline_call(input: &str, dollar: usize) -> Option<(&str, &str, usize)> {
    let bytes = input.as_bytes();
    if bytes.get(dollar) != Some(&b'$') {
        return None;
    }
    let mut cursor = dollar + 1;
    let name_start = cursor;
    while cursor < bytes.len() && (bytes[cursor].is_ascii_alphanumeric() || bytes[cursor] == b'_') {
        cursor += 1;
    }
    if cursor == name_start {
        return None;
    }
    let name_end = cursor;
    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    if bytes.get(cursor) != Some(&b'(') {
        return None;
    }
    let open = cursor;
    let mut depth = 0usize;
    while cursor < bytes.len() {
        match bytes[cursor] {
            b'(' => depth = depth.checked_add(1)?,
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some((
                        &input[name_start..name_end],
                        &input[open + 1..cursor],
                        cursor + 1,
                    ));
                }
            }
            _ => {}
        }
        cursor += 1;
    }
    None
}
