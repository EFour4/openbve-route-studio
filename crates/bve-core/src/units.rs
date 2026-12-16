//! Strong domain newtypes used by the route model and spline APIs.
//!
//! Native openBVE coordinates and units are kept at the API boundary: metres,
//! millimetres, per-mille gradients, kilometres per hour, and degrees unless a
//! type explicitly says otherwise.

use std::fmt;
use std::ops::{Add, AddAssign, Sub, SubAssign};

use serde::{Deserialize, Serialize};

macro_rules! f64_newtype {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(
            Clone, Copy, Debug, Default, PartialEq, PartialOrd, Serialize, Deserialize,
        )]
        #[repr(transparent)]
        pub struct $name(pub f64);

        impl $name {
            /// Wraps a raw numeric value.
            #[must_use]
            pub const fn new(value: f64) -> Self {
                Self(value)
            }

            /// Returns the underlying value.
            #[must_use]
            pub const fn get(self) -> f64 {
                self.0
            }

            /// Returns whether the value is finite.
            #[must_use]
            pub fn is_finite(self) -> bool {
                self.0.is_finite()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl From<f64> for $name {
            fn from(value: f64) -> Self {
                Self(value)
            }
        }

        impl From<$name> for f64 {
            fn from(value: $name) -> Self {
                value.0
            }
        }
    };
}

f64_newtype!(
    /// A distance along Track 0 in metres.
    TrackPos
);
f64_newtype!(
    /// A distance or offset in metres.
    Meters
);
f64_newtype!(
    /// A curve radius in metres. Zero is straight; positive curves right.
    CurveRadius
);
f64_newtype!(
    /// A raw `Track.Curve` cant argument in millimetres.
    CantMm
);
f64_newtype!(
    /// A track gradient in per-mille (1000 * rise / run).
    PitchPermille
);
f64_newtype!(
    /// A speed in kilometres per hour.
    SpeedKph
);
f64_newtype!(
    /// An angle in degrees. Positive directions follow the openBVE convention.
    AngleDegrees
);
f64_newtype!(
    /// An angle in radians.
    AngleRadians
);
f64_newtype!(
    /// A duration in seconds.
    Seconds
);
f64_newtype!(
    /// A relative quantity in percent.
    Percent
);

impl TrackPos {
    /// Track position zero.
    pub const ZERO: Self = Self(0.0);

    /// Adds a signed offset in metres, returning `None` below zero.
    #[must_use]
    pub fn offset_by(self, offset: Meters) -> Option<Self> {
        let value = self.0 + offset.0;
        (value.is_finite() && value >= 0.0).then_some(Self(value))
    }
}

impl Add for TrackPos {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        Self(self.0 + rhs.0)
    }
}

impl Sub for TrackPos {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self::Output {
        Self(self.0 - rhs.0)
    }
}

impl AddAssign for TrackPos {
    fn add_assign(&mut self, rhs: Self) {
        self.0 += rhs.0;
    }
}

impl SubAssign for TrackPos {
    fn sub_assign(&mut self, rhs: Self) {
        self.0 -= rhs.0;
    }
}

impl Meters {
    /// Zero metres.
    pub const ZERO: Self = Self(0.0);
}

impl AngleDegrees {
    /// Converts degrees to radians.
    #[must_use]
    pub fn to_radians(self) -> AngleRadians {
        AngleRadians(self.0.to_radians())
    }
}

/// A secondary rail index. Index 0 is the implicit primary (player) rail.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[repr(transparent)]
pub struct RailIndex(pub u32);

impl RailIndex {
    /// The implicit primary rail.
    pub const PRIMARY: Self = Self(0);

    /// Creates a rail index from its numeric value.
    #[must_use]
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    /// Returns the numeric value.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }

    /// Returns whether this is the implicit primary rail.
    #[must_use]
    pub const fn is_primary(self) -> bool {
        self.0 == 0
    }
}

impl fmt::Display for RailIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// A zero-based block-section boundary index.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[repr(transparent)]
pub struct SectionIndex(pub usize);

impl SectionIndex {
    /// Creates a section index.
    #[must_use]
    pub const fn new(value: usize) -> Self {
        Self(value)
    }

    /// Returns the numeric index.
    #[must_use]
    pub const fn get(self) -> usize {
        self.0
    }

    /// Applies a signed section offset.
    #[must_use]
    pub fn checked_offset(self, offset: SectionOffset) -> Option<Self> {
        if offset.0 < 0 {
            let distance = usize::try_from(offset.0.unsigned_abs()).ok()?;
            self.0.checked_sub(distance).map(Self)
        } else {
            let distance = usize::try_from(offset.0).ok()?;
            self.0.checked_add(distance).map(Self)
        }
    }
}

