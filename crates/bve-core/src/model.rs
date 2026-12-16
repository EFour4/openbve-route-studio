//! Semantic domain models for the Track namespace.
//!
//! These types stay in openBVE's native left-handed coordinate convention:
//! `+X` is right, `+Y` is up, `+Z` is forward, and positive Yaw/Pitch/Roll are
//! clockwise about their respective axes as documented by openBVE.

use serde::{Deserialize, Serialize};

use crate::cst::{CstNodeId, Span};
use crate::units::{
    AngleDegrees, BeaconPayload, BeaconType, CantMm, CurveRadius, Meters, Percent, PitchPermille,
    RailIndex, Seconds, SectionIndex, SectionOffset, SignalAspect, SignalIndex, SpeedKph,
    StructureId, TrackPos,
};

/// Back-reference from a semantic entity to its lossless CST expression.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandOrigin {
    /// Stable CST expression identifier.
    pub node: CstNodeId,
    /// Current byte span of that expression in its rendered source file.
    pub span: Span,
}

/// Placement relative to a rail: lateral X, vertical Y, then Yaw/Pitch/Roll in
/// degrees, all in native openBVE coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pose6 {
    /// Lateral offset in metres; positive is right.
    pub x: Meters,
    /// Vertical offset in metres; positive is up.
    pub y: Meters,
    /// Rotation in the XZ plane, clockwise looking down.
    pub yaw: AngleDegrees,
    /// Rotation in the YZ plane, clockwise looking from the left.
    pub pitch: AngleDegrees,
    /// Rotation in the XY plane, clockwise looking from behind.
    pub roll: AngleDegrees,
}

impl Pose6 {
    /// Returns whether all five numeric components are finite.
    #[must_use]
    pub fn is_finite(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.yaw.is_finite()
            && self.pitch.is_finite()
            && self.roll.is_finite()
    }
}

/// `Track.Curve(Radius; Cant)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CurveCommand {
    /// CST origin.
    pub origin: CommandOrigin,
    /// Track position where the command takes effect.
    pub track_pos: TrackPos,
    /// Signed curve radius in metres; positive curves right, zero is straight.
    pub radius: CurveRadius,
    /// Raw cant argument in millimetres before `Options.CantBehavior`.
    pub cant: CantMm,
}

/// `Track.Pitch(Permille)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PitchCommand {
    /// CST origin.
    pub origin: CommandOrigin,
    /// Track position where the pitch takes effect.
    pub track_pos: TrackPos,
    /// Gradient in per-mille; positive is uphill.
    pub permille: PitchPermille,
}

/// `Track.Height(Y)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeightCommand {
    /// CST origin.
    pub origin: CommandOrigin,
    /// Track position where the height takes effect.
    pub track_pos: TrackPos,
    /// Ground-referenced rail height in metres.
    pub height: Meters,
}

/// The action of a rail-namespace command, after defaults are resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RailAction {
    /// Start (or restart) a secondary rail.
    Start,
    /// Create or update the lateral/vertical offset of a secondary rail.
    Update,
    /// End a secondary rail at the recorded offset.
    End,
    /// Change only the rail structure type.
    TypeChange,
}

/// Resolved `Track.RailStart`, `Track.Rail`, `Track.RailEnd`, or
/// `Track.RailType` command. Optional offsets are filled from the most recent
/// values for that rail (or zero), matching openBVE defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RailCommand {
    /// CST origin.
    pub origin: CommandOrigin,
    /// Track position.
    pub track_pos: TrackPos,
    /// Secondary rail index (`>= 1` for authored rails).
    pub rail: RailIndex,
    /// Resolved lateral offset in metres (right is positive).
    pub x: Meters,
    /// Resolved vertical offset in metres (up is positive).
    pub y: Meters,
    /// Resolved rail structure index.
    pub rail_type: StructureId,
    /// An explicit type starts a fresh rail cycle, even when the index repeats.
    #[serde(default)]
    pub resets_cycle: bool,
    /// Command action.
    pub action: RailAction,
}

/// The action of `Track.Wall` / `Track.Dike`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WallAction {
    /// Start or update the wall/dike on a rail.
    Set {
        /// `-1` left, `0` both, `1` right.
        direction: i8,
        /// Structure index in the matching left/right structure table.
        structure: StructureId,
    },
    /// End the wall/dike on the rail.
    End,
}

