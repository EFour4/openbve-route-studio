//! Secondary-rail offset schedules built from `Track.RailStart`, `Track.Rail`,
//! `Track.RailEnd`, and `Track.RailType` commands.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::{RailAction, RailCommand};
use crate::units::{Meters, RailIndex, StructureId, TrackPos};

/// A control point for a secondary rail's offset from Track 0.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RailControlPoint {
    /// Track position of the control point.
    pub track_pos: TrackPos,
    /// Lateral offset from Track 0 in metres.
    pub x: Meters,
    /// Vertical offset from Track 0 in metres.
    pub y: Meters,
    /// Rail structure assigned at this point.
    pub rail_type: StructureId,
}

/// One continuous lifetime of a secondary rail.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RailSpan {
    /// Secondary rail index.
    pub rail: RailIndex,
    /// First track position where the rail exists.
    pub start: TrackPos,
    /// Last track position where the rail exists, or `None` if still active at
    /// the end of the known commands.
    pub end: Option<TrackPos>,
    /// Sorted offset/type control points.
    pub points: Vec<RailControlPoint>,
}

impl RailSpan {
    /// Whether `track_pos` lies inside this span (endpoints inclusive).
    #[must_use]
    pub fn contains(&self, track_pos: TrackPos) -> bool {
        track_pos >= self.start && self.end.is_none_or(|end| track_pos <= end)
    }
}

/// Offset and structure sampled on a secondary rail.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RailOffset {
    /// Lateral offset from Track 0 in metres.
    pub x: Meters,
    /// Vertical offset from Track 0 in metres.
    pub y: Meters,
    /// Rail structure at the sampled position.
    pub rail_type: StructureId,
}

/// All secondary-rail lifetimes in a route.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SecondaryRailSchedule {
    spans: Vec<RailSpan>,
}

impl SecondaryRailSchedule {
    /// A missing .Rail inherits the previous offset. Only the block immediately
    /// before an update interpolates to it. Keep the authored schedule intact
    /// for editing and continuous-profile integration.
    pub(crate) fn snap_to_blocks(&mut self, length: Meters) {
        let block = |pos: TrackPos| (pos.0 / length.0 + 0.001).floor();
        let snap = |pos| TrackPos(block(pos) * length.0);
        for span in &mut self.spans {
            span.start = snap(span.start);
            span.end = span.end.map(snap);
            let mut points: Vec<RailControlPoint> = Vec::with_capacity(span.points.len());
            for mut point in span.points.drain(..) {
                let index = block(point.track_pos);
                point.track_pos = snap(point.track_pos);
                if let Some(&previous) = points.last() {
                    let inherited = TrackPos((index - 1.0) * length.0);
                    if previous.track_pos < inherited {
                        points.push(RailControlPoint {
                            track_pos: inherited,
                            ..previous
                        });
                    }
                }
                upsert_point(&mut points, point);
            }
            span.points = points;
        }
    }

    /// Builds offsets from sorted, default-resolved rail commands. Offsets are
    /// linearly interpolated between control points and remain constant after
    /// the last point of an open span.
    #[must_use]
    pub fn from_commands(commands: &[RailCommand]) -> Self {
        #[derive(Clone)]
        struct ActiveRail {
            start: TrackPos,
            points: Vec<RailControlPoint>,
        }

        let mut active: BTreeMap<RailIndex, ActiveRail> = BTreeMap::new();
        let mut spans = Vec::new();

        for command in commands {
            let point = RailControlPoint {
                track_pos: command.track_pos,
                x: command.x,
                y: command.y,
                rail_type: command.rail_type,
            };
            match command.action {
                RailAction::Start => {
                    if let Some(previous) = active.remove(&command.rail) {
                        if previous.start <= command.track_pos {
                            spans.push(RailSpan {
                                rail: command.rail,
                                start: previous.start,
                                end: Some(command.track_pos),
                                points: previous.points,
                            });
                        }
                    }
                    active.insert(
                        command.rail,
                        ActiveRail {
                            start: command.track_pos,
                            points: vec![point],
                        },
                    );
                }
                RailAction::Update => {
                    if let Some(span) = active.get_mut(&command.rail) {
                        upsert_point(&mut span.points, point);
                    } else {
                        active.insert(
                            command.rail,
                            ActiveRail {
                                start: command.track_pos,
                                points: vec![point],
                            },
                        );
                    }
                }
                RailAction::TypeChange => {
                    if let Some(span) = active.get_mut(&command.rail) {
                        upsert_point(&mut span.points, point);
                    }
                }
                RailAction::End => {
                    if let Some(mut span) = active.remove(&command.rail) {
                        upsert_point(&mut span.points, point);
                        if span.start <= command.track_pos {
                            spans.push(RailSpan {
                                rail: command.rail,
                                start: span.start,
                                end: Some(command.track_pos),
                                points: span.points,
                            });
                        }
                    }
                }
            }
        }

        for (rail, span) in active {
            spans.push(RailSpan {
                rail,
                start: span.start,
                end: None,
                points: span.points,
            });
        }
        spans.sort_by(|left, right| {
            left.rail
                .cmp(&right.rail)
                .then_with(|| left.start.0.total_cmp(&right.start.0))
        });
        Self { spans }
    }