impl fmt::Display for SectionIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// A signed section-relative offset as written in `Track.SigF` or `Track.Beacon`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(transparent)]
pub struct SectionOffset(pub i32);

impl SectionOffset {
    /// Creates a section offset.
    #[must_use]
    pub const fn new(value: i32) -> Self {
        Self(value)
    }

    /// Returns the signed numeric offset.
    #[must_use]
    pub const fn get(self) -> i32 {
        self.0
    }
}

impl fmt::Display for SectionOffset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// A structure-table index. Some commands (notably `Track.Beacon`) allow `-1`
/// to mean "no authored structure".
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[repr(transparent)]
pub struct StructureId(pub i32);

impl StructureId {
    /// Creates a structure index.
    #[must_use]
    pub const fn new(value: i32) -> Self {
        Self(value)
    }

    /// Returns the numeric index.
    #[must_use]
    pub const fn get(self) -> i32 {
        self.0
    }

    /// Returns whether an authored structure was requested.
    #[must_use]
    pub const fn is_present(self) -> bool {
        self.0 >= 0
    }
}

impl fmt::Display for StructureId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// A `Signal(SignalIndex).Load` lookup index for `Track.SigF`.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[repr(transparent)]
pub struct SignalIndex(pub usize);

impl SignalIndex {
    /// Creates a signal index.
    #[must_use]
    pub const fn new(value: usize) -> Self {
        Self(value)
    }

    /// Returns the numeric index.
    #[must_use]
    pub const fn get(self) -> usize {
        self.0
    }
}

impl fmt::Display for SignalIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// A `Texture.Background` / `Structure.Background` lookup index.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[repr(transparent)]
pub struct BackgroundIndex(pub u32);

impl BackgroundIndex {
    /// Creates a background index.
    #[must_use]
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    /// Returns the numeric index.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl fmt::Display for BackgroundIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// An openBVE beacon/transponder type identifier.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[repr(transparent)]
pub struct BeaconType(pub i32);

impl BeaconType {
    /// Creates a beacon type.
    #[must_use]
    pub const fn new(value: i32) -> Self {
        Self(value)
    }

    /// Returns the numeric type.
    #[must_use]
    pub const fn get(self) -> i32 {
        self.0
    }
}

impl fmt::Display for BeaconType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// The raw 32-bit payload passed in `Track.Beacon(..., Data)`.
///
/// Keeping the payload as a signed `i32` mirrors openBVE and train plugins,
/// while the helpers make lossless conversion to hex/binary views explicit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(transparent)]
pub struct BeaconPayload(pub i32);

impl BeaconPayload {
    /// Creates a payload from the signed decimal value.
    #[must_use]
    pub const fn new(value: i32) -> Self {
        Self(value)
    }

    /// Returns the signed decimal value.
    #[must_use]
    pub const fn get(self) -> i32 {
        self.0
    }

    /// Returns the raw 32-bit representation.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0 as u32
    }

    /// Creates a payload from its raw 32-bit representation.
    #[must_use]
    pub const fn from_bits(bits: u32) -> Self {
        Self(bits as i32)
    }

    /// Returns the little-endian representation used by plugin payloads.
    #[must_use]
    pub const fn to_le_bytes(self) -> [u8; 4] {
        self.bits().to_le_bytes()
    }

    /// Formats the payload as eight uppercase hex digits.
    #[must_use]
    pub fn to_hex(self) -> String {
        format!("0x{:08X}", self.bits())
    }
}

impl fmt::Display for BeaconPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// A non-negative signalling aspect value from `Track.Section`.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[repr(transparent)]
pub struct SignalAspect(pub u32);

impl SignalAspect {
    /// Creates an aspect.
    #[must_use]
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    /// Returns the numeric aspect.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl fmt::Display for SignalAspect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// How raw `Track.Curve` cant is interpreted, from `Options.CantBehavior`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CantBehavior {
    /// `0`: absolute value, always bank toward the curve center.
    #[default]
    Unsigned,
    /// `1`: sign is meaningful; a positive curved-track value banks inward.
    Signed,
}

/// How `Track.Section` aspect lists are interpreted, from
/// `Options.SectionBehavior`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SectionBehavior {
    /// `0`: aspect list indexed by the number of clear sections ahead.
    #[default]
    Default,
    /// `1`: aspect list is a set of permissible values.
    Simplified,
}