/// `Track.Wall` or `Track.WallEnd`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WallCommand {
    /// CST origin.
    pub origin: CommandOrigin,
    /// Track position.
    pub track_pos: TrackPos,
    /// Rail the wall is attached to.
    pub rail: RailIndex,
    /// Start/update or end action.
    pub action: WallAction,
}

/// `Track.Dike` or `Track.DikeEnd`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DikeCommand {
    /// CST origin.
    pub origin: CommandOrigin,
    /// Track position.
    pub track_pos: TrackPos,
    /// Rail the dike is attached to.
    pub rail: RailIndex,
    /// Start/update or end action.
    pub action: WallAction,
}

/// A gap filler on one block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrackCommand {
    /// Original command.
    pub origin: CommandOrigin,
    /// Effective position after include expansion.
    pub track_pos: TrackPos,
    /// Anchor rail.
    pub rail1: RailIndex,
    /// Opposite rail.
    pub rail2: RailIndex,
    /// Filler asset.
    pub structure: StructureId,
}

/// A change of ground tile or cycle.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroundCommand {
    /// Original command.
    pub origin: CommandOrigin,
    /// Effective position after include expansion.
    pub track_pos: TrackPos,
    /// Cycle or ground structure.
    pub structure: StructureId,
}

/// An explicit one-sided platform without an opposing rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FormSide {
    /// Left of the anchor rail.
    Left,
    /// Right of the anchor rail.
    Right,
}

/// `Track.Form(RailIndex1; RailIndex2; RoofStructureIndex; FormStructureIndex)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FormCommand {
    /// CST origin.
    pub origin: CommandOrigin,
    /// Track position.
    pub track_pos: TrackPos,
    /// First (left) rail index.
    pub rail1: RailIndex,
    /// Explicit L/R form. With no side, rail 0 in the second slot is a stub.
    #[serde(default)]
    pub side: Option<FormSide>,
    /// Second rail index for a spanning form.
    pub rail2: RailIndex,
    /// Roof structure index.
    pub roof_structure: StructureId,
    /// Form structure index.
    pub form_structure: StructureId,
}

/// `Track.FreeObj(RailIdx; StructIdx; X; Y; Yaw; Pitch; Roll)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FreeObj {
    /// CST origin.
    pub origin: CommandOrigin,
    /// Track position of the placed object.
    pub track_pos: TrackPos,
    /// Rail index the object is attached to.
    pub rail: RailIndex,
    /// Free-object structure index.
    pub structure: StructureId,
    /// Local placement relative to the rail.
    pub pose: Pose6,
}

/// `Track.Beacon(Type; BeaconStructureIndex; Section; Data; ...)`, together
/// with the track position at which the beacon is passed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Beacon {
    /// CST origin.
    pub origin: CommandOrigin,
    /// Track position where the train passes the beacon.
    pub track_pos: TrackPos,
    /// Plugin-defined beacon/transponder type.
    pub beacon_type: BeaconType,
    /// Authored structure, or [`StructureId(-1)`](StructureId) for procedural fallback.
    pub structure: StructureId,
    /// Relative section reference: `0` current, `1` upcoming, `-1` next red.
    pub section_offset: SectionOffset,
    /// openBVE's section counter when this command was parsed (the number of
    /// sections already created). Non-negative offsets are added to this value.
    pub section_anchor: SectionIndex,
    /// Raw 32-bit signed payload.
    pub payload: BeaconPayload,
    /// Lateral/vertical placement and orientation relative to the rail.
    pub pose: Pose6,
}

/// How a block section was created.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SectionSource {
    /// An explicit `Track.Section(...)` command.
    Explicit,
    /// The implicit section created by `Track.Signal` / `Track.Sig`.
    ImplicitSignal,
}

/// `Track.Section(Aspect0; Aspect1; ...)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    /// CST origin.
    pub origin: CommandOrigin,
    /// Track position of the section boundary.
    pub track_pos: TrackPos,
    /// Zero-based block-section index (order of section boundaries).
    pub block_index: SectionIndex,
    /// Whether the boundary came from `Track.Section` or a functional signal.
    pub source: SectionSource,
    /// Aspect values in authored order. Index `i` is the aspect assumed when
    /// `i` sections ahead are clear under default section behaviour.
    pub aspects: Vec<SignalAspect>,
}

