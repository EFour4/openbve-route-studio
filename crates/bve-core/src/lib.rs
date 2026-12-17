//! Core domain and geometry layer for the openBVE 3D Route & Asset Studio.
//!
//! Milestones 1 and 2 provide:
//! - a lossless, line/expression CST for openBVE CSV/RW route text, with
//!   UTF-8/Big5-HKSCS/Shift-JIS auto-detection stored per file for original-
//!   encoding round-trip and explicit UTF-8 export;
//! - an `$Include` resolver with `$If`/`$Else`/`$EndIf`, `$Sub`, `$Rnd`, `$Chr`
//!   preprocessing, mixed-encoding includes, and byte-accurate argument patching;
//! - semantic models for Track 0 alignment, secondary rails, block sections,
//!   `SigF`, functional signals, `Beacon`, `FreeObj`, walls, dikes, forms,
//!   speed limits, stops, and stations;
//! - indexed, case-insensitive `Structure.*`, background, and `Signal` asset
//!   dictionaries with cross-platform path resolution;
//! - an `f64` [`TrackFollower`] spline integrator whose default
//!   [`IntegrationMode::OpenBveBlock`] mode matches official openBVE block-grid
//!   curve/pitch/cant math, with [`IntegrationMode::SmoothPchip`] as an opt-in
//!   smoothing mode, plus secondary-rail offsets and attached-object placement.
//!
//! Native openBVE coordinates are left-handed (`+X` right, `+Y` up, `+Z`
//! forward). No renderer conversion or `f32` geometry belongs in this crate.

#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]
#![warn(missing_docs)]

pub mod alignment;
pub mod assets;
pub mod command;
pub mod cst;
pub mod encoding;
pub mod error;
pub mod model;
mod numeric;
pub mod rails;
pub mod route;
pub mod rw;
pub mod track;
pub mod traffic;
pub mod units;

pub use alignment::{
    effective_cant, CurveEvent, HeightEvent, IntegrationMode, IntegrationOptions, PitchEvent,
    TrackAlignment,
};
pub use assets::{
    normalize_asset_path, resolve_case_insensitive_path, AssetDictionary, AssetEntry, AssetKind,
    AssetRoots, SignalAssetForm, StructureKind,
};
pub use command::{
    parse_directive, parse_invocation, replace_argument, ArgToken, Directive, Invocation,
};
pub use cst::{CstExpr, CstFile, CstLine, CstNodeId, FileId, Span};
pub use encoding::{
    decode_bytes_as, decode_bytes_auto, detect_encoding, encode_text, DecodedText, EncodingError,
    TextEncoding,
};
pub use error::{CoreError, Result};
pub use model::{
    resolve_section, Beacon, CommandOrigin, CrackCommand, CurveCommand, DikeCommand, FormCommand,
    FormSide, FreeObj, FunctionalSignal, GroundCommand, HeightCommand, PitchCommand, PoleCommand,
    PoleSpec, Pose6, RailAction, RailCommand, RouteCommand, RouteCommandKind, Section,
    SectionSource, SigF, SpeedLimit, Station, StationStop, WallAction, WallCommand,
};
pub use rails::{RailControlPoint, RailOffset, RailSpan, SecondaryRailSchedule};
pub use route::{
    Environment, RouteDocument, RouteIndex, RouteLoadOptions, RouteOptions, RouteWarning,
};
pub use track::{RailBlock, SecondaryRailFollower, SplineSample, TrackFollower, TrackSpline};
pub use units::{
    AngleDegrees, AngleRadians, BackgroundIndex, BeaconPayload, BeaconType, CantBehavior, CantMm,
    CurveRadius, Meters, Percent, PitchPermille, RailIndex, Seconds, SectionBehavior, SectionIndex,
    SectionOffset, SignalAspect, SignalIndex, SpeedKph, StructureId, TrackPos,
};
