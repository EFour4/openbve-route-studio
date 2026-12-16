//! Route-to-scene planning for the 3D viewport.
//!
//! The scene is built synchronously in a few tens of milliseconds from the
//! already-validated `bve-core` index and `f64` spline. It contains:
//!
//! * every placed entity (free objects, wall/dike/form/roof/crack/ground block
//!   structures, rail blocks, beacons, `SigF`, sections, limits, stops,
//!   stations) with its native left-handed `f64` world transform and CST
//!   provenance;
//! * procedural markers and rail fallback ribbons;
//! * asset references and the unique background-load job list;
//! * the full-route Track 0 alignment polyline.
//!
//! Mesh decoding and GPU upload are deliberately not part of this module:
//! assets stream in later, and `refresh_bounds` merges their real bounds once
//! available so culling and picking use exact mesh extents.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context as _, Result};
use bve_core::{
    parse_invocation, CommandOrigin, CstNodeId, DikeCommand, FormCommand, IntegrationOptions,
    Pose6, RailAction, RailCommand, RouteDocument, RouteIndex, SignalIndex, StructureId,
    StructureKind, TrackFollower, TrackPos, TrackSpline, WallAction, WallCommand,
};
use glam::{DMat4, DVec3};

use crate::asset::{AssetKey, AssetLibrary};
use crate::geom::Aabb;
use crate::meshdata::PipelineKey;
use crate::procedural::{
    marker_box, procedural_bounds, ProceduralInstance, ProceduralMeshKind, RAIL_RIBBON_LENGTH,
};

/// Entity identifier: an index into [`RouteScene::entities`].
pub type EntityId = usize;

/// Coarse editor visibility layer for an entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Layer {
    /// Custom rail structures and procedural rail ribbons.
    Rails,
    /// `Track.FreeObj` objects.
    FreeObjects,
    /// Walls, dikes, forms, roofs, cracks and ground tiles.
    Scenery,
    /// Beacons/balises.
    Beacons,
    /// `SigF`, functional signals, sections, limits and stops.
    SignalsSections,
    /// `Track.Sta` markers.
    Stations,
}

impl Layer {
    /// All layers in toolbar order.
    pub const ALL: [Self; 6] = [
        Self::Rails,
        Self::FreeObjects,
        Self::Scenery,
        Self::Beacons,
        Self::SignalsSections,
        Self::Stations,
    ];

    /// Human-readable layer name.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Rails => "Rails",
            Self::FreeObjects => "FreeObjs",
            Self::Scenery => "Walls/Forms",
            Self::Beacons => "Beacons",
            Self::SignalsSections => "Signals/Sections",
            Self::Stations => "Stations",
        }
    }
}

/// Per-layer boolean visibility toggles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerVisibility {
    /// Show custom and fallback rails.
    pub rails: bool,
    /// Show free-placed objects.
    pub free_objects: bool,
    /// Show walls, dikes, forms, roofs, cracks and ground.
    pub scenery: bool,
    /// Show beacon markers and custom beacon structures.
    pub beacons: bool,
    /// Show signals, sections, speed-limit and stop markers.
    pub signals_sections: bool,
    /// Show station markers.
    pub stations: bool,
}

impl Default for LayerVisibility {
    fn default() -> Self {
        Self {
            rails: true,
            free_objects: true,
            scenery: true,
            beacons: true,
            signals_sections: true,
            stations: true,
        }
    }
}

impl LayerVisibility {
    /// Returns whether `layer` is currently visible.
    #[must_use]
    pub const fn is_visible(self, layer: Layer) -> bool {
        match layer {
            Layer::Rails => self.rails,
            Layer::FreeObjects => self.free_objects,
            Layer::Scenery => self.scenery,
            Layer::Beacons => self.beacons,
            Layer::SignalsSections => self.signals_sections,
            Layer::Stations => self.stations,
        }
    }

    /// Mutably borrows the toggle for `layer`.
    pub fn toggle_mut(&mut self, layer: Layer) -> &mut bool {
        match layer {
            Layer::Rails => &mut self.rails,
            Layer::FreeObjects => &mut self.free_objects,
            Layer::Scenery => &mut self.scenery,
            Layer::Beacons => &mut self.beacons,
            Layer::SignalsSections => &mut self.signals_sections,
            Layer::Stations => &mut self.stations,
        }
    }
}

/// Complete runtime visibility settings shared by renderer and picker.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VisibilitySettings {
    /// Layer toggles.
    pub layers: LayerVisibility,
    /// Show the procedural ground grid around the camera.
    pub show_grid: bool,
    /// Always draw procedural rail ribbons in addition to custom rail meshes.
    pub procedural_rails_overlay: bool,
}

/// Semantic category of a scene entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EntityKind {
    /// `Track.FreeObj`.
    FreeObj,
    /// `Track.Wall` / `Track.WallEnd`.
    Wall,
    /// `Track.Dike` / `Track.DikeEnd`.
    Dike,
    /// `Track.Form` platform form.
    Form,
    /// `Track.Form` roof.
    Roof,
    /// Scanned `Track.Crack` gap.
    Crack,
    /// Repeated rail structure block (or procedural ribbon fallback).
    Rail,
    /// `Track.Ground` block tile.
    Ground,
    /// `Track.Beacon`.
    Beacon,
    /// `Track.SigF`.
    SigF,
    /// `Track.Signal` / `Track.Sig` built-in functional signal.
    FunctionalSignal,
    /// `Track.Section` block gate.
    Section,
    /// `Track.Limit` speed limit.
    Limit,
    /// `Track.Stop` stop point.
    Stop,
    /// `Track.Sta` station.
    Station,
}

impl EntityKind {
    /// Short display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::FreeObj => "FreeObj",
            Self::Wall => "Wall",
            Self::Dike => "Dike",
            Self::Form => "Form",
            Self::Roof => "Roof",
            Self::Crack => "Crack",
            Self::Rail => "Rail",
            Self::Ground => "Ground",
            Self::Beacon => "Beacon",
            Self::SigF => "SigF",
            Self::FunctionalSignal => "Signal",
            Self::Section => "Section",
            Self::Limit => "Limit",
            Self::Stop => "Stop",
            Self::Station => "Station",
        }
    }
}

/// Exact CST/source provenance for an inspected item.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Provenance {
    /// Source `.csv` file path as loaded by `bve-core`.
    pub file: PathBuf,
    /// One-based physical line number in `file`.
    pub line: usize,
    /// Raw CST expression text (trimmed of outer whitespace).
    pub raw: String,
    /// Canonical command name (e.g. `Track.FreeObj`).
    pub canonical: String,
}

impl Provenance {
    /// Returns whether this provenance points at a real CST expression.
    #[must_use]
    pub fn is_present(&self) -> bool {
        !self.file.as_os_str().is_empty() && self.line > 0
    }
}

/// Pose values in the authored openBVE units (metres/metres/degrees).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PoseDisplay {
    /// Lateral offset.
    pub x: f64,
    /// Vertical offset.
    pub y: f64,
    /// Yaw in degrees.
    pub yaw: f64,
    /// Pitch in degrees.
    pub pitch: f64,
    /// Roll in degrees.
    pub roll: f64,
}

impl From<Pose6> for PoseDisplay {
    fn from(pose: Pose6) -> Self {
        Self {
            x: pose.x.0,
            y: pose.y.0,
            yaw: pose.yaw.0,
            pitch: pose.pitch.0,
            roll: pose.roll.0,
        }
    }
}

/// Resolved asset information shown by the inspector.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetRef {
    /// Path as declared in the route.
    pub declared: String,
    /// Resolved filesystem path, even when it does not exist.
    pub resolved: Option<PathBuf>,
    /// Canonical streaming key when the file exists.
    pub key: Option<AssetKey>,
    /// Whether the resolved file exists on disk.
    pub exists: bool,
    /// Asset table name (`Rail`, `FreeObj`, `Signal`, ...).
    pub table: Option<String>,
    /// Index within that table.
    pub index: Option<i32>,
}

impl AssetRef {
    /// Best display path: resolved if available, otherwise declared.
    #[must_use]
    pub fn display_path(&self) -> String {
        match &self.resolved {
            Some(path) => path.display().to_string(),
            None => {
                if self.declared.is_empty() {
                    "(not declared)".to_owned()
                } else {
                    self.declared.clone()
                }
            }
        }
    }
}

/// Beacon domain data displayed in the read-only inspector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BeaconInfo {
    /// Plugin-defined type.
    pub beacon_type: i32,
    /// Authored structure index (`-1` means procedural only).
    pub structure: i32,
    /// Authored section offset.
    pub section_offset: i32,
    /// Parse-time section anchor.
    pub section_anchor: usize,
    /// Resolved target section for non-negative offsets.
    pub resolved_section: Option<usize>,
    /// `-1` ("next red") or positive-offset linked boundary for editor leaders.
    pub linked_section: Option<usize>,
    /// Payload as decimal.
    pub payload: i32,
    /// Payload as unsigned 32-bit lowercase hex with `0x` prefix.
    pub payload_hex: String,
}

/// Section domain data displayed in the inspector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SectionInfo {
    /// Zero-based block-section index.
    pub block_index: usize,
    /// Authored aspect values.
    pub aspects: Vec<u32>,
    /// Whether this boundary was explicit or created by a functional signal.
    pub source: String,
}

/// Station domain data displayed in the inspector.
#[derive(Clone, Debug, PartialEq)]
pub struct StationInfo {
    /// Display name.
    pub name: String,
    /// Arrival time token.
    pub arrival_time: String,
    /// Departure time token.
    pub departure_time: String,
    /// Authored doors token.
    pub doors: String,
    /// Authored safety-system token.
    pub system: String,
    /// Authored stop duration in seconds, if any.
    pub stop_duration: Option<f64>,
}