impl Section {
    /// Returns the number of authored aspect states.
    #[must_use]
    pub fn aspect_count(&self) -> usize {
        self.aspects.len()
    }
}

/// `Track.SigF(SignalIndex; Section; X; Y; Yaw; Pitch; Roll)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SigF {
    /// CST origin.
    pub origin: CommandOrigin,
    /// Track position.
    pub track_pos: TrackPos,
    /// Custom signal index, referencing `Signal(SignalIndex).Load`.
    pub signal_index: SignalIndex,
    /// Non-negative section offset from the current section.
    pub section_offset: SectionOffset,
    /// openBVE's section counter when this command was parsed. The referenced
    /// section index is `section_anchor + section_offset`.
    pub section_anchor: SectionIndex,
    /// Local placement relative to the rail.
    pub pose: Pose6,
}

/// `Track.Signal` / `Track.Sig`, the functional-signal shorthand. `aspects_code`
/// keeps openBVE's signed signal type (`-2`, `2..=6`, etc.).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FunctionalSignal {
    /// CST origin.
    pub origin: CommandOrigin,
    /// Track position.
    pub track_pos: TrackPos,
    /// OpenBVE signal type/aspect code (may be negative).
    pub aspects_code: i32,
    /// The legacy "unused" field, retained for lossless editing.
    pub unused: Option<i32>,
    /// Section index passed to the built-in signal after openBVE creates its
    /// implicit section and increments its section counter.
    pub governed_section: SectionIndex,
    /// Local placement relative to the rail.
    pub pose: Pose6,
}

/// `Track.Limit(Speed; Post; Course)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpeedLimit {
    /// CST origin.
    pub origin: CommandOrigin,
    /// Track position.
    pub track_pos: TrackPos,
    /// Speed limit in km/h, or zero to release a restriction.
    pub speed: SpeedKph,
    /// `-1` left post, `0` no post, `1` right post.
    pub post: i8,
    /// `-1` left-bound, `0` both, `1` right-bound.
    pub course: i8,
}

/// `Track.Stop(Direction; BackwardTolerance; ForwardTolerance; Cars)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StationStop {
    /// CST origin.
    pub origin: CommandOrigin,
    /// Track position of the stop point.
    pub track_pos: TrackPos,
    /// `-1` left stop post, `0` none, `1` right stop post.
    pub direction: i8,
    /// Allowed stopping error toward lower track positions.
    pub backward_tolerance: Meters,
    /// Allowed stopping error toward higher track positions.
    pub forward_tolerance: Meters,
    /// Number of cars this stop applies to; zero means all.
    pub cars: u16,
}

/// `Track.Sta` / `Track.Station`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Station {
    /// CST origin.
    pub origin: CommandOrigin,
    /// Track position at the start of the platform.
    pub track_pos: TrackPos,
    /// Display name.
    pub name: String,
    /// Authored arrival time token (`""`, `"P"`, `"12:30"`, ...).
    pub arrival_time: String,
    /// Authored departure time token.
    pub departure_time: String,
    /// Pass-alarm flag.
    pub pass_alarm: bool,
    /// Authored doors token (`"L"`, `"R"`, `"B"`, `"N"`, ...).
    pub doors: String,
    /// Forced-red-signal flag.
    pub forced_red_signal: bool,
    /// Authored safety-system token (`"ATS"`, `"ATC"`, ...).
    pub system: String,
    /// Arrival sound filename, if any.
    pub arrival_sound: String,
    /// Minimum stop duration after openBVE defaults and the 5-second floor.
    pub stop_duration: Option<Seconds>,
    /// Passenger ratio percentage after openBVE's 100% default.
    pub passenger_ratio: Option<Percent>,
    /// Departure sound filename, if any.
    pub departure_sound: String,
    /// Timetable index, if authored.
    pub timetable_index: Option<u32>,
}

/// Parameters active from Track.Pole until replacement or PoleEnd.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PoleSpec {
    /// Pole table mode.
    pub additional_rails: RailIndex,
    /// Signed side or lateral offset multiplier.
    pub location: f64,
    /// Repetition distance.
    pub interval: Meters,
    /// Pole table entry.
    pub structure: StructureId,
}

