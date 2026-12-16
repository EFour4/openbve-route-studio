//! Track 0 alignment profile: curve/cant, pitch, and height events.

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::track::TrackSpline;
use crate::units::{CantBehavior, CantMm, CurveRadius, Meters, PitchPermille, TrackPos};

/// A `Track.Curve` event in the primary alignment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CurveEvent {
    /// Track position where the curve/cant takes effect.
    pub track_pos: TrackPos,
    /// Signed radius in metres.
    pub radius: CurveRadius,
    /// Raw cant argument in millimetres.
    pub cant: CantMm,
}

/// A `Track.Pitch` event in the primary alignment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PitchEvent {
    /// Track position where the gradient takes effect.
    pub track_pos: TrackPos,
    /// Gradient in per-mille.
    pub permille: PitchPermille,
}

/// A `Track.Height` event in the primary alignment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeightEvent {
    /// Track position where the ground-relative height takes effect.
    pub track_pos: TrackPos,
    /// Height above the ground plane in metres.
    pub height: Meters,
}

/// Complete editable primary-track profile consumed by the spline integrator.
///
/// Per openBVE semantics, `Track.Height` is the height of the rail above the
/// ground used to place ground-referenced scenery; it is interpolated linearly
/// and does not add to the rail's world Y. Rail world Y is integrated from
/// `Track.Pitch`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackAlignment {
    /// Curve/cant events, in authored order. The last event at a duplicate
    /// position wins during integration.
    pub curves: Vec<CurveEvent>,
    /// Pitch events, in authored order. The last event at a duplicate position
    /// wins during integration.
    pub pitches: Vec<PitchEvent>,
    /// Height events, in authored order. The last event at a duplicate position
    /// wins during integration.
    pub heights: Vec<HeightEvent>,
    /// Interpretation of the raw cant argument.
    pub cant_behavior: CantBehavior,
    /// Distance between the rail tops used to convert cant to a roll angle.
    pub gauge: Meters,
}

impl Default for TrackAlignment {
    fn default() -> Self {
        Self {
            curves: Vec::new(),
            pitches: Vec::new(),
            heights: Vec::new(),
            cant_behavior: CantBehavior::Unsigned,
            gauge: Meters(1.435),
        }
    }
}

impl TrackAlignment {
    /// Creates an empty, level, straight alignment with standard gauge and
    /// unsigned cant behaviour.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Integrates `[start, end]` at the requested step (or finer at event
    /// positions).
    pub fn integrate(&self, options: IntegrationOptions) -> Result<TrackSpline> {
        TrackSpline::integrate(self, options)
    }

    /// Integrates from track position 0 to `end` with a one-metre base step.
    pub fn integrate_to(&self, end: TrackPos) -> Result<TrackSpline> {
        self.integrate(IntegrationOptions::to(end))
    }
}

/// Range and base sampling step for spline re-integration.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct IntegrationOptions {
    /// Inclusive start track position.
    pub start: TrackPos,
    /// Inclusive end track position.
    pub end: TrackPos,
    /// Maximum spacing between samples in metres. Block boundaries (in
    /// [`IntegrationMode::OpenBveBlock`]) or event positions (in
    /// [`IntegrationMode::SmoothPchip`]) add sample breaks so no step crosses a
    /// curvature change.
    pub step: Meters,
    /// Integration model used to build the spline.
    #[serde(default)]
    pub mode: IntegrationMode,
    /// `Options.BlockLength` in metres. Commands snap to
    /// `floor(track_pos / block_length + 0.001)` block indices. Defaults to the
    /// official 25 m block length.
    #[serde(default = "default_block_length")]
    pub block_length: Meters,
}

/// Selects how pitch, cant, and curvature are sampled along Track 0.
///
/// The default is [`IntegrationMode::OpenBveBlock`], which reproduces the
/// official openBVE CSV/RW parser block grid. [`IntegrationMode::SmoothPchip`]
/// keeps the Milestone 1 shape-preserving cubic Hermite profile with sampling
/// breaks at exact event positions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum IntegrationMode {
    /// Official openBVE block-grid semantics: commands snap to
    /// `floor(track_pos / block_length + 0.001)`, curve radius and pitch are
    /// constant inside each block, state is inherited from the previous block,
    /// and cant is post-processed on the block array before sampling.
    #[default]
    OpenBveBlock,
    /// Smooth shape-preserving cubic Hermite (PCHIP) pitch and cant profiles
    /// with a sampling break at every authored event position, as introduced in
    /// Milestone 1. Curvature still changes exactly at event positions.
    SmoothPchip,
}

/// Official openBVE default `Options.BlockLength` in metres.
fn default_block_length() -> Meters {
    Meters(25.0)
}

impl IntegrationOptions {
    /// Creates integration options for `[start, end]` with an explicit step.
    ///
    /// Uses [`IntegrationMode::OpenBveBlock`] and the official 25 m block
    /// length. Use [`IntegrationOptions::with_mode`] or
    /// [`IntegrationOptions::with_block_length`] to override them.
    #[must_use]
    pub const fn new(start: TrackPos, end: TrackPos, step: Meters) -> Self {
        Self {
            start,
            end,
            step,
            mode: IntegrationMode::OpenBveBlock,
            block_length: Meters(25.0),
        }
    }

    /// Creates one-metre-step options covering `[0, end]`.
    #[must_use]
    pub const fn to(end: TrackPos) -> Self {
        Self {
            start: TrackPos::ZERO,
            end,
            step: Meters(1.0),
            mode: IntegrationMode::OpenBveBlock,
            block_length: Meters(25.0),
        }
    }

    /// Creates one-metre-step options covering `[start, end]`.
    #[must_use]
    pub const fn between(start: TrackPos, end: TrackPos) -> Self {
        Self {
            start,
            end,
            step: Meters(1.0),
            mode: IntegrationMode::OpenBveBlock,
            block_length: Meters(25.0),
        }
    }

    /// Returns these options with the given integration mode.
    #[must_use]
    pub const fn with_mode(mut self, mode: IntegrationMode) -> Self {
        self.mode = mode;
        self
    }

    /// Returns these options with the given `Options.BlockLength` in metres.
    #[must_use]
    pub const fn with_block_length(mut self, block_length: Meters) -> Self {
        self.block_length = block_length;
        self
    }
}

/// Applies `Options.CantBehavior` to a raw cant value and returns signed cant
/// in metres. Positive values bank toward the inside of a curved track (right
/// for a right-hand curve); on straight track positive signed values bank
/// right. This mirrors openBVE's CSV/RW parser.
#[must_use]
pub fn effective_cant(radius: CurveRadius, cant: CantMm, behavior: CantBehavior) -> Meters {
    let raw_metres = cant.0 / 1000.0;
    let value = match behavior {
        CantBehavior::Unsigned => {
            if radius.0 == 0.0 {
                0.0
            } else {
                raw_metres.abs() * radius.0.signum()
            }
        }
        CantBehavior::Signed => {
            if radius.0 == 0.0 {
                raw_metres
            } else {
                raw_metres * radius.0.signum()
            }
        }
    };
    Meters(value)
}