/// A pickable, inspectable scene entity.
#[derive(Clone, Debug)]
pub struct Entity {
    /// Index in [`RouteScene::entities`].
    pub id: EntityId,
    /// Semantic kind.
    pub kind: EntityKind,
    /// Visibility layer.
    pub layer: Layer,
    /// Short label for the outliner and selection overlay.
    pub label: String,
    /// Effective track position of this placed entity (block start for block
    /// structures, authored position otherwise) in metres.
    pub track_pos: f64,
    /// Authored command track position in metres.
    pub source_track_pos: f64,
    /// Rail index the entity is attached to (0 when not rail-specific).
    pub rail: u8,
    /// Authored pose relative to the rail, when applicable.
    pub pose: Option<PoseDisplay>,
    /// CST provenance of the command that created/configured this entity.
    pub provenance: Arc<Provenance>,
    /// Asset reference and resolution state, when the entity has an asset.
    pub asset: Option<Arc<AssetRef>>,
    /// World-space bounds refreshed from the loaded asset mesh; initially the
    /// fallback marker bounds.
    pub bounds: Aabb,
    /// Bounds before loaded asset extents are merged in.
    pub fallback_bounds: Aabb,
    /// Always-visible or fallback procedural geometry attached to this entity.
    pub procedural: Vec<ProceduralInstance>,
    /// Beacon domain data.
    pub beacon: Option<BeaconInfo>,
    /// Section domain data.
    pub section: Option<SectionInfo>,
    /// Station domain data.
    pub station: Option<StationInfo>,
    /// Extra key/value inspector rows (e.g. signal index, payload, tolerances).
    pub details: Vec<(String, String)>,
}

/// One placement of an asset mesh at a native left-handed world transform.
#[derive(Clone, Debug)]
pub struct Placement {
    /// Owning entity.
    pub entity: EntityId,
    /// Canonical asset path key.
    pub asset: AssetKey,
    /// Native left-handed world transform of the asset root.
    pub world: DMat4,
    /// Visibility layer inherited from the entity.
    pub layer: Layer,
}

/// Entry in the top-toolbar station jump dropdown.
#[derive(Clone, Debug, PartialEq)]
pub struct StationJump {
    /// Station entity, used for selection/highlighting.
    pub entity: EntityId,
    /// Station display name.
    pub name: String,
    /// Station start track position in metres.
    pub track_pos: f64,
}

/// Aggregate scene counts reported by the UI and headless checks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SceneCounts {
    /// Total entities.
    pub entities: usize,
    /// Total asset placements.
    pub placements: usize,
    /// Unique asset streaming jobs.
    pub unique_assets: usize,
    /// Procedural instances (markers + fallback ribbons).
    pub procedural_instances: usize,
    /// Rail block entities.
    pub rails: usize,
    /// Wall block entities.
    pub walls: usize,
    /// Dike block entities.
    pub dikes: usize,
    /// Form block entities.
    pub forms: usize,
    /// Roof block entities.
    pub roofs: usize,
    /// Crack block entities.
    pub cracks: usize,
    /// Ground block entities.
    pub grounds: usize,
    /// Free objects.
    pub free_objects: usize,
    /// Beacon entities.
    pub beacons: usize,
    /// Custom signal entities.
    pub sigfs: usize,
    /// Functional signal entities.
    pub functional_signals: usize,
    /// Section gate entities.
    pub sections: usize,
    /// Speed limit markers.
    pub limits: usize,
    /// Stop markers.
    pub stops: usize,
    /// Station markers.
    pub stations: usize,
}

/// Fully planned route scene, ready for parallel asset streaming and rendering.
#[derive(Clone, Debug)]
pub struct RouteScene {
    /// Root route file path.
    pub route_path: PathBuf,
    /// Detected root route encoding label.
    pub root_encoding: String,
    /// Loaded CST file count.
    pub source_files: usize,
    /// Track extent in metres.
    pub extent: f64,
    /// Track block length in metres.
    pub block_length: f64,
    /// Integrated `f64` Track 0 spline with secondary rails.
    pub spline: TrackSpline,
    /// Every placed/pickable entity.
    pub entities: Vec<Entity>,
    /// Asset placements referencing entries in [`AssetLibrary`].
    pub placements: Vec<Placement>,
    /// Unique asset keys to load, in deterministic order.
    pub asset_keys: Vec<AssetKey>,
    /// Full-route Track 0 alignment polyline (raw world positions).
    pub track_polyline: Vec<DVec3>,
    /// Station jump list in route order.
    pub station_jumps: Vec<StationJump>,
    /// Non-fatal scene-building notes.
    pub warnings: Vec<String>,
    /// Aggregate counts.
    pub counts: SceneCounts,
    /// Time spent planning the scene, in milliseconds.
    pub build_ms: f64,
}

impl RouteScene {
    /// Builds a complete scene from a loaded route document.
    ///
    /// Only route parsing and CPU scene planning happen here; assets are not
    /// touched, so the first frame can be presented within the startup budget.
    pub fn build(document: &RouteDocument) -> Result<Self> {
        let started = Instant::now();
        let index = document.index();
        let extent = index.extent().0;
        let spline = index
            .integrate(IntegrationOptions::to(index.extent()))
            .context("failed to integrate route spline for the viewport")?;
        let block_length =
            if index.options.block_length.0.is_finite() && index.options.block_length.0 > 0.0 {
                index.options.block_length.0
            } else {
                25.0
            };
        let max_block = if extent > 0.0 {
            ((extent / block_length) + 0.001).floor().max(0.0) as usize
        } else {
            0
        };
        let route_path = document
            .file(document.root_id())
            .map(|file| file.path().to_path_buf())
            .unwrap_or_default();
        let root_encoding = document
            .file(document.root_id())
            .map(|file| file.encoding().to_string())
            .unwrap_or_else(|| "UTF-8".to_owned());
        let provenance = build_provenance_index(document);

        let mut builder = SceneBuilder {
            document,
            index,
            spline: &spline,
            extent,
            block_length,
            max_block,
            entities: Vec::new(),
            placements: Vec::new(),
            asset_keys: BTreeSet::new(),
            station_jumps: Vec::new(),
            warnings: Vec::new(),
            fallback_rail_frames: 0,
            missing_assets: 0,
            provenance,
            asset_cache: HashMap::new(),
            signal_cache: HashMap::new(),
            frame_cache: HashMap::new(),
            fallback_cache: HashMap::new(),
            provenance_cache: HashMap::new(),
        };
        builder.build_rails();
        builder.build_walls();
        builder.build_dikes();
        builder.build_forms();
        builder.build_auxiliary(); // scanned Track.Ground + Track.Crack
        builder.build_free_objects();
        builder.build_beacons();
        builder.build_signals();
        builder.build_sections();
        builder.build_limits_and_stops();
        builder.build_stations();
        if builder.fallback_rail_frames > 0 {
            builder.warnings.push(format!(
                "{} objects referenced an inactive rail; placed at Track 0 as fallback",
                builder.fallback_rail_frames
            ));
        }
        if builder.missing_assets > 0 {
            builder.warnings.push(format!(
                "{} block-structure placements skipped because their asset was not declared/resolved",
                builder.missing_assets
            ));
        }

        let SceneBuilder {
            entities,
            placements,
            asset_keys: asset_key_set,
            warnings,
            ..
        } = builder;
        let asset_keys: Vec<AssetKey> = asset_key_set.into_iter().collect();
        let station_jumps: Vec<StationJump> = entities
            .iter()
            .filter(|entity| entity.kind == EntityKind::Station)
            .filter_map(|entity| {
                entity.station.as_ref().map(|station| StationJump {
                    entity: entity.id,
                    name: station.name.clone(),
                    track_pos: entity.track_pos,
                })
            })
            .collect();
        let counts = compute_counts(&entities, placements.len(), asset_keys.len());
        let track_polyline = spline
            .samples()
            .iter()
            .map(|sample| sample.world_position)
            .collect();
        let build_ms = started.elapsed().as_secs_f64() * 1000.0;

        let mut scene = Self {
            route_path,
            root_encoding,
            source_files: document.files().count(),
            extent,
            block_length,
            spline,
            entities,
            placements,
            asset_keys,
            track_polyline,
            station_jumps,
            warnings,
            counts,
            build_ms,
        };
        scene.refresh_bounds(&AssetLibrary::new());
        Ok(scene)
    }

    /// Returns the initial track position for the Track-Follow camera: slightly
    /// before the first station when one exists, otherwise the route start.
    #[must_use]
    pub fn initial_track_pos(&self) -> f64 {
        self.station_jumps
            .first()
            .map(|station| (station.track_pos - 110.0).clamp(0.0, self.extent))
            .unwrap_or(0.0)
    }

    /// Looks up an entity by identifier.
    #[must_use]
    pub fn entity(&self, id: EntityId) -> Option<&Entity> {
        self.entities.get(id)
    }

    /// Merges loaded asset mesh bounds into entity AABBs for culling/picking.
    pub fn refresh_bounds(&mut self, library: &AssetLibrary) {
        let mut bounds: Vec<Aabb> = self
            .entities
            .iter()
            .map(|entity| entity.fallback_bounds)
            .collect();
        for placement in &self.placements {
            let Some(asset) = library.get(&placement.asset) else {
                continue;
            };
            let mut bounds_here = Aabb::empty();
            for part in &asset.parts {
                bounds_here = bounds_here.union(part.bounds.transformed(placement.world));
            }
            if let Some(slot) = bounds.get_mut(placement.entity) {
                *slot = slot.union(bounds_here);
            }
        }
        for (entity, bounds) in self.entities.iter_mut().zip(bounds) {
            entity.bounds = bounds;
        }
    }

    /// Returns entities of a given kind in scene order.
    pub fn entities_of_kind(&self, kind: EntityKind) -> impl Iterator<Item = &Entity> {
        self.entities
            .iter()
            .filter(move |entity| entity.kind == kind)
    }

    /// Returns station jump entries matching a name (case-insensitive).
    #[must_use]
    pub fn find_station(&self, name: &str) -> Option<&StationJump> {
        let wanted = name.trim();
        self.station_jumps.iter().find(|station| {
            station.name.eq_ignore_ascii_case(wanted)
                || format!("{} @ {:.0} m", station.name, station.track_pos)
                    .eq_ignore_ascii_case(wanted)
        })
    }
}