impl PoleSpec {
    /// Whether to reflect the cantilever across the rail.
    pub fn mirrored(self) -> bool {
        self.additional_rails.0 == 0 && self.location > 0.0
    }
    /// Check the absolute block phase with rounding tolerance.
    pub fn occurs_at(self, pos: TrackPos) -> bool {
        self.phase_at(pos).is_some()
    }

    /// Signed interval residual used by the multi-track pole transform.
    /// Work from the route's absolute origin, including after a PoleEnd.
    #[must_use]
    pub fn phase_at(self, pos: TrackPos) -> Option<f64> {
        let phase = pos.0 / self.interval.0;
        let residual = phase - (phase + 0.001).floor();
        (residual.abs() <= 0.001).then_some(residual)
    }
}

/// A pole run change. An empty spec ends the run on this rail.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PoleCommand {
    /// Original CST command.
    pub origin: CommandOrigin,
    /// Run change position.
    pub track_pos: TrackPos,
    /// Affected track.
    pub rail: RailIndex,
    /// New run, or None to end it.
    pub spec: Option<PoleSpec>,
}

/// All Track commands represented by the M1 semantic index.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RouteCommandKind {
    /// `Track.Curve`.
    Curve(CurveCommand),
    /// `Track.Pitch`.
    Pitch(PitchCommand),
    /// `Track.Height`.
    Height(HeightCommand),
    /// Secondary rail command.
    Rail(RailCommand),
    /// Wall command.
    Wall(WallCommand),
    /// Overhead line supports.
    Pole(PoleCommand),
    /// Dike command.
    Dike(DikeCommand),
    /// Track.Ground.
    Ground(GroundCommand),
    /// Track.Crack.
    Crack(CrackCommand),
    /// Form command.
    Form(FormCommand),
    /// Free object placement.
    FreeObj(FreeObj),
    /// Beacon placement.
    Beacon(Beacon),
    /// Block section boundary.
    Section(Section),
    /// Custom signal placement.
    SigF(SigF),
    /// Built-in functional signal command.
    FunctionalSignal(FunctionalSignal),
    /// Speed limit.
    Limit(SpeedLimit),
    /// Station stop point.
    Stop(StationStop),
    /// Station declaration.
    Station(Station),
}

impl RouteCommandKind {
    /// Canonical Track namespace name for this command kind.
    #[must_use]
    pub const fn canonical_name(&self) -> &'static str {
        match self {
            Self::Curve(_) => "Track.Curve",
            Self::Pitch(_) => "Track.Pitch",
            Self::Height(_) => "Track.Height",
            Self::Rail(command) => match command.action {
                RailAction::Start => "Track.RailStart",
                RailAction::Update => "Track.Rail",
                RailAction::End => "Track.RailEnd",
                RailAction::TypeChange => "Track.RailType",
            },
            Self::Wall(command) => match command.action {
                WallAction::Set { .. } => "Track.Wall",
                WallAction::End => "Track.WallEnd",
            },
            Self::Pole(command) => {
                if command.spec.is_some() {
                    "Track.Pole"
                } else {
                    "Track.PoleEnd"
                }
            }
            Self::Dike(command) => match command.action {
                WallAction::Set { .. } => "Track.Dike",
                WallAction::End => "Track.DikeEnd",
            },
            Self::Ground(_) => "Track.Ground",
            Self::Crack(_) => "Track.Crack",
            Self::Form(_) => "Track.Form",
            Self::FreeObj(_) => "Track.FreeObj",
            Self::Beacon(_) => "Track.Beacon",
            Self::Section(_) => "Track.Section",
            Self::SigF(_) => "Track.SigF",
            Self::FunctionalSignal(_) => "Track.Signal",
            Self::Limit(_) => "Track.Limit",
            Self::Stop(_) => "Track.Stop",
            Self::Station(_) => "Track.Sta",
        }
    }

    /// Returns the CST origin for this command.
    #[must_use]
    pub const fn origin(&self) -> CommandOrigin {
        match self {
            Self::Curve(command) => command.origin,
            Self::Pitch(command) => command.origin,
            Self::Height(command) => command.origin,
            Self::Rail(command) => command.origin,
            Self::Wall(command) => command.origin,
            Self::Pole(command) => command.origin,
            Self::Dike(command) => command.origin,
            Self::Ground(command) => command.origin,
            Self::Crack(command) => command.origin,
            Self::Form(command) => command.origin,
            Self::FreeObj(command) => command.origin,
            Self::Beacon(command) => command.origin,
            Self::Section(command) => command.origin,
            Self::SigF(command) => command.origin,
            Self::FunctionalSignal(command) => command.origin,
            Self::Limit(command) => command.origin,
            Self::Stop(command) => command.origin,
            Self::Station(command) => command.origin,
        }
    }

    /// Returns the command's track position.
    #[must_use]
    pub const fn track_pos(&self) -> TrackPos {
        match self {
            Self::Curve(command) => command.track_pos,
            Self::Pitch(command) => command.track_pos,
            Self::Height(command) => command.track_pos,
            Self::Rail(command) => command.track_pos,
            Self::Wall(command) => command.track_pos,
            Self::Pole(command) => command.track_pos,
            Self::Dike(command) => command.track_pos,
            Self::Ground(command) => command.track_pos,
            Self::Crack(command) => command.track_pos,
            Self::Form(command) => command.track_pos,
            Self::FreeObj(command) => command.track_pos,
            Self::Beacon(command) => command.track_pos,
            Self::Section(command) => command.track_pos,
            Self::SigF(command) => command.track_pos,
            Self::FunctionalSignal(command) => command.track_pos,
            Self::Limit(command) => command.track_pos,
            Self::Stop(command) => command.track_pos,
            Self::Station(command) => command.track_pos,
        }
    }
}