    /// Returns all rail spans in `(rail, start)` order.
    #[must_use]
    pub fn spans(&self) -> &[RailSpan] {
        &self.spans
    }

    /// Returns whether there are no secondary rail spans.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    /// Samples a secondary rail at `track_pos`. When a rail is ended and
    /// restarted at the same position, the later lifetime wins.
    #[must_use]
    pub fn offset_at(&self, rail: RailIndex, track_pos: TrackPos) -> Option<RailOffset> {
        self.offset_in_span(rail, track_pos, track_pos)
    }

    /// Resolve both ends of a chord against the same lifetime, even when
    /// RailEnd and RailStart reuse the index at the far joint.
    pub(crate) fn offset_in_span(
        &self,
        rail: RailIndex,
        start: TrackPos,
        track_pos: TrackPos,
    ) -> Option<RailOffset> {
        // Sorted dense lifetimes double as a sparse index, even after deserializing.
        let end = self
            .spans
            .partition_point(|s| s.rail < rail || (s.rail == rail && s.start <= start));
        let span = self.spans[..end]
            .last()
            .filter(|s| s.rail == rail && s.contains(start))?;
        if !span.contains(track_pos) {
            return None;
        }
        sample_points(&span.points, track_pos)
    }
}

fn upsert_point(points: &mut Vec<RailControlPoint>, point: RailControlPoint) {
    if let Some(last) = points.last_mut() {
        if last.track_pos == point.track_pos {
            *last = point;
            return;
        }
        if last.track_pos > point.track_pos {
            // Keep the control list sorted even if a caller supplied commands
            // out of order; the route builder always sorts before this point.
            let index = points.partition_point(|existing| existing.track_pos < point.track_pos);
            if let Some(existing) = points.get_mut(index) {
                if existing.track_pos == point.track_pos {
                    *existing = point;
                } else {
                    points.insert(index, point);
                }
            } else {
                points.push(point);
            }
            return;
        }
    }
    points.push(point);
}

fn sample_points(points: &[RailControlPoint], track_pos: TrackPos) -> Option<RailOffset> {
    let first = points.first()?;
    let last = points.last()?;
    if track_pos <= first.track_pos {
        return offset_of(*first);
    }
    if track_pos >= last.track_pos {
        return offset_of(*last);
    }

    let right_index = points.partition_point(|point| point.track_pos <= track_pos);
    let left = *points.get(right_index.checked_sub(1)?)?;
    let right = *points.get(right_index)?;
    if track_pos == right.track_pos {
        return offset_of(right);
    }
    let width = (right.track_pos - left.track_pos).0;
    if width <= 0.0 {
        return offset_of(right);
    }
    let t = ((track_pos - left.track_pos).0 / width).clamp(0.0, 1.0);
    Some(RailOffset {
        x: Meters(left.x.0 + (right.x.0 - left.x.0) * t),
        y: Meters(left.y.0 + (right.y.0 - left.y.0) * t),
        rail_type: if t >= 1.0 {
            right.rail_type
        } else {
            left.rail_type
        },
    })
}

fn offset_of(point: RailControlPoint) -> Option<RailOffset> {
    Some(RailOffset {
        x: point.x,
        y: point.y,
        rail_type: point.rail_type,
    })
}