fn compute_counts(entities: &[Entity], placements: usize, unique_assets: usize) -> SceneCounts {
    let mut counts = SceneCounts {
        entities: entities.len(),
        placements,
        unique_assets,
        ..SceneCounts::default()
    };
    for entity in entities {
        counts.procedural_instances += entity.procedural.len();
        match entity.kind {
            EntityKind::FreeObj => counts.free_objects += 1,
            EntityKind::Wall => counts.walls += 1,
            EntityKind::Dike => counts.dikes += 1,
            EntityKind::Form => counts.forms += 1,
            EntityKind::Roof => counts.roofs += 1,
            EntityKind::Crack => counts.cracks += 1,
            EntityKind::Rail => counts.rails += 1,
            EntityKind::Ground => counts.grounds += 1,
            EntityKind::Beacon => counts.beacons += 1,
            EntityKind::SigF => counts.sigfs += 1,
            EntityKind::FunctionalSignal => counts.functional_signals += 1,
            EntityKind::Section => counts.sections += 1,
            EntityKind::Limit => counts.limits += 1,
            EntityKind::Stop => counts.stops += 1,
            EntityKind::Station => counts.stations += 1,
        }
    }
    counts
}

#[derive(Clone)]
struct ProvenanceBase {
    file: PathBuf,
    line: usize,
    raw: String,
}

/// Resolved `Structure.*` or `Signal` entry plus canonical key.
#[derive(Clone)]
struct ResolvedAsset {
    reference: Arc<AssetRef>,
    key: Option<AssetKey>,
    declaration: Option<Arc<Provenance>>,
}

/// Wall or dike state for one rail and one side.
#[derive(Clone)]
struct SideState {
    structure: i32,
    provenance: Arc<Provenance>,
    command_pos: f64,
}

/// Left/right wall/dike slots attached to one rail.
#[derive(Clone, Default)]
struct SideSlots {
    left: Option<SideState>,
    right: Option<SideState>,
}

/// Active `Track.Form` state for a rail pair.
#[derive(Clone)]
struct FormState {
    roof: i32,
    form: i32,
    provenance: Arc<Provenance>,
    command_pos: f64,
}

/// Active rail type state at a block boundary.
#[derive(Clone)]
struct RailState {
    rail_type: i32,
    provenance: Option<Arc<Provenance>>,
    command_pos: f64,
}

/// Scanned stateful `.ground` command.
struct AuxGround {
    block: usize,
    command_pos: f64,
    structure: i32,
    provenance: Arc<Provenance>,
}

/// Scanned stateful `Track.Crack` command.
#[derive(Clone)]
struct AuxCrack {
    block: usize,
    command_pos: f64,
    rail1: u8,
    rail2: u8,
    structure: i32,
    provenance: Arc<Provenance>,
}

struct SceneBuilder<'a> {
    document: &'a RouteDocument,
    index: &'a RouteIndex,
    spline: &'a TrackSpline,
    extent: f64,
    block_length: f64,
    max_block: usize,
    entities: Vec<Entity>,
    placements: Vec<Placement>,
    asset_keys: BTreeSet<AssetKey>,
    station_jumps: Vec<StationJump>,
    warnings: Vec<String>,
    fallback_rail_frames: usize,
    missing_assets: usize,
    provenance: HashMap<CstNodeId, ProvenanceBase>,
    asset_cache: HashMap<(StructureKind, i32), ResolvedAsset>,
    signal_cache: HashMap<SignalIndex, ResolvedAsset>,
    frame_cache: HashMap<(u8, u64), DMat4>,
    fallback_cache: HashMap<(u8, u64), DMat4>,
    provenance_cache: HashMap<(CstNodeId, String), Arc<Provenance>>,
}

struct EntitySpec {
    kind: EntityKind,
    layer: Layer,
    label: String,
    track_pos: f64,
    source_track_pos: f64,
    rail: u8,
    pose: Option<PoseDisplay>,
    provenance: Arc<Provenance>,
    asset: Option<Arc<AssetRef>>,
    beacon: Option<BeaconInfo>,
    section: Option<SectionInfo>,
    station: Option<StationInfo>,
    details: Vec<(String, String)>,
    anchor_world: DVec3,
    procedural: Vec<ProceduralInstance>,
    asset_placement: Option<(AssetKey, DMat4)>,
}

impl<'a> SceneBuilder<'a> {
    fn spawn(&mut self, spec: EntitySpec) -> EntityId {
        let id = self.entities.len();
        let mut fallback = Aabb::from_center_half(spec.anchor_world, DVec3::splat(0.5));
        for instance in &spec.procedural {
            let local = procedural_bounds(instance.mesh);
            fallback = fallback.union(local.transformed(instance.world));
        }
        if let Some((key, world)) = &spec.asset_placement {
            self.placements.push(Placement {
                entity: id,
                asset: key.clone(),
                world: *world,
                layer: spec.layer,
            });
            self.asset_keys.insert(key.clone());
        }
        self.entities.push(Entity {
            id,
            kind: spec.kind,
            layer: spec.layer,
            label: spec.label,
            track_pos: spec.track_pos,
            source_track_pos: spec.source_track_pos,
            rail: spec.rail,
            pose: spec.pose,
            provenance: spec.provenance,
            asset: spec.asset,
            bounds: fallback,
            fallback_bounds: fallback,
            procedural: spec.procedural,
            beacon: spec.beacon,
            section: spec.section,
            station: spec.station,
            details: spec.details,
        });
        id
    }

    fn block_start(&self, block: usize) -> f64 {
        block as f64 * self.block_length
    }

    fn has_length(&self, block_start: f64) -> bool {
        self.extent > 0.0 && block_start < self.extent - 1.0e-6
    }

    fn snapped_block(&self, track_pos: f64) -> usize {
        ((track_pos / self.block_length) + 0.001).floor().max(0.0) as usize
    }

    fn structure_asset(&mut self, table: StructureKind, index: i32) -> ResolvedAsset {
        if let Some(cached) = self.asset_cache.get(&(table, index)) {
            return cached.clone();
        }
        let entry = self.index.assets.structure(table, StructureId(index));
        let declared_table = format!("Structure.{}", table.command_suffix());
        let resolved = match entry {
            Some(entry) => {
                let key = entry.exists.then(|| AssetKey::new(&entry.resolved_path));
                let reference = Arc::new(AssetRef {
                    declared: entry.declared_path.clone(),
                    resolved: Some(PathBuf::from(&entry.resolved_path)),
                    key: key.clone(),
                    exists: entry.exists,
                    table: Some(table.command_suffix().to_owned()),
                    index: Some(index),
                });
                let declaration =
                    Some(self.provenance_for(entry.origin, &format!("{declared_table}({index})")));
                ResolvedAsset {
                    reference,
                    key,
                    declaration,
                }
            }
            None => ResolvedAsset {
                reference: Arc::new(AssetRef {
                    declared: String::new(),
                    resolved: None,
                    key: None,
                    exists: false,
                    table: Some(table.command_suffix().to_owned()),
                    index: Some(index),
                }),
                key: None,
                declaration: None,
            },
        };
        self.asset_cache.insert((table, index), resolved.clone());
        resolved
    }

    fn signal_asset(&mut self, signal: SignalIndex) -> ResolvedAsset {
        if let Some(cached) = self.signal_cache.get(&signal) {
            return cached.clone();
        }
        let entry = self.index.assets.signal(signal);
        let resolved = match entry {
            Some(entry) => {
                let key = entry.exists.then(|| AssetKey::new(&entry.resolved_path));
                let reference = Arc::new(AssetRef {
                    declared: entry.declared_path.clone(),
                    resolved: Some(PathBuf::from(&entry.resolved_path)),
                    key: key.clone(),
                    exists: entry.exists,
                    table: Some("Signal".to_owned()),
                    index: Some(i32::try_from(signal.0).unwrap_or(i32::MAX)),
                });
                let declaration =
                    Some(self.provenance_for(entry.origin, &format!("Signal({})", signal.0)));
                ResolvedAsset {
                    reference,
                    key,
                    declaration,
                }
            }
            None => ResolvedAsset {
                reference: Arc::new(AssetRef {
                    declared: String::new(),
                    resolved: None,
                    key: None,
                    exists: false,
                    table: Some("Signal".to_owned()),
                    index: Some(i32::try_from(signal.0).unwrap_or(i32::MAX)),
                }),
                key: None,
                declaration: None,
            },
        };
        self.signal_cache.insert(signal, resolved.clone());
        resolved
    }

    fn provenance_for(&mut self, origin: CommandOrigin, canonical: &str) -> Arc<Provenance> {
        let key = (origin.node, canonical.to_owned());
        if let Some(cached) = self.provenance_cache.get(&key) {
            return Arc::clone(cached);
        }
        let value = if let Some(base) = self.provenance.get(&origin.node) {
            Provenance {
                file: base.file.clone(),
                line: base.line,
                raw: base.raw.clone(),
                canonical: key.1.clone(),
            }
        } else {
            Provenance {
                canonical: key.1.clone(),
                ..Provenance::default()
            }
        };
        let value = Arc::new(value);
        self.provenance_cache.insert(key, Arc::clone(&value));
        value
    }

    fn command_provenance(&mut self, origin: CommandOrigin, canonical: &str) -> Arc<Provenance> {
        self.provenance_for(origin, canonical)
    }

    fn rail_frame(&mut self, rail: u8, track_pos: f64) -> Option<DMat4> {
        let key = (rail, track_pos.to_bits());
        if let Some(frame) = self.frame_cache.get(&key) {
            return Some(*frame);
        }
        let frame = if rail == 0 {
            self.spline
                .follow(TrackPos(track_pos))
                .map(|follower| frame_matrix(&follower))
        } else {
            self.spline
                .secondary_rail_at(bve_core::RailIndex(rail), TrackPos(track_pos))
                .map(|rail_follower| {
                    frame_matrix_at(&rail_follower.primary, rail_follower.world_position)
                })
        };
        if let Some(frame) = frame {
            self.frame_cache.insert(key, frame);
        }
        frame
    }

    fn rail_frame_or_primary(&mut self, rail: u8, track_pos: f64) -> Option<DMat4> {
        if let Some(frame) = self.rail_frame(rail, track_pos) {
            return Some(frame);
        }
        let key = (rail, track_pos.to_bits());
        if let Some(frame) = self.fallback_cache.get(&key) {
            return Some(*frame);
        }
        let follower = self.spline.follow(TrackPos(track_pos))?;
        self.fallback_rail_frames += 1;
        let frame = frame_matrix(&follower);
        self.fallback_cache.insert(key, frame);
        Some(frame)
    }