/// A recognized Track command in sorted execution order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RouteCommand {
    /// CST origin.
    pub origin: CommandOrigin,
    /// Track position.
    pub track_pos: TrackPos,
    /// Structured command payload.
    pub kind: RouteCommandKind,
}

impl RouteCommand {
    /// Constructs a command from its kind, copying origin and position.
    #[must_use]
    pub fn from_kind(kind: RouteCommandKind) -> Self {
        Self {
            origin: kind.origin(),
            track_pos: kind.track_pos(),
            kind,
        }
    }
}

/// Resolves a non-negative section offset from openBVE's parse-time section
/// counter (`section_anchor`). openBVE starts its counter at zero, increments it
/// after every explicit or implicit section, and adds the authored offset to
/// the current counter value. Thus a `Track.SigF` using offset zero directly
/// after a section command references the following section index, while a
/// `SigF` parsed before any section references section zero. Returns `None` for
/// negative offsets (including the special beacon `-1`) or if the target index
/// is beyond the known section list.
#[must_use]
pub fn resolve_section(
    sections: &[Section],
    section_anchor: SectionIndex,
    offset: SectionOffset,
) -> Option<SectionIndex> {
    if offset.0 < 0 {
        return None;
    }
    let target = section_anchor
        .0
        .checked_add(usize::try_from(offset.0).ok()?)?;
    (target < sections.len()).then_some(SectionIndex(target))
}

impl SigF {
    /// Resolves the section this signal governs using its parse-time anchor.
    #[must_use]
    pub fn resolved_section(&self, sections: &[Section]) -> Option<SectionIndex> {
        resolve_section(sections, self.section_anchor, self.section_offset)
    }
}

impl Beacon {
    /// Resolves the referenced section boundary for `Section >= 0`. For the
    /// special `-1` ("next red section") value, use [`Beacon::linked_section`]
    /// for the next boundary to draw in the editor.
    #[must_use]
    pub fn resolved_section(&self, sections: &[Section]) -> Option<SectionIndex> {
        resolve_section(sections, self.section_anchor, self.section_offset)
    }

    /// Returns a static section boundary suitable for an editor leader line.
    /// `-1` links to the first section index not yet created at the beacon's
    /// parse point; other negative values return `None`.
    #[must_use]
    pub fn linked_section(&self, sections: &[Section]) -> Option<SectionIndex> {
        if self.section_offset.0 == -1 {
            (self.section_anchor.0 < sections.len()).then_some(self.section_anchor)
        } else {
            self.resolved_section(sections)
        }
    }
}

impl FunctionalSignal {
    /// Returns the section governed by the built-in signal, if that section
    /// exists in the route.
    #[must_use]
    pub fn resolved_section(&self, sections: &[Section]) -> Option<SectionIndex> {
        (self.governed_section.0 < sections.len()).then_some(self.governed_section)
    }
}