    fn primary_frame(&mut self, track_pos: f64) -> Option<DMat4> {
        self.rail_frame(0, track_pos)
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_asset_entity(
        &mut self,
        kind: EntityKind,
        layer: Layer,
        label: String,
        track_pos: f64,
        source_track_pos: f64,
        rail: u8,
        pose: Option<PoseDisplay>,
        provenance: Arc<Provenance>,
        resolved: ResolvedAsset,
        world: DMat4,
        procedural: Vec<ProceduralInstance>,
        details: Vec<(String, String)>,
        beacon: Option<BeaconInfo>,
        section: Option<SectionInfo>,
        station: Option<StationInfo>,
    ) -> Option<EntityId> {
        let key = resolved.key.clone();
        let asset = Some(Arc::clone(&resolved.reference));
        let anchor = world.transform_point3(DVec3::ZERO);
        let placement = key.map(|key| (key, world));
        Some(self.spawn(EntitySpec {
            kind,
            layer,
            label,
            track_pos,
            source_track_pos,
            rail,
            pose,
            provenance,
            asset,
            beacon,
            section,
            station,
            details,
            anchor_world: anchor,
            procedural,
            asset_placement: placement,
        }))
    }

    fn build_rails(&mut self) {
        let commands = self.index.rails.clone();
        let mut by_block: BTreeMap<usize, Vec<RailCommand>> = BTreeMap::new();
        for command in commands {
            by_block
                .entry(self.snapped_block(command.track_pos.0))
                .or_default()
                .push(command);
        }
        let mut active: BTreeMap<u8, RailState> = BTreeMap::new();
        active.insert(
            0,
            RailState {
                rail_type: 0,
                provenance: None,
                command_pos: 0.0,
            },
        );
        for block in 0..=self.max_block {
            if let Some(commands) = by_block.get(&block) {
                for command in commands {
                    let provenance =
                        self.command_provenance(command.origin, command.kind_provenance_name());
                    match command.action {
                        RailAction::Start | RailAction::Update => {
                            active.insert(
                                command.rail.0,
                                RailState {
                                    rail_type: command.rail_type.0,
                                    provenance: Some(provenance),
                                    command_pos: command.track_pos.0,
                                },
                            );
                        }
                        RailAction::TypeChange => {
                            if let Some(state) = active.get_mut(&command.rail.0) {
                                state.rail_type = command.rail_type.0;
                                state.provenance = Some(provenance);
                                state.command_pos = command.track_pos.0;
                            }
                        }
                        RailAction::End => {
                            if command.rail.0 != 0 {
                                active.remove(&command.rail.0);
                            }
                        }
                    }
                }
            }
            let block_start = self.block_start(block);
            if !self.has_length(block_start) {
                continue;
            }
            let active_snapshot: Vec<(u8, RailState)> = active
                .iter()
                .map(|(rail, state)| (*rail, state.clone()))
                .collect();
            for (rail, state) in active_snapshot {
                let Some(world) = self.rail_frame_or_primary(rail, block_start) else {
                    continue;
                };
                let resolved = self.structure_asset(StructureKind::Rail, state.rail_type);
                let provenance = state
                    .provenance
                    .clone()
                    .or_else(|| resolved.declaration.clone())
                    .unwrap_or_default();
                let ribbon_world = world
                    * DMat4::from_scale(DVec3::new(
                        1.0,
                        1.0,
                        self.block_length / RAIL_RIBBON_LENGTH,
                    ));
                let ribbon = ProceduralInstance::rail_ribbon(ribbon_world, [0.68, 0.72, 0.78, 1.0]);
                let label = format!(
                    "Rail {rail} · {} · block {block}",
                    if resolved.reference.exists {
                        resolved
                            .reference
                            .resolved
                            .as_ref()
                            .and_then(|path| path.file_name())
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_else(|| format!("type {}", state.rail_type))
                    } else {
                        "procedural".to_owned()
                    }
                );
                let mut details = vec![
                    ("RailIndex".to_owned(), rail.to_string()),
                    ("Rail structure".to_owned(), state.rail_type.to_string()),
                    ("Block".to_owned(), block.to_string()),
                    ("Block start".to_owned(), format!("{block_start:.2} m")),
                ];
                details.push((
                    "Procedural fallback".to_owned(),
                    "shown when no custom mesh or overlay is enabled".to_owned(),
                ));
                self.spawn_asset_entity(
                    EntityKind::Rail,
                    Layer::Rails,
                    label,
                    block_start,
                    state.command_pos,
                    rail,
                    None,
                    provenance,
                    resolved,
                    world,
                    vec![ribbon],
                    details,
                    None,
                    None,
                    None,
                );
            }
        }
    }

    fn build_walls(&mut self) {
        let commands = self.index.walls.clone();
        let mut by_block: BTreeMap<usize, Vec<WallCommand>> = BTreeMap::new();
        for command in commands {
            by_block
                .entry(self.snapped_block(command.track_pos.0))
                .or_default()
                .push(command);
        }
        let mut active: BTreeMap<u8, SideSlots> = BTreeMap::new();
        for block in 0..=self.max_block {
            if let Some(commands) = by_block.get(&block) {
                for command in commands {
                    let provenance =
                        self.command_provenance(command.origin, wall_command_name(command));
                    let slot = active.entry(command.rail.0).or_default();
                    match command.action {
                        WallAction::Set {
                            direction,
                            structure,
                        } => {
                            let state = SideState {
                                structure: structure.0,
                                provenance,
                                command_pos: command.track_pos.0,
                            };
                            if direction <= 0 {
                                slot.left = Some(state.clone());
                            }
                            if direction >= 0 {
                                slot.right = Some(state);
                            }
                        }
                        WallAction::End => {
                            slot.left = None;
                            slot.right = None;
                        }
                    }
                }
            }
            let block_start = self.block_start(block);
            if !self.has_length(block_start) {
                continue;
            }
            let snapshot: Vec<(u8, SideSlots)> = active
                .iter()
                .filter(|(_, slots)| slots.left.is_some() || slots.right.is_some())
                .map(|(rail, slots)| (*rail, slots.clone()))
                .collect();
            for (rail, slots) in snapshot {
                let Some(world) = self.rail_frame_or_primary(rail, block_start) else {
                    continue;
                };
                if let Some(state) = slots.left {
                    self.emit_wall_side(
                        EntityKind::Wall,
                        StructureKind::WallL,
                        "WallL",
                        rail,
                        &state,
                        block,
                        block_start,
                        world,
                    );
                }
                if let Some(state) = slots.right {
                    self.emit_wall_side(
                        EntityKind::Wall,
                        StructureKind::WallR,
                        "WallR",
                        rail,
                        &state,
                        block,
                        block_start,
                        world,
                    );
                }
            }
        }
    }

    fn build_dikes(&mut self) {
        let commands = self.index.dikes.clone();
        let mut by_block: BTreeMap<usize, Vec<DikeCommand>> = BTreeMap::new();
        for command in commands {
            by_block
                .entry(self.snapped_block(command.track_pos.0))
                .or_default()
                .push(command);
        }
        let mut active: BTreeMap<u8, SideSlots> = BTreeMap::new();
        for block in 0..=self.max_block {
            if let Some(commands) = by_block.get(&block) {
                for command in commands {
                    let provenance =
                        self.command_provenance(command.origin, dike_command_name(command));
                    let slot = active.entry(command.rail.0).or_default();
                    match command.action {
                        WallAction::Set {
                            direction,
                            structure,
                        } => {
                            let state = SideState {
                                structure: structure.0,
                                provenance,
                                command_pos: command.track_pos.0,
                            };
                            if direction <= 0 {
                                slot.left = Some(state.clone());
                            }
                            if direction >= 0 {
                                slot.right = Some(state);
                            }
                        }
                        WallAction::End => {
                            slot.left = None;
                            slot.right = None;
                        }
                    }
                }
            }
            let block_start = self.block_start(block);
            if !self.has_length(block_start) {
                continue;
            }
            let snapshot: Vec<(u8, SideSlots)> = active
                .iter()
                .filter(|(_, slots)| slots.left.is_some() || slots.right.is_some())
                .map(|(rail, slots)| (*rail, slots.clone()))
                .collect();
            for (rail, slots) in snapshot {
                let Some(world) = self.rail_frame_or_primary(rail, block_start) else {
                    continue;
                };
                if let Some(state) = slots.left {
                    self.emit_wall_side(
                        EntityKind::Dike,
                        StructureKind::DikeL,
                        "DikeL",
                        rail,
                        &state,
                        block,
                        block_start,
                        world,
                    );
                }
                if let Some(state) = slots.right {
                    self.emit_wall_side(
                        EntityKind::Dike,
                        StructureKind::DikeR,
                        "DikeR",
                        rail,
                        &state,
                        block,
                        block_start,
                        world,
                    );
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_wall_side(
        &mut self,
        kind: EntityKind,
        table: StructureKind,
        table_label: &str,
        rail: u8,
        state: &SideState,
        block: usize,
        block_start: f64,
        world: DMat4,
    ) {
        let resolved = self.structure_asset(table, state.structure);
        if resolved.key.is_none() {
            self.missing_assets += 1;
        }
        let label = format!(
            "{table_label} {} · rail {rail} · block {block}",
            state.structure
        );
        self.spawn_asset_entity(
            kind,
            Layer::Scenery,
            label,
            block_start,
            state.command_pos,
            rail,
            None,
            state.provenance.clone(),
            resolved,
            world,
            Vec::new(),
            Vec::new(),
            None,
            None,
            None,
        );
    }

    fn build_forms(&mut self) {
        let commands = self.index.forms.clone();
        let mut by_block: BTreeMap<usize, Vec<FormCommand>> = BTreeMap::new();
        for command in commands {
            by_block
                .entry(self.snapped_block(command.track_pos.0))
                .or_default()
                .push(command);
        }
        let mut active: BTreeMap<(u8, u8), FormState> = BTreeMap::new();
        for block in 0..=self.max_block {
            if let Some(commands) = by_block.get(&block) {
                for command in commands {
                    let provenance = self.command_provenance(command.origin, "Track.Form");
                    active.insert(
                        (command.rail1.0, command.rail2.0),
                        FormState {
                            roof: command.roof_structure.0,
                            form: command.form_structure.0,
                            provenance,
                            command_pos: command.track_pos.0,
                        },
                    );
                }
            }
            let block_start = self.block_start(block);
            if !self.has_length(block_start) {
                continue;
            }
            let snapshot: Vec<((u8, u8), FormState)> = active
                .iter()
                .map(|(key, state)| (*key, state.clone()))
                .collect();
            for ((rail1, rail2), state) in snapshot {
                let Some(world1) = self.rail_frame(rail1, block_start) else {
                    continue;
                };
                let Some(offset1) = self
                    .spline
                    .secondary_rail_at(bve_core::RailIndex(rail1), TrackPos(block_start))
                else {
                    continue;
                };
                let Some(offset2) = self
                    .spline
                    .secondary_rail_at(bve_core::RailIndex(rail2), TrackPos(block_start))
                else {
                    continue;
                };
                // Track.Form documentation: if Rail1 is left of Rail2, the L
                // variants are used; otherwise the R variants. Rigid placement
                // at Rail1 is a documented M3 approximation of the deformable
                // platform/roof mesh; no validated route in the real-content
                // corpus uses Track.Form.
                let left_side = offset1.offset.x.0 <= offset2.offset.x.0;
                let (form_kind, form_fallback, roof_kind, roof_fallback) = if left_side {
                    (
                        StructureKind::FormL,
                        StructureKind::FormCL,
                        StructureKind::RoofL,
                        StructureKind::RoofCL,
                    )
                } else {
                    (
                        StructureKind::FormR,
                        StructureKind::FormCR,
                        StructureKind::RoofR,
                        StructureKind::RoofCR,
                    )
                };
                if state.form >= 0 {
                    let resolved = self.structure_asset(form_kind, state.form);
                    let (resolved, table_label) = if resolved.key.is_some() {
                        (resolved, format!("{form_kind:?}"))
                    } else {
                        (
                            self.structure_asset(form_fallback, state.form),
                            format!("{form_fallback:?}"),
                        )
                    };
                    if resolved.key.is_none() {
                        self.missing_assets += 1;
                    }
                    let label = format!(
                        "{table_label} {} · rails {rail1}/{rail2} · block {block}",
                        state.form
                    );
                    let details = vec![
                        ("Form rail 1".to_owned(), rail1.to_string()),
                        ("Form rail 2".to_owned(), rail2.to_string()),
                        ("Roof structure".to_owned(), state.roof.to_string()),
                        ("Form structure".to_owned(), state.form.to_string()),
                        (
                            "Placement".to_owned(),
                            "rigid at rail 1 (M3 approximation)".to_owned(),
                        ),
                    ];
                    self.spawn_asset_entity(
                        EntityKind::Form,
                        Layer::Scenery,
                        label,
                        block_start,
                        state.command_pos,
                        rail1,
                        None,
                        state.provenance.clone(),
                        resolved,
                        world1,
                        Vec::new(),
                        details,
                        None,
                        None,
                        None,
                    );
                }
                if state.roof >= 0 {
                    let resolved = self.structure_asset(roof_kind, state.roof);
                    let (resolved, table_label) = if resolved.key.is_some() {
                        (resolved, format!("{roof_kind:?}"))
                    } else {
                        (
                            self.structure_asset(roof_fallback, state.roof),
                            format!("{roof_fallback:?}"),
                        )
                    };
                    if resolved.key.is_none() {
                        self.missing_assets += 1;
                    }
                    let label = format!(
                        "{table_label} {} · rails {rail1}/{rail2} · block {block}",
                        state.roof
                    );
                    let details = vec![
                        ("Form rail 1".to_owned(), rail1.to_string()),
                        ("Form rail 2".to_owned(), rail2.to_string()),
                        ("Roof structure".to_owned(), state.roof.to_string()),
                        ("Form structure".to_owned(), state.form.to_string()),
                        (
                            "Placement".to_owned(),
                            "rigid at rail 1 (M3 approximation)".to_owned(),
                        ),
                    ];
                    self.spawn_asset_entity(
                        EntityKind::Roof,
                        Layer::Scenery,
                        label,
                        block_start,
                        state.command_pos,
                        rail1,
                        None,
                        state.provenance.clone(),
                        resolved,
                        world1,
                        Vec::new(),
                        details,
                        None,
                        None,
                        None,
                    );
                }
            }
        }
    }

    fn build_auxiliary(&mut self) {
        let (grounds, cracks) = scan_auxiliary_commands(self.document, self.block_length);
        // Ground is stateful: `.ground N` applies from its block forward until
        // the next `.ground` command.
        let mut ground_by_block: BTreeMap<usize, AuxGround> = BTreeMap::new();
        for command in grounds {
            ground_by_block.insert(command.block, command);
        }
        let mut active_ground: Option<AuxGround> = None;
        for block in 0..=self.max_block {
            if let Some(command) = ground_by_block.remove(&block) {
                active_ground = Some(command);
            }
            let block_start = self.block_start(block);
            if !self.has_length(block_start) {
                continue;
            }
            let Some(ground) = active_ground.as_ref() else {
                continue;
            };
            if ground.structure < 0 {
                continue;
            }
            let resolved = self.structure_asset(StructureKind::Ground, ground.structure);
            if resolved.key.is_none() {
                self.missing_assets += 1;
            }
            let Some(base) = self.primary_frame(block_start) else {
                continue;
            };
            let height = self
                .spline
                .follow(TrackPos(block_start))
                .map(|follower| follower.ground_height.0)
                .unwrap_or(0.0);
            let world = base * DMat4::from_translation(DVec3::new(0.0, -height, 0.0));
            let label = format!("Ground {} · block {block}", ground.structure);
            self.spawn_asset_entity(
                EntityKind::Ground,
                Layer::Scenery,
                label,
                block_start,
                ground.command_pos,
                0,
                None,
                ground.provenance.clone(),
                resolved,
                world,
                Vec::new(),
                Vec::new(),
                None,
                None,
                None,
            );
        }

        // Track.Crack entries are stateful per rail pair. The exact openBVE
        // deformation is unavailable; M3 draws a procedural gap slab and
        // places the CrackL/CrackR asset rigidly at rail 1 when declared.
        let mut crack_by_block: BTreeMap<usize, Vec<AuxCrack>> = BTreeMap::new();
        for command in cracks {
            crack_by_block
                .entry(command.block)
                .or_default()
                .push(command);
        }
        let mut active_cracks: BTreeMap<(u8, u8), AuxCrack> = BTreeMap::new();
        for block in 0..=self.max_block {
            if let Some(commands) = crack_by_block.get(&block) {
                for command in commands {
                    active_cracks.insert(
                        (command.rail1, command.rail2),
                        AuxCrack {
                            block: command.block,
                            command_pos: command.command_pos,
                            rail1: command.rail1,
                            rail2: command.rail2,
                            structure: command.structure,
                            provenance: command.provenance.clone(),
                        },
                    );
                }
            }
            let block_start = self.block_start(block);
            if !self.has_length(block_start) {
                continue;
            }
            let snapshot: Vec<AuxCrack> = active_cracks.values().cloned().collect();
            for crack in snapshot {
                let Some(world1) = self.rail_frame(crack.rail1, block_start) else {
                    continue;
                };
                let Some(world2) = self.rail_frame(crack.rail2, block_start) else {
                    continue;
                };
                let offset1 = self
                    .spline
                    .secondary_rail_at(bve_core::RailIndex(crack.rail1), TrackPos(block_start))
                    .map(|follower| follower.offset.x.0)
                    .unwrap_or(0.0);
                let offset2 = self
                    .spline
                    .secondary_rail_at(bve_core::RailIndex(crack.rail2), TrackPos(block_start))
                    .map(|follower| follower.offset.x.0)
                    .unwrap_or(0.0);
                let p1 = world1.w_axis.truncate();
                let p2 = world2.w_axis.truncate();
                let across_raw = p2 - p1;
                let forward = world1.z_axis.truncate().normalize_or_zero();
                let up = world1.y_axis.truncate().normalize_or_zero();
                let across_dot = across_raw.dot(up);
                let across = (across_raw - up * across_dot).normalize_or_zero();
                let width = across_raw.dot(across).abs();
                if forward.length_squared() < 0.5 || up.length_squared() < 0.5 || width < 0.05 {
                    continue;
                }
                let left_side = offset1 <= offset2;
                let crack_kind = if left_side {
                    StructureKind::CrackL
                } else {
                    StructureKind::CrackR
                };
                let resolved = self.structure_asset(crack_kind, crack.structure);
                let placed_key = resolved.key.clone();
                let asset_ref = resolved.reference.clone();
                let mut procedural = Vec::new();
                let midpoint = (p1 + p2) * 0.5 - up * 0.02;
                let slab_world = DMat4::from_cols(
                    across.extend(0.0),
                    up.extend(0.0),
                    forward.extend(0.0),
                    midpoint.extend(1.0),
                ) * DMat4::from_scale(DVec3::new(width, 0.04, self.block_length));
                procedural.push(ProceduralInstance {
                    mesh: ProceduralMeshKind::UnitBox,
                    pipeline: PipelineKey::new(
                        crate::meshdata::PipelineClass::Opaque,
                        crate::meshdata::FaceMode::Double,
                    ),
                    tint: [0.20, 0.22, 0.25, 1.0],
                    world: slab_world,
                    visibility: crate::procedural::ProceduralVisibility::Always,
                });
                let label = format!(
                    "Crack · rails {}/{} · block {block}",
                    crack.rail1, crack.rail2
                );
                let details = vec![
                    ("Rail 1".to_owned(), crack.rail1.to_string()),
                    ("Rail 2".to_owned(), crack.rail2.to_string()),
                    ("Crack structure".to_owned(), crack.structure.to_string()),
                    ("Block".to_owned(), block.to_string()),
                    (
                        "Placement".to_owned(),
                        "procedural gap slab + rigid CrackL/R asset (M3 approximation)".to_owned(),
                    ),
                ];
                let anchor = midpoint + up * 0.02;
                self.spawn(EntitySpec {
                    kind: EntityKind::Crack,
                    layer: Layer::Scenery,
                    label,
                    track_pos: block_start,
                    source_track_pos: crack.command_pos,
                    rail: crack.rail1,
                    pose: None,
                    provenance: crack.provenance.clone(),
                    asset: Some(asset_ref),
                    beacon: None,
                    section: None,
                    station: None,
                    details,
                    anchor_world: anchor,
                    procedural,
                    asset_placement: placed_key.map(|key| (key, world1)),
                });
            }
        }
    }

    fn build_free_objects(&mut self) {
        let free_objects = self.index.free_objects.clone();
        for free in free_objects {
            let provenance = self.command_provenance(free.origin, "Track.FreeObj");
            let Some(base) = self.rail_frame_or_primary(free.rail.0, free.track_pos.0) else {
                continue;
            };
            let world = pose_world(&base, &free.pose);
            let resolved = self.structure_asset(StructureKind::FreeObj, free.structure.0);
            let label = format!(
                "FreeObj #{} · rail {} · {:.1} m",
                free.structure.0, free.rail.0, free.track_pos.0
            );
            self.spawn_asset_entity(
                EntityKind::FreeObj,
                Layer::FreeObjects,
                label,
                free.track_pos.0,
                free.track_pos.0,
                free.rail.0,
                Some(PoseDisplay::from(free.pose)),
                provenance,
                resolved,
                world,
                Vec::new(),
                Vec::new(),
                None,
                None,
                None,
            );
        }
    }

    fn build_beacons(&mut self) {
        let beacons = self.index.beacons.clone();
        let sections = self.index.sections.clone();
        for beacon in beacons {
            let Some(base) = self.primary_frame(beacon.track_pos.0) else {
                continue;
            };
            let world = pose_world(&base, &beacon.pose);
            let resolved = self.structure_asset(StructureKind::Beacon, beacon.structure.0);
            let provenance = self.command_provenance(beacon.origin, "Track.Beacon");
            let section = beacon.linked_section(&sections);
            let resolved_section = beacon.resolved_section(&sections);
            let payload = beacon.payload.0;
            let hex = format!("0x{:08x}", payload as u32);
            let info = BeaconInfo {
                beacon_type: beacon.beacon_type.0,
                structure: beacon.structure.0,
                section_offset: beacon.section_offset.0,
                section_anchor: beacon.section_anchor.0,
                resolved_section: resolved_section.map(|index| index.0),
                linked_section: section.map(|index| index.0),
                payload,
                payload_hex: hex.clone(),
            };
            // A compact orange/yellow balise box on the rail, even when
            // StructureIndex is -1 or points at an empty null object.
            let palette = [
                [1.0, 0.55, 0.10, 1.0],
                [0.20, 0.85, 1.0, 1.0],
                [1.0, 0.30, 0.85, 1.0],
                [0.45, 1.0, 0.35, 1.0],
            ];
            let tint = palette[beacon.beacon_type.0.unsigned_abs() as usize % palette.len()];
            let marker = ProceduralInstance::marker(
                ProceduralMeshKind::UnitBox,
                pose_box(
                    &world,
                    DVec3::new(0.0, 0.12, 0.0),
                    DVec3::new(0.48, 0.12, 0.28),
                ),
                tint,
            );
            let label = format!(
                "Beacon type {} · {:.1} m",
                beacon.beacon_type.0, beacon.track_pos.0
            );
            let details = vec![
                (
                    "Type".to_owned(),
                    format!(
                        "{} (0x{:08x})",
                        beacon.beacon_type.0, beacon.beacon_type.0 as u32
                    ),
                ),
                (
                    "Section offset".to_owned(),
                    beacon.section_offset.0.to_string(),
                ),
                ("Data decimal".to_owned(), payload.to_string()),
                ("Data hex".to_owned(), hex),
            ];
            self.spawn_asset_entity(
                EntityKind::Beacon,
                Layer::Beacons,
                label,
                beacon.track_pos.0,
                beacon.track_pos.0,
                0,
                Some(PoseDisplay::from(beacon.pose)),
                provenance,
                resolved,
                world,
                vec![marker],
                details,
                Some(info),
                None,
                None,
            );
        }
    }

    fn build_signals(&mut self) {
        let sigfs = self.index.sigfs.clone();
        let sections = self.index.sections.clone();
        for sigf in sigfs {
            let Some(base) = self.primary_frame(sigf.track_pos.0) else {
                continue;
            };
            let world = pose_world(&base, &sigf.pose);
            let resolved = self.signal_asset(sigf.signal_index);
            let provenance = self.command_provenance(sigf.origin, "Track.SigF");
            let target_section = sigf.resolved_section(&sections);
            let procedural = vec![
                ProceduralInstance::marker(
                    ProceduralMeshKind::UnitBox,
                    pose_box(
                        &world,
                        DVec3::new(0.0, 3.35, 0.0),
                        DVec3::new(0.38, 0.38, 0.38),
                    ),
                    [1.0, 0.62, 0.12, 1.0],
                ),
                ProceduralInstance::marker(
                    ProceduralMeshKind::UnitBox,
                    pose_box(
                        &world,
                        DVec3::new(0.0, 2.15, 0.0),
                        DVec3::new(0.055, 2.05, 0.055),
                    ),
                    [1.0, 0.62, 0.12, 0.95],
                ),
            ];
            let label = format!(
                "SigF signal #{} · {:.1} m",
                sigf.signal_index.0, sigf.track_pos.0
            );
            let mut details = vec![
                ("SignalIndex".to_owned(), sigf.signal_index.0.to_string()),
                (
                    "Section offset".to_owned(),
                    sigf.section_offset.0.to_string(),
                ),
                (
                    "Section".to_owned(),
                    target_section
                        .map(|index| format!("#{} (block {})", index.0, index.0))
                        .unwrap_or_else(|| "(unresolved)".to_owned()),
                ),
            ];
            if let Some(entry) = self.index.assets.signal(sigf.signal_index) {
                if let Some(form) = entry.signal_form {
                    details.push(("Signal asset form".to_owned(), format!("{form:?}")));
                }
            }
            self.spawn_asset_entity(
                EntityKind::SigF,
                Layer::SignalsSections,
                label,
                sigf.track_pos.0,
                sigf.track_pos.0,
                0,
                Some(PoseDisplay::from(sigf.pose)),
                provenance,
                resolved,
                world,
                procedural,
                details,
                None,
                None,
                None,
            );
        }

        let functional = self.index.functional_signals.clone();
        for signal in functional {
            let Some(base) = self.primary_frame(signal.track_pos.0) else {
                continue;
            };
            let world = pose_world(&base, &signal.pose);
            let provenance = self.command_provenance(signal.origin, "Track.Signal");
            let procedural = vec![
                ProceduralInstance::marker(
                    ProceduralMeshKind::UnitBox,
                    pose_box(
                        &world,
                        DVec3::new(0.0, 3.35, 0.0),
                        DVec3::new(0.38, 0.38, 0.38),
                    ),
                    [1.0, 0.25, 0.20, 1.0],
                ),
                ProceduralInstance::marker(
                    ProceduralMeshKind::UnitBox,
                    pose_box(
                        &world,
                        DVec3::new(0.0, 2.15, 0.0),
                        DVec3::new(0.055, 2.05, 0.055),
                    ),
                    [1.0, 0.25, 0.20, 0.95],
                ),
            ];
            let anchor = world.transform_point3(DVec3::ZERO);
            let label = format!(
                "Signal code {} · {:.1} m",
                signal.aspects_code, signal.track_pos.0
            );
            let details = vec![
                ("Aspect code".to_owned(), signal.aspects_code.to_string()),
                (
                    "Governed section".to_owned(),
                    signal.governed_section.0.to_string(),
                ),
                (
                    "Unused".to_owned(),
                    signal
                        .unused
                        .map_or_else(|| "(none)".to_owned(), |value| value.to_string()),
                ),
            ];
            self.spawn(EntitySpec {
                kind: EntityKind::FunctionalSignal,
                layer: Layer::SignalsSections,
                label,
                track_pos: signal.track_pos.0,
                source_track_pos: signal.track_pos.0,
                rail: 0,
                pose: Some(PoseDisplay::from(signal.pose)),
                provenance,
                asset: None,
                beacon: None,
                section: None,
                station: None,
                details,
                anchor_world: anchor,
                procedural,
                asset_placement: None,
            });
        }
    }

    fn build_sections(&mut self) {
        let sections = self.index.sections.clone();
        for section in sections {
            let Some(base) = self.primary_frame(section.track_pos.0) else {
                continue;
            };
            let provenance = self.command_provenance(section.origin, "Track.Section");
            let palette = [
                [0.10, 0.85, 0.95, 0.22],
                [0.55, 0.45, 1.0, 0.22],
                [0.20, 0.90, 0.55, 0.22],
                [1.0, 0.55, 0.20, 0.22],
            ];
            let tint = palette[section.block_index.0 % palette.len()];
            let mut frame_tint = tint;
            frame_tint[3] = 0.92;
            let mut procedural = Vec::new();
            procedural.push(ProceduralInstance::translucent(
                ProceduralMeshKind::UnitBox,
                pose_box(
                    &base,
                    DVec3::new(0.0, 2.75, 0.05),
                    DVec3::new(12.0, 5.5, 0.12),
                ),
                tint,
            ));
            procedural.push(ProceduralInstance::marker(
                ProceduralMeshKind::UnitBox,
                pose_box(
                    &base,
                    DVec3::new(0.0, 5.58, 0.05),
                    DVec3::new(12.2, 0.10, 0.16),
                ),
                frame_tint,
            ));
            for side in [-6.04, 6.04] {
                procedural.push(ProceduralInstance::marker(
                    ProceduralMeshKind::UnitBox,
                    pose_box(
                        &base,
                        DVec3::new(side, 2.75, 0.05),
                        DVec3::new(0.12, 5.6, 0.16),
                    ),
                    frame_tint,
                ));
            }
            let anchor = base.transform_point3(DVec3::new(0.0, 2.75, 0.05));
            let label = format!(
                "Section #{} · {:.1} m",
                section.block_index.0, section.track_pos.0
            );
            let aspects: Vec<u32> = section.aspects.iter().map(|value| value.0).collect();
            let details = vec![
                (
                    "Block section".to_owned(),
                    section.block_index.0.to_string(),
                ),
                (
                    "Aspects".to_owned(),
                    aspects
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
                ("Source".to_owned(), format!("{:?}", section.source)),
            ];
            let info = SectionInfo {
                block_index: section.block_index.0,
                aspects,
                source: format!("{:?}", section.source),
            };
            self.spawn(EntitySpec {
                kind: EntityKind::Section,
                layer: Layer::SignalsSections,
                label,
                track_pos: section.track_pos.0,
                source_track_pos: section.track_pos.0,
                rail: 0,
                pose: None,
                provenance,
                asset: None,
                beacon: None,
                section: Some(info),
                station: None,
                details,
                anchor_world: anchor,
                procedural,
                asset_placement: None,
            });
        }
    }

    fn build_limits_and_stops(&mut self) {
        let limits = self.index.limits.clone();
        for limit in limits {
            let Some(base) = self.primary_frame(limit.track_pos.0) else {
                continue;
            };
            let provenance = self.command_provenance(limit.origin, "Track.Limit");
            let side = match limit.post {
                -1 => -2.7,
                1 => 2.7,
                _ => 2.7,
            };
            let procedural = vec![
                ProceduralInstance::marker(
                    ProceduralMeshKind::UnitBox,
                    pose_box(
                        &base,
                        DVec3::new(side, 1.55, 0.0),
                        DVec3::new(0.11, 3.1, 0.11),
                    ),
                    [0.95, 0.80, 0.15, 1.0],
                ),
                ProceduralInstance::marker(
                    ProceduralMeshKind::UnitBox,
                    pose_box(
                        &base,
                        DVec3::new(side, 2.85, 0.0),
                        DVec3::new(0.75, 0.75, 0.10),
                    ),
                    [0.95, 0.25, 0.15, 1.0],
                ),
            ];
            let anchor = base.transform_point3(DVec3::new(side, 2.4, 0.0));
            let label = format!("Limit {} km/h · {:.1} m", limit.speed.0, limit.track_pos.0);
            let details = vec![
                ("Speed".to_owned(), format!("{:.1} km/h", limit.speed.0)),
                ("Post".to_owned(), limit.post.to_string()),
                ("Course".to_owned(), limit.course.to_string()),
            ];
            self.spawn(EntitySpec {
                kind: EntityKind::Limit,
                layer: Layer::SignalsSections,
                label,
                track_pos: limit.track_pos.0,
                source_track_pos: limit.track_pos.0,
                rail: 0,
                pose: None,
                provenance,
                asset: None,
                beacon: None,
                section: None,
                station: None,
                details,
                anchor_world: anchor,
                procedural,
                asset_placement: None,
            });
        }

        let stops = self.index.stops.clone();
        for stop in stops {
            let Some(base) = self.primary_frame(stop.track_pos.0) else {
                continue;
            };
            let provenance = self.command_provenance(stop.origin, "Track.Stop");
            let side = if stop.direction < 0 { -2.8 } else { 2.8 };
            let procedural = vec![
                ProceduralInstance::marker(
                    ProceduralMeshKind::UnitBox,
                    pose_box(
                        &base,
                        DVec3::new(side, 1.45, 0.0),
                        DVec3::new(0.12, 2.9, 0.12),
                    ),
                    [0.95, 0.25, 0.20, 1.0],
                ),
                ProceduralInstance::marker(
                    ProceduralMeshKind::UnitBox,
                    pose_box(
                        &base,
                        DVec3::new(side, 2.65, 0.0),
                        DVec3::new(0.68, 0.68, 0.10),
                    ),
                    [1.0, 0.92, 0.85, 1.0],
                ),
            ];
            let anchor = base.transform_point3(DVec3::new(side, 2.2, 0.0));
            let label = format!("Stop · {:.1} m", stop.track_pos.0);
            let details = vec![
                ("Direction".to_owned(), stop.direction.to_string()),
                (
                    "Backward tolerance".to_owned(),
                    format!("{:.2} m", stop.backward_tolerance.0),
                ),
                (
                    "Forward tolerance".to_owned(),
                    format!("{:.2} m", stop.forward_tolerance.0),
                ),
                ("Cars".to_owned(), stop.cars.to_string()),
            ];
            self.spawn(EntitySpec {
                kind: EntityKind::Stop,
                layer: Layer::SignalsSections,
                label,
                track_pos: stop.track_pos.0,
                source_track_pos: stop.track_pos.0,
                rail: 0,
                pose: None,
                provenance,
                asset: None,
                beacon: None,
                section: None,
                station: None,
                details,
                anchor_world: anchor,
                procedural,
                asset_placement: None,
            });
        }
    }

    fn build_stations(&mut self) {
        let stations = self.index.stations.clone();
        for station in stations {
            let Some(base) = self.primary_frame(station.track_pos.0) else {
                continue;
            };
            let provenance = self.command_provenance(station.origin, "Track.Sta");
            let palette = [
                [0.15, 0.75, 1.0, 1.0],
                [0.30, 0.95, 0.80, 1.0],
                [0.65, 0.55, 1.0, 1.0],
            ];
            let tint = palette[self.station_jumps.len() % palette.len()];
            let side = 2.85;
            let procedural = vec![
                ProceduralInstance::marker(
                    ProceduralMeshKind::UnitBox,
                    pose_box(
                        &base,
                        DVec3::new(side, 2.35, 0.0),
                        DVec3::new(0.17, 4.7, 0.17),
                    ),
                    tint,
                ),
                ProceduralInstance::marker(
                    ProceduralMeshKind::UnitBox,
                    pose_box(
                        &base,
                        DVec3::new(side, 4.65, 0.0),
                        DVec3::new(1.9, 0.58, 0.10),
                    ),
                    tint,
                ),
            ];
            let anchor = base.transform_point3(DVec3::new(side, 3.2, 0.0));
            let label = format!("Station {} · {:.1} m", station.name, station.track_pos.0);
            let mut details = vec![
                (
                    "Arrival".to_owned(),
                    if station.arrival_time.is_empty() {
                        "(none)".to_owned()
                    } else {
                        station.arrival_time.clone()
                    },
                ),
                (
                    "Departure".to_owned(),
                    if station.departure_time.is_empty() {
                        "(none)".to_owned()
                    } else {
                        station.departure_time.clone()
                    },
                ),
                ("Doors".to_owned(), station.doors.clone()),
                ("System".to_owned(), station.system.clone()),
            ];
            if let Some(duration) = station.stop_duration {
                details.push(("Stop duration".to_owned(), format!("{:.1} s", duration.0)));
            }
            let info = StationInfo {
                name: station.name.clone(),
                arrival_time: station.arrival_time.clone(),
                departure_time: station.departure_time.clone(),
                doors: station.doors.clone(),
                system: station.system.clone(),
                stop_duration: station.stop_duration.map(|value| value.0),
            };
            let station_entity = self.spawn(EntitySpec {
                kind: EntityKind::Station,
                layer: Layer::Stations,
                label,
                track_pos: station.track_pos.0,
                source_track_pos: station.track_pos.0,
                rail: 0,
                pose: None,
                provenance,
                asset: None,
                beacon: None,
                section: None,
                station: Some(info),
                details,
                anchor_world: anchor,
                procedural,
                asset_placement: None,
            });
            self.station_jumps.push(StationJump {
                entity: station_entity,
                name: station.name.clone(),
                track_pos: station.track_pos.0,
            });
        }
    }
}

trait RailCommandProvenanceName {
    fn kind_provenance_name(&self) -> &'static str;
}

impl RailCommandProvenanceName for RailCommand {
    fn kind_provenance_name(&self) -> &'static str {
        match self.action {
            RailAction::Start => "Track.RailStart",
            RailAction::Update => "Track.Rail",
            RailAction::End => "Track.RailEnd",
            RailAction::TypeChange => "Track.RailType",
        }
    }
}

fn wall_command_name(command: &WallCommand) -> &'static str {
    match command.action {
        WallAction::Set { .. } => "Track.Wall",
        WallAction::End => "Track.WallEnd",
    }
}

fn dike_command_name(command: &DikeCommand) -> &'static str {
    match command.action {
        WallAction::Set { .. } => "Track.Dike",
        WallAction::End => "Track.DikeEnd",
    }
}

/// Native left-handed world matrix for a track follower frame:
/// columns `side`, `up`, `direction`, `world_position`.
fn frame_matrix(follower: &TrackFollower) -> DMat4 {
    frame_matrix_at(follower, follower.world_position)
}

fn frame_matrix_at(follower: &TrackFollower, position: DVec3) -> DMat4 {
    DMat4::from_cols(
        follower.side.extend(0.0),
        follower.up.extend(0.0),
        follower.direction.extend(0.0),
        position.extend(1.0),
    )
}

/// Native openBVE rotation for `Track.FreeObj`/`Track.Beacon`/`Track.SigF`
/// poses: yaw clockwise from above (`+Z -> +X`), pitch clockwise from the left
/// (`+Z` gains `+Y`, i.e. positive climbs), roll clockwise looking forward
/// (`+X` tilts down). Intrinsic order is yaw, then pitch, then roll.
#[must_use]
pub fn pose_rotation(pose: &Pose6) -> DMat4 {
    let yaw = pose.yaw.to_radians().0;
    let pitch = pose.pitch.to_radians().0;
    let roll = pose.roll.to_radians().0;
    DMat4::from_rotation_y(yaw) * DMat4::from_rotation_x(-pitch) * DMat4::from_rotation_z(-roll)
}

/// Applies a pose relative to a rail frame (base already includes any
/// secondary-rail offset).
#[must_use]
pub fn pose_world(base: &DMat4, pose: &Pose6) -> DMat4 {
    *base * DMat4::from_translation(DVec3::new(pose.x.0, pose.y.0, 0.0)) * pose_rotation(pose)
}

/// Builds a scaled marker box centred at a local offset in `parent`.
pub fn pose_box(parent: &DMat4, center: DVec3, size: DVec3) -> DMat4 {
    marker_box(*parent, center, size)
}

/// Scans CST expressions for stateful commands not yet in `bve-core`'s
/// `RouteIndex`: `.ground`/`Track.Ground` and `.crack`/`Track.Crack`.
///
/// This mirrors the route's per-file track-position state (every included file
/// has its own position lines in the real corpus). It intentionally ignores
/// `$If` conditions and directives; malformed or inactive expressions are
/// skipped rather than failing the scene.
fn scan_auxiliary_commands(
    document: &RouteDocument,
    block_length: f64,
) -> (Vec<AuxGround>, Vec<AuxCrack>) {
    let mut grounds = Vec::new();
    let mut cracks = Vec::new();
    for file in document.files() {
        let mut current_pos = 0.0_f64;
        for (line_index, line) in file.lines().iter().enumerate() {
            for expression in line.exprs() {
                let raw = expression.raw().trim();
                if raw.is_empty() || raw.starts_with(';') || raw.starts_with('$') {
                    continue;
                }
                if let Some(invocation) = parse_invocation(raw) {
                    let lower = invocation.name.trim_start_matches('.').to_ascii_lowercase();
                    let block = ((current_pos / block_length) + 0.001).floor().max(0.0) as usize;
                    let provenance = Provenance {
                        file: file.path().to_path_buf(),
                        line: line_index + 1,
                        raw: raw.to_owned(),
                        canonical: String::new(),
                    };
                    if lower == "ground" || lower == "track.ground" {
                        if let Some(structure) = invocation.arg(raw, 0).and_then(parse_loose_i32) {
                            let mut provenance = provenance;
                            provenance.canonical = "Track.Ground".to_owned();
                            grounds.push(AuxGround {
                                block,
                                command_pos: current_pos,
                                structure,
                                provenance: Arc::new(provenance),
                            });
                        }
                    } else if lower == "crack" || lower == "track.crack" {
                        let rail1 = invocation.arg(raw, 0).and_then(parse_loose_i32);
                        let rail2 = invocation.arg(raw, 1).and_then(parse_loose_i32);
                        let structure = invocation
                            .arg(raw, 2)
                            .and_then(parse_loose_i32)
                            .unwrap_or(0);
                        if let (Some(rail1), Some(rail2)) = (rail1, rail2) {
                            let mut provenance = provenance;
                            provenance.canonical = "Track.Crack".to_owned();
                            cracks.push(AuxCrack {
                                block,
                                command_pos: current_pos,
                                rail1: u8::try_from(rail1).unwrap_or(0),
                                rail2: u8::try_from(rail2).unwrap_or(0),
                                structure,
                                provenance: Arc::new(provenance),
                            });
                        }
                    }
                    continue;
                }
                if let Ok(value) = raw.parse::<f64>() {
                    if value.is_finite() && value >= 0.0 {
                        current_pos = value;
                    }
                }
            }
        }
    }
    grounds.sort_by(|left, right| {
        left.block
            .cmp(&right.block)
            .then(left.command_pos.total_cmp(&right.command_pos))
    });
    cracks.sort_by(|left, right| {
        left.block
            .cmp(&right.block)
            .then(left.command_pos.total_cmp(&right.command_pos))
    });
    (grounds, cracks)
}

fn parse_loose_i32(raw: &str) -> Option<i32> {
    let trimmed = raw.trim();
    if let Ok(value) = trimmed.parse::<i32>() {
        return Some(value);
    }
    trimmed
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && value.fract() == 0.0)
        .and_then(|value| {
            if value >= f64::from(i32::MIN) && value <= f64::from(i32::MAX) {
                Some(value as i32)
            } else {
                None
            }
        })
}

/// One-pass CST provenance table. Building this once turns the scene's
/// per-entity provenance lookups from O(files × expressions) into O(1); this is
/// what keeps 20k+ placed entities within the startup budget.
fn build_provenance_index(document: &RouteDocument) -> HashMap<CstNodeId, ProvenanceBase> {
    let mut index = HashMap::new();
    for file in document.files() {
        let path = file.path().to_path_buf();
        for (line_index, _expr_index, expression) in file.iter_exprs() {
            index.insert(
                expression.id(),
                ProvenanceBase {
                    file: path.clone(),
                    line: line_index + 1,
                    raw: expression.raw().trim().to_owned(),
                },
            );
        }
    }
    index
}

#[cfg(test)]
mod tests {
    use super::{
        pose_rotation, pose_world, scan_auxiliary_commands, EntityKind, Layer, LayerVisibility,
        RouteScene, VisibilitySettings,
    };
    use bve_core::{Pose6, RouteDocument};
    use glam::{DMat4, DVec3};

    fn tiny_route() -> RouteDocument {
        let text = "\
With Structure
.Rail(0) rail.b3d
.FreeObj(0) obj.b3d
.WallL(0) wall.b3d
.WallR(0) wall_r.b3d
.DikeL(0) dike.b3d
.DikeR(0) dike_r.b3d
.Ground(0) ground.b3d
.Beacon(0) beacon.b3d
With Track
0
.railtype 0;0
.ground 0
.rail 1;5;0;0
.wall 0;-1;0
.dike 1;0;0
.sta TEST;10:00;10:01;0;L;0;ATS;;0;0;
.curve 500;60
.pitch 5
.freeobj 0;0;;0;;0;0
.beacon 7;0;0;4660
.sigf 0;1
.section 0;1;2
.limit 40;1;0
.stop 1;2;3;0
100
.freeobj 1;0;3;2;10;0;0
";
        match RouteDocument::from_text("F:\\openBVE\\test_route.csv", text) {
            Ok(document) => document,
            Err(error) => panic!("route parse failed: {error}"),
        }
    }

    #[test]
    fn builds_entities_and_provenance_for_major_track_commands() {
        let document = tiny_route();
        let scene = match RouteScene::build(&document) {
            Ok(scene) => scene,
            Err(error) => panic!("scene build failed: {error}"),
        };
        assert!(scene.counts.entities > 20);
        assert_eq!(scene.counts.free_objects, 2);
        assert_eq!(scene.counts.beacons, 1);
        assert_eq!(scene.counts.sigfs, 1);
        assert_eq!(scene.counts.sections, 1);
        assert_eq!(scene.counts.limits, 1);
        assert_eq!(scene.counts.stops, 1);
        assert_eq!(scene.counts.stations, 1);
        assert!(scene.counts.rails >= 4);
        assert!(scene.counts.walls >= 1);
        assert!(scene.counts.dikes >= 2);
        assert!(scene.counts.grounds >= 2);
        assert_eq!(
            scene.counts.placements, 0,
            "fake asset paths must not be loaded"
        );
        let station = scene
            .entities_of_kind(EntityKind::Station)
            .next()
            .unwrap_or_else(|| panic!("station entity"));
        assert_eq!(station.track_pos, 0.0);
        assert_eq!(station.provenance.canonical, "Track.Sta");
        assert_eq!(station.provenance.line, 17);
        assert!(station.provenance.raw.contains(".sta TEST"));
        let beacon = scene
            .entities_of_kind(EntityKind::Beacon)
            .next()
            .unwrap_or_else(|| panic!("beacon entity"));
        let info = match &beacon.beacon {
            Some(info) => info,
            None => panic!("beacon info"),
        };
        assert_eq!(info.beacon_type, 7);
        assert_eq!(info.payload, 4660);
        assert_eq!(info.payload_hex, "0x00001234");
        assert!(!beacon.procedural.is_empty());
    }

    #[test]
    fn pose_rotation_obeys_openbve_directions() {
        let yaw = pose_rotation(&Pose6 {
            yaw: bve_core::AngleDegrees(90.0),
            ..Pose6::default()
        });
        let forward = yaw.transform_vector3(DVec3::Z);
        assert!((forward - DVec3::X).length() < 1e-12);
        let pitch = pose_rotation(&Pose6 {
            pitch: bve_core::AngleDegrees(90.0),
            ..Pose6::default()
        });
        let forward = pitch.transform_vector3(DVec3::Z);
        assert!((forward - DVec3::Y).length() < 1e-12);
        let roll = pose_rotation(&Pose6 {
            roll: bve_core::AngleDegrees(90.0),
            ..Pose6::default()
        });
        let right = roll.transform_vector3(DVec3::X);
        assert!((right + DVec3::Y).length() < 1e-12);
    }

    #[test]
    fn pose_world_translates_into_rail_frame() {
        let base = DMat4::from_translation(DVec3::new(45000.0, 10.0, 32000.0));
        let pose = Pose6 {
            x: bve_core::Meters(2.0),
            y: bve_core::Meters(3.0),
            ..Pose6::default()
        };
        let world = pose_world(&base, &pose);
        let origin = world.transform_point3(DVec3::ZERO);
        assert!((origin - DVec3::new(45002.0, 13.0, 32000.0)).length() < 1e-9);
    }

    #[test]
    fn layer_visibility_toggles_work() {
        let mut visibility = VisibilitySettings::default();
        assert!(visibility.layers.is_visible(Layer::Rails));
        visibility.layers.rails = false;
        assert!(!visibility.layers.is_visible(Layer::Rails));
        assert!(visibility.layers.is_visible(Layer::Beacons));
        let mut layers = LayerVisibility::default();
        *layers.toggle_mut(Layer::Scenery) = false;
        assert!(!layers.scenery);
    }

    #[test]
    fn auxiliary_scanner_finds_ground_and_crack() {
        let text = "\
With Structure
.Ground(0) ground.b3d
.CrackL(0) crack.b3d
With Track
0
.ground 0
.rail 1;2;0;0
.crack 0;1;0
100
.ground 1
.curve 0;0
";
        let document = match RouteDocument::from_text("F:\\openBVE\\aux.csv", text) {
            Ok(document) => document,
            Err(error) => panic!("route parse failed: {error}"),
        };
        let (grounds, cracks) = scan_auxiliary_commands(&document, 25.0);
        assert_eq!(grounds.len(), 2);
        assert_eq!(grounds[0].structure, 0);
        assert_eq!(grounds[0].block, 0);
        assert_eq!(grounds[1].block, 4);
        assert_eq!(cracks.len(), 1);
        assert_eq!(cracks[0].rail1, 0);
        assert_eq!(cracks[0].rail2, 1);
        let scene = match RouteScene::build(&document) {
            Ok(scene) => scene,
            Err(error) => panic!("scene build failed: {error}"),
        };
        // Ground 0 covers blocks 0..3; block 4 starts exactly at the extent
        // and is not rendered. Cracks persist across the same four blocks.
        assert_eq!(scene.counts.grounds, 4);
        assert_eq!(scene.counts.cracks, 4);
    }
}
