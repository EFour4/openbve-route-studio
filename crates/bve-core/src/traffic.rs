//! Timetable arithmetic and along-route traffic in native track coordinates.
use crate::{
    parse_invocation, replace_argument, CommandOrigin, CstNodeId, Meters, RailIndex, RouteDocument,
    Seconds, Section, SectionIndex, SpeedKph, TrackPos, TrackSpline,
};
use glam::{DMat4, DVec3};
use serde::{Deserialize, Serialize};

/// One indexed train command.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Directive {
    /// Source expression.
    pub origin: CommandOrigin,
    /// Mileage after include expansion.
    pub position: TrackPos,
    /// Qualified command.
    pub name: String,
    /// Uninterpreted values.
    pub values: Vec<String>,
}
/// Changes made together in a single reindex.
#[derive(Debug, Clone)]
pub enum Patch {
    /// Set a particular argument.
    Set(CstNodeId, usize, String),
    /// Remove just this expression.
    Delete(CstNodeId),
    /// Insert a header declaration or a command at mileage.
    Insert(Option<TrackPos>, String),
}

impl Directive {
    /// Active Track.Announce or Track.AnnounceAll expression.
    #[must_use]
    pub fn is_announcement(&self) -> bool {
        matches!(self.name.as_str(), "track.announce" | "track.announceall")
    }

    /// Reference speed in km/h. Omitted or zero means fixed playback pitch.
    #[must_use]
    pub fn announcement_speed(&self, doc: &RouteDocument) -> Option<SpeedKph> {
        if !self.is_announcement() {
            return None;
        }
        let speed = match self.values.get(1).map(String::as_str) {
            Some("") | None => 0.,
            Some(s) => s.parse::<f64>().ok()? * doc.index().options.unit_of_speed,
        };
        (speed.is_finite() && speed >= 0.).then_some(SpeedKph(speed))
    }
}

/// Absolute announcement mileage given a distance before the station.
pub fn announcement_position(station: TrackPos, before: Meters) -> Result<TrackPos, String> {
    if !station.0.is_finite() || !before.0.is_finite() || before.0 < 0. || before.0 > station.0 {
        return Err("Announcement distance must be between zero and the station mileage".into());
    }
    Ok(TrackPos(station.0 - before.0))
}

/// Validate a relative Railway/Sound path for use as a single CSV argument.
pub fn check_sound_path(sound: &str) -> Result<(), String> {
    // Interpret both separators on every platform. Parentheses occur in
    // legacy asset folders such as eal(south), but must not hide a delimiter.
    let mut depth = 0usize;
    for c in sound.chars() {
        match c {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            ')' | ',' | ';' | '；' | '$' | ':' | '"' | '<' | '>' | '|' | '*' | '?' => {
                return Err("Invalid character in announcement path".into());
            }
            _ if c.is_control() => return Err("Control character in announcement path".into()),
            _ => {}
        }
    }
    if depth != 0
        || sound.starts_with('(')
        || sound.trim() != sound
        || sound
            .split(['/', '\\'])
            .any(|part| part.trim_end_matches([' ', '.']).is_empty())
    {
        return Err("Expected a relative path under Railway/Sound".into());
    }
    Ok(())
}

/// Create or edit one announcement with a single RouteDocument::batch.
/// Pass no source node for creation. Existing expressions retain their command
/// variant, call style, and any trailing fields. Moving uses an explicit
/// Track command in the root so that the With namespace cannot change it.
pub fn announcement_patches(
    doc: &RouteDocument,
    node: Option<CstNodeId>,
    position: TrackPos,
    sound: &str,
    speed: SpeedKph,
    all: bool,
) -> Result<Vec<Patch>, String> {
    check_sound_path(sound)?;
    let options = &doc.index().options;
    if !position.0.is_finite()
        || position.0 < 0.
        || (position.0 / options.block_length.0).floor() > 2_000_000.
    {
        return Err("Invalid announcement track position".into());
    }
    let route_speed = speed.0 / options.unit_of_speed;
    if !route_speed.is_finite() || speed.0 < 0. || (speed.0 != 0. && route_speed == 0.) {
        return Err("Expected a finite non-negative announcement speed".into());
    }
    let kind = if all {
        "Track.AnnounceAll"
    } else {
        "Track.Announce"
    };
    let Some(id) = node else {
        let mut text = format!("{kind} {sound}");
        if route_speed != 0. {
            text.push_str(&format!(";{route_speed}"));
        }
        return Ok(vec![Patch::Insert(Some(position), text)]);
    };
    let mut matches = doc
        .index()
        .traffic
        .iter()
        .filter(|d| d.origin.node == id && d.is_announcement());
    let d = matches.next().ok_or("Announcement source not found")?;
    if matches.next().is_some() {
        return Err("Announcement source occurs in multiple includes".into());
    }
    if !d.name.eq_ignore_ascii_case(kind) {
        return Err("Cannot change announcement variant while editing".into());
    }
    let mut ops = Vec::new();
    if d.values.first().is_none_or(|v| v != sound) {
        ops.push(Patch::Set(id, 0, sound.into()));
    }
    if d.announcement_speed(doc) != Some(speed) {
        ops.push(Patch::Set(id, 1, route_speed.to_string()));
    }
    // An unchanged station-relative distance can round by a few ULPs
    // after subtracting it twice. Keep the original file and node in place.
    if (position.0 - d.position.0).abs() < 1e-7 {
        return Ok(ops);
    }
    let raw = doc
        .file(d.origin.span.file)
        .and_then(|f| f.expr(id))
        .ok_or("Missing announcement expression")?
        .raw();
    let invocation = parse_invocation(raw).ok_or("Cannot move a computed announcement")?;
    let mut text = format!("{kind}{}", &raw[invocation.name_end..]);
    for op in ops {
        if let Patch::Set(_, arg, value) = op {
            text = parse_invocation(&text)
                .and_then(|inv| replace_argument(&text, &inv, arg, &value))
                .ok_or("Cannot patch announcement")?;
        }
    }
    if text.contains('$') {
        return Err("Cannot move a computed announcement".into());
    }
    Ok(vec![Patch::Delete(id), Patch::Insert(Some(position), text)])
}

/// Whole seconds since service midnight. Hours can exceed 23.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Ord, PartialOrd)]
pub struct Clock(pub u32);
impl Clock {
    /// Parse CSV or editor notation without decimal floating point.
    pub fn parse(text: &str) -> Option<Self> {
        let s = text.trim();
        let (h, m, s) = if s.contains(':') {
            let mut parts = s.split(':');
            let t = (parts.next()?, parts.next()?, parts.next().unwrap_or("00"));
            if parts.next().is_some() || t.1.is_empty() || t.2.is_empty() {
                return None;
            }
            t
        } else {
            let (h, mmss) = s.split_once('.').unwrap_or((s, ""));
            if mmss.len() > 4 || !mmss.bytes().all(|x| x.is_ascii_digit()) {
                return None;
            }
            let (m, s) = mmss.split_at(mmss.len().min(2));
            (h, m, s)
        };
        let part = |t: &str| {
            if t.is_empty() {
                Some(0)
            } else if t.len() <= 2 && t.bytes().all(|b| b.is_ascii_digit()) {
                t.parse::<u32>().ok().filter(|&v| v < 60)
            } else {
                None
            }
        };
        let sec = h
            .parse::<u32>()
            .ok()?
            .checked_mul(3600)?
            .checked_add(part(m)? * 60 + part(s)?)?;
        Some(Self(sec))
    }
    /// Apply an offset, crossing midnight if necessary.
    pub fn shift(self, by: i64) -> Self {
        let t = (self.0 as i64).saturating_add(by);
        Self(if t < 0 {
            t.rem_euclid(86400) as u32
        } else {
            t.min(u32::MAX as i64) as u32
        })
    }
    /// Route token.
    pub fn csv(self) -> String {
        format!(
            "{:02}.{:02}{:02}",
            self.0 / 3600,
            self.0 / 60 % 60,
            self.0 % 60
        )
    }
    /// Editor value.
    pub fn display(self) -> String {
        format!(
            "{:02}:{:02}:{:02}",
            self.0 / 3600,
            self.0 / 60 % 60,
            self.0 % 60
        )
    }
}
/// Linear PreTrain waypoints in increasing service time.
pub fn preceding(points: &[(Clock, TrackPos)], time: Seconds) -> Option<TrackPos> {
    let pair = points
        .windows(2)
        .find(|p| time.0 >= p[0].0 .0 as f64 && time.0 <= p[1].0 .0 as f64)?;
    let [(Clock(a), x), (Clock(b), y)] = [pair[0], pair[1]];
    Some(TrackPos(
        x.0 + (y.0 - x.0) * (time.0 - a as f64) / (b - a).max(1) as f64,
    ))
}
/// Signal aspect based on clear blocks ahead of the governed block.
pub fn aspect(sections: &[Section], governed: SectionIndex, train: TrackPos) -> Option<u32> {
    let occupied = sections
        .partition_point(|s| s.track_pos <= train)
        .checked_sub(1)?;
    let values = &sections.get(governed.0)?.aspects;
    let gap = occupied.checked_sub(governed.0).unwrap_or(usize::MAX);
    Some(values.get(gap).or_else(|| values.last())?.0)
}
/// One car with signed local axle offsets.
#[derive(Clone, Debug)]
pub struct Car {
    /// Body length.
    pub length: Meters,
    /// Rear and front axle.
    pub axles: [Meters; 2],
    /// Optional local body file.
    pub object: String,
    /// Rotate body by half a turn.
    pub reversed: bool,
}
impl Car {
    /// Place the body along the bogie chord, even on changing secondary offsets.
    pub fn frame(
        &self,
        spline: &TrackSpline,
        rail: RailIndex,
        center: TrackPos,
        reverse: bool,
    ) -> Option<DMat4> {
        let point = |d: Meters| {
            let pos = TrackPos(center.0 + if reverse { -d.0 } else { d.0 });
            if rail.0 == 0 {
                Some(spline.follow(pos)?.world_position)
            } else {
                Some(spline.secondary_rail_at(rail, pos)?.world_position)
            }
        };
        let a = point(self.axles[0])?;
        let b = point(self.axles[1])?;
        let z = (b - a).try_normalize()?;
        let x = DVec3::Y.cross(z).try_normalize()?;
        let origin = (a + b) * 0.5 - z * (self.axles[0].0 + self.axles[1].0) * 0.5;
        let sign = if self.reversed { -1. } else { 1. };
        Some(DMat4::from_cols(
            (sign * x).extend(0.),
            z.cross(x).extend(0.),
            (sign * z).extend(0.),
            origin.extend(1.),
        ))
    }
}
/// Read #CAR and extensions.cfg. Missing train files give a six-car preview.
pub fn consist(dat: &str, cfg: &str) -> Vec<Car> {
    let lines = |s: &str| s.split(';').next().unwrap_or_default().trim().to_owned();
    let rows = dat
        .lines()
        .map(lines)
        .skip_while(|s| !s.eq_ignore_ascii_case("#car"))
        .skip(1)
        .take_while(|s| !s.starts_with('#'))
        .collect::<Vec<_>>();
    let number = |i: usize| {
        rows.get(i)
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|n| n.is_finite())
    };
    let count = (number(1).unwrap_or(6.) + number(3).unwrap_or(0.)).clamp(1., 256.) as usize;
    let len = number(4).unwrap_or(20.).clamp(1., 100.);
    let mut cars = vec![
        Car {
            length: Meters(len),
            axles: [Meters(-len * 0.4), Meters(len * 0.4)],
            object: String::new(),
            reversed: false
        };
        count
    ];
    let mut idx = None;
    let mut exterior = false;
    for line in cfg.lines().map(lines) {
        if line.starts_with('[') {
            let name = line.trim_matches(['[', ']']).to_lowercase();
            idx = name
                .strip_prefix("car")
                .and_then(|n| n.parse::<usize>().ok());
            exterior = name == "exterior";
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim();
        if exterior {
            if let Some(c) = k.trim().parse::<usize>().ok().and_then(|i| cars.get_mut(i)) {
                c.object = v.into()
            }
            continue;
        }
        let Some(car) = idx.and_then(|i| cars.get_mut(i)) else {
            continue;
        };
        match k.trim().to_lowercase().as_str() {
            "object" => car.object = v.into(),
            "length" => {
                if let Ok(l) = v.parse::<f64>() {
                    if (1.0..=100.).contains(&l) {
                        car.length = Meters(l);
                        if car.axles[1].0 == len * 0.4 {
                            car.axles = [Meters(-l * 0.4), Meters(l * 0.4)]
                        }
                    }
                }
            }
            "axles" => {
                if let Some((a, b)) = v.split_once(',') {
                    if let (Ok(x), Ok(y)) = (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
                        if y > x && x.is_finite() && y.is_finite() {
                            car.axles = [Meters(x), Meters(y)]
                        }
                    }
                }
            }
            "reversed" => car.reversed = v.eq_ignore_ascii_case("true") || v == "1",
            _ => {}
        }
    }
    cars
}
/// Travel instructions at a stop or speed point.
#[derive(Clone, Debug, PartialEq)]
pub struct Waypoint {
    /// Route mileage.
    pub pos: TrackPos,
    /// Outgoing rail.
    pub rail: RailIndex,
    /// Dwell.
    pub dwell: Clock,
    /// +1 or -1.
    pub direction: i8,
    /// Outgoing km/h.
    pub speed: SpeedKph,
    /// Speed when passing a Point, distinct from its outgoing target speed.
    pub passing_speed: SpeedKph,
    /// Acceleration and braking in km/h/s.
    pub rates: [f64; 2],
    /// Authored door side.
    pub doors: String,
    /// Pass-through point.
    pub point: bool,
}
impl Default for Waypoint {
    fn default() -> Self {
        Self {
            pos: TrackPos(0.),
            rail: RailIndex(0),
            dwell: Clock(0),
            direction: 1,
            speed: SpeedKph(60.),
            passing_speed: SpeedKph(0.),
            rates: [3., 3.],
            doors: "N".into(),
            point: false,
        }
    }
}
/// XML train control. RunInterval and PreTrain are equivalent keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceMode {
    /// Definition with a list of Stops or Points.
    #[default]
    Scripted,
    /// AI train following the player's timetable with a signed offset.
    RunInterval,
    /// Alternate spelling of RunInterval.
    PreTrain,
}
impl ServiceMode {
    /// XML name of the controlling element.
    pub fn key(self) -> &'static str {
        match self {
            Self::Scripted => "Definition",
            Self::RunInterval => "RunInterval",
            Self::PreTrain => "PreTrain",
        }
    }
}

/// Authored train definition with original XML retained for patching.
#[derive(Clone, Debug, Default)]
pub struct Service {
    /// Scripted or relative to the player's timetable.
    pub mode: ServiceMode,
    /// Delta to the player's timetable in interval mode.
    pub interval: Seconds,
    /// Player position window for spawning this service. End <= start disables the upper bound.
    pub appearance: [TrackPos; 2],
    /// Start time.
    pub start: Clock,
    /// Visibility duration.
    pub leave: Clock,
    /// Relative Train directory.
    pub directory: String,
    /// Consist reversal.
    pub reversed: bool,
    /// Ordered legs.
    pub stops: Vec<Waypoint>,
    source: String,
    ordinal: usize,
}
impl Service {
    /// Whether the player's location allows this scripted service to appear.
    pub fn can_appear(&self, player: TrackPos) -> bool {
        let [start, end] = self.appearance;
        self.mode != ServiceMode::Scripted || (player >= start && (end <= start || player <= end))
    }

    /// Check a draft before publishing a new companion. Keep legacy input
    /// readable even if a scripted service still needs endpoint repairs.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.directory.trim().is_empty() {
            return Err("Choose a train folder / 請選擇列車資料夾");
        }
        if self.mode != ServiceMode::Scripted {
            if !self.interval.is_finite() || !self.stops.is_empty() {
                return Err("Interval trains use seconds without waypoints / 班距列車只需設定秒數，請移除行車點");
            }
            return Ok(());
        }
        if self.stops.len() < 2 || self.stops[0].point || self.stops[self.stops.len() - 1].point {
            return Err("Add at least two waypoints with Stop at both ends / 至少需要兩個行車點，首尾必須停站");
        }
        if !self.appearance.iter().all(|x| x.is_finite())
            || self.stops.iter().any(|w| {
                !w.pos.is_finite()
                    || w.rail.0 > i32::MAX as u32
                    || [w.speed.0, w.rates[0], w.rates[1]]
                        .iter()
                        .any(|v| !v.is_finite() || *v < 0.)
                    || (w.point && !w.passing_speed.is_finite())
                    || (!w.point
                        && (!matches!(w.direction, -1 | 1)
                            || !(matches!(
                                w.doors.trim().to_ascii_lowercase().as_str(),
                                "l" | "left"
                                    | "r"
                                    | "right"
                                    | "n"
                                    | "none"
                                    | "neither"
                                    | "b"
                                    | "both"
                            ) || w.doors.trim().parse::<i32>().is_ok())))
            })
        {
            return Err("Check rail, doors (L/R/B/N), direction and speeds / 請檢查軌道、車門 (L/R/B/N)、方向及速度");
        }
        Ok(())
    }
    /// Evaluate the trapezoidal (or short triangular) velocity profile.
    pub fn sample(&self, time: Seconds) -> Option<(TrackPos, RailIndex, bool)> {
        let mut t = time.0 - self.start.0 as f64;
        if self.mode != ServiceMode::Scripted
            || t < 0.
            || self.leave.0 > 0 && t >= self.leave.0 as f64
        {
            return None;
        }
        let mut reverse = false;
        for (i, a) in self.stops.iter().enumerate() {
            if !a.point {
                reverse = a.direction < 0;
                t -= a.dwell.0 as f64;
            }
            let here = |pos| Some((pos, a.rail, reverse));
            if t <= 0. {
                return here(a.pos);
            }
            let b = self.stops.get(i + 1)?;
            let d = (b.pos.0 - a.pos.0).abs();
            if d == 0. {
                continue;
            }
            let acc = a.rates[0].max(0.01) / 3.6;
            let brake = b.rates[1].max(0.01) / 3.6;
            // Accelerate from the current Point's passing speed to the
            // outgoing target, then brake to the next Point's passing speed.
            let target = (a.speed.0 / 3.6).max(0.);
            if target <= 0. {
                return here(a.pos);
            }
            let pass = |w: &Waypoint| {
                if w.point {
                    (w.passing_speed.0 / 3.6).clamp(0., target)
                } else {
                    0.
                }
            };
            let (u, end) = (pass(a), pass(b));
            let ia = if a.rates[0] <= 0. { 0. } else { 1. / acc };
            let ib = if b.rates[1] <= 0. { 0. } else { 1. / brake };
            let v = target.min(((2. * d + ia * u * u + ib * end * end) / (ia + ib)).sqrt());
            // Infeasible short legs get a lower peak and clipped endpoints.
            let (u, end) = (u.min(v), end.min(v));
            let rise = (v - u) * ia;
            let fall = (v - end) * ib;
            let mut up = (u + v) * rise * 0.5;
            let down = (end + v) * fall * 0.5;
            let scale = (d / (up + down)).min(1.);
            let (rise, fall) = (rise * scale, fall * scale);
            up *= scale;
            let total = (d - up - down * scale).max(0.) / v + rise + fall;
            if t < total {
                let x = if t < rise {
                    t * (u + (v - u) * t / (2. * rise))
                } else if t > total - fall {
                    let remain = total - t;
                    d - remain * (end + (v - end) * remain / (2. * fall))
                } else {
                    up + v * (t - rise)
                };
                return here(TrackPos(a.pos.0 + (b.pos.0 - a.pos.0).signum() * x));
            }
            t -= total;
        }
        None
    }
}

fn child<'a, 'b>(n: roxmltree::Node<'a, 'b>, key: &str) -> Option<roxmltree::Node<'a, 'b>> {
    n.children()
        .find(|x| x.tag_name().name().eq_ignore_ascii_case(key))
}
fn field<'a>(n: roxmltree::Node<'a, '_>, key: &str) -> Option<&'a str> {
    child(n, key)?.text().map(str::trim)
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
fn tags(values: &[(&str, String)]) -> String {
    values
        .iter()
        .map(|(k, v)| format!("<{k}>{}</{k}>", escape(v)))
        .collect()
}
fn stop_fields(w: &Waypoint) -> Vec<(&'static str, String)> {
    let mut fields = vec![
        ("Decelerate", w.rates[1].to_string()),
        (
            if w.point { "Position" } else { "StopPosition" },
            w.pos.0.to_string(),
        ),
        ("Accelerate", w.rates[0].to_string()),
        ("TargetSpeed", w.speed.0.to_string()),
        ("Rail", w.rail.0.to_string()),
    ];
    if w.point {
        fields.push(("PassingSpeed", w.passing_speed.0.to_string()));
    } else {
        fields.extend([
            ("Doors", w.doors.clone()),
            ("StopTime", w.dwell.csv()),
            ("Direction", w.direction.to_string()),
        ]);
    }
    fields
}
fn stop_xml(w: &Waypoint) -> String {
    let k = if w.point { "Point" } else { "Stop" };
    format!("<{k}>{}</{k}>", tags(&stop_fields(w)))
}
fn update(
    xml: &str,
    node: roxmltree::Node<'_, '_>,
    before: &[(&str, String)],
    after: &[(&str, String)],
    edits: &mut Vec<(std::ops::Range<usize>, String)>,
) {
    if xml[node.range()].ends_with("/>") {
        let fields = before
            .iter()
            .zip(after)
            .filter(|(a, b)| a.1 != b.1)
            .map(|(_, b)| b.clone())
            .collect::<Vec<_>>();
        if !fields.is_empty() {
            let end = node.range().end;
            edits.push((
                end - 2..end,
                format!(">{}</{}>", tags(&fields), node.tag_name().name()),
            ));
        }
        return;
    }
    for ((_, old), (k, v)) in before.iter().zip(after) {
        if old == v {
            continue;
        }
        let target = if matches!(*k, "Position" | "StopPosition") {
            child(node, "StopPosition").or_else(|| child(node, "Position"))
        } else {
            child(node, k)
        };
        if let Some(target) = target {
            let name = target.tag_name().name();
            if let Some(t) = target.children().find(|n| n.is_text()) {
                edits.push((t.range(), escape(v)))
            } else {
                edits.push((target.range(), tags(&[(name, v.clone())])))
            }
        } else if let Some(i) = xml[node.range()].rfind("</") {
            let p = node.range().start + i;
            edits.push((p..p, tags(&[(k, v.clone())])))
        }
    }
}
impl Service {
    /// Read a single TFO, keeping original comments, namespaces and unknown elements.
    pub fn parse(xml: &str) -> Result<Self, String> {
        Self::parse_all(xml)?
            .into_iter()
            .next()
            .ok_or_else(|| "missing TrackFollowingObject".into())
    }
    /// Read every train in document order, retaining its location for lossless edits.
    pub fn parse_all(xml: &str) -> Result<Vec<Self>, String> {
        let doc = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
        let services: Vec<_> = doc
            .descendants()
            .filter(|n| n.has_tag_name("TrackFollowingObject"))
            .enumerate()
            .map(|(i, node)| Self::from_node(xml, i, node))
            .collect();
        if services.is_empty() {
            return Err("missing TrackFollowingObject".into());
        }
        Ok(services)
    }

    fn from_node(xml: &str, ordinal: usize, node: roxmltree::Node<'_, '_>) -> Self {
        let def = child(node, "Definition").unwrap_or(node);
        let train = child(node, "Train")
            .or_else(|| child(def, "Train"))
            .unwrap_or(node);
        // A Definition takes precedence over an interval in openBVE.
        let mode = if child(node, "Definition").is_some() {
            ServiceMode::Scripted
        } else if child(node, "RunInterval").is_some() {
            ServiceMode::RunInterval
        } else if child(node, "PreTrain").is_some() {
            ServiceMode::PreTrain
        } else {
            ServiceMode::Scripted
        };
        let number = |n, key| {
            field(n, key)
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|x| x.is_finite())
                .unwrap_or(0.)
        };
        let mut s = Self {
            mode,
            interval: Seconds(number(node, mode.key())),
            appearance: [
                TrackPos(number(def, "AppearanceStartPosition")),
                TrackPos(number(def, "AppearanceEndPosition")),
            ],
            start: field(def, "AppearanceTime")
                .and_then(Clock::parse)
                .unwrap_or_default(),
            leave: field(def, "LeaveTime")
                .and_then(Clock::parse)
                .unwrap_or_default(),
            directory: field(train, "Directory").unwrap_or_default().into(),
            reversed: field(train, "Reversed")
                .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1"),
            source: xml.into(),
            ordinal,
            ..Default::default()
        };
        if mode != ServiceMode::Scripted {
            return s;
        }
        for n in node
            .children()
            .filter(|n| n.has_tag_name("Stops") || n.has_tag_name("Points"))
            .flat_map(|n| n.children())
            .filter(|n| n.has_tag_name("Stop") || n.has_tag_name("Point"))
        {
            let num = |k, default| {
                field(n, k)
                    .and_then(|v| v.parse::<f64>().ok())
                    .filter(|x| x.is_finite())
                    .unwrap_or(default)
            };
            s.stops.push(Waypoint {
                pos: TrackPos(num("StopPosition", num("Position", 0.))),
                rail: RailIndex(num("Rail", 0.) as u32),
                dwell: field(n, "StopTime")
                    .and_then(Clock::parse)
                    .unwrap_or_default(),
                direction: if field(n, "Direction").is_some_and(|v| v.eq_ignore_ascii_case("R"))
                    || num("Direction", 1.) < 0.
                {
                    -1
                } else {
                    1
                },
                passing_speed: SpeedKph(num("PassingSpeed", 0.)),
                speed: SpeedKph(num("TargetSpeed", 0.)),
                rates: [num("Accelerate", 0.), num("Decelerate", 0.)],
                doors: field(n, "Doors").unwrap_or("N").into(),
                point: n.has_tag_name("Point"),
            });
        }
        s
    }
    fn definition(&self) -> [(&'static str, String); 4] {
        [
            ("AppearanceStartPosition", self.appearance[0].0.to_string()),
            ("AppearanceEndPosition", self.appearance[1].0.to_string()),
            ("AppearanceTime", self.start.csv()),
            ("LeaveTime", self.leave.csv()),
        ]
    }
    fn train(&self) -> [(&'static str, String); 2] {
        [
            ("Directory", self.directory.clone()),
            ("Reversed", self.reversed.to_string()),
        ]
    }
    /// A detached copy may use a different XML schema without destroying
    /// unrecognised fields in the original service.
    pub fn detached(&self) -> bool {
        self.source.is_empty()
    }

    /// Make this a new standalone service without duplicating its XML siblings.
    pub fn detach(&mut self) {
        self.source.clear();
        self.ordinal = 0;
    }

    /// Rewrite only edited ranges or produce a new native XML envelope.
    pub fn xml(&self) -> String {
        let xml = &self.source;
        if let Ok(doc) = roxmltree::Document::parse(xml) {
            let mut edits = Vec::new();
            let Some(root) = doc
                .descendants()
                .filter(|n| n.has_tag_name("TrackFollowingObject"))
                .nth(self.ordinal)
            else {
                return xml.clone();
            };
            let old = Self::from_node(xml, self.ordinal, root);
            let def = child(root, "Definition");
            let train = child(root, "Train").or_else(|| def.and_then(|d| child(d, "Train")));
            let groups: Vec<_> = root
                .children()
                .filter(|n| n.has_tag_name("Stops") || n.has_tag_name("Points"))
                .collect();
            if self.mode != ServiceMode::Scripted && self.mode == old.mode {
                update(
                    xml,
                    root,
                    &[(old.mode.key(), old.interval.to_string())],
                    &[(self.mode.key(), self.interval.to_string())],
                    &mut edits,
                );
            }
            if let Some(i) = xml[root.range()].rfind("</") {
                let p = root.range().start + i;
                if def.is_none()
                    && self.mode == ServiceMode::Scripted
                    && (old.definition() != self.definition() || old.stops != self.stops)
                {
                    edits.push((
                        p..p,
                        format!("<Definition>{}</Definition>", tags(&self.definition())),
                    ));
                }
                if train.is_none() && old.train() != self.train() {
                    edits.push((p..p, format!("<Train>{}</Train>", tags(&self.train()))));
                }
                if groups.is_empty() && old.stops != self.stops {
                    edits.push((
                        p..p,
                        format!(
                            "<Stops>{}</Stops>",
                            self.stops.iter().map(stop_xml).collect::<String>()
                        ),
                    ));
                }
            }
            let mut cursor = 0usize;
            for n in [def, train]
                .into_iter()
                .flatten()
                .chain(groups.iter().copied())
            {
                match n.tag_name().name() {
                    "Definition" => {
                        update(xml, n, &old.definition(), &self.definition(), &mut edits)
                    }
                    "Train" => update(xml, n, &old.train(), &self.train(), &mut edits),
                    "Stops" | "Points" => {
                        for node in n
                            .children()
                            .filter(|x| x.has_tag_name("Stop") || x.has_tag_name("Point"))
                        {
                            let i = cursor;
                            cursor += 1;
                            match (old.stops.get(i), self.stops.get(i)) {
                                (Some(a), Some(b)) if a.point == b.point => {
                                    update(xml, node, &stop_fields(a), &stop_fields(b), &mut edits)
                                }
                                (_, Some(b)) => edits.push((node.range(), stop_xml(b))),
                                _ => edits.push((node.range(), String::new())),
                            }
                        }
                        if groups.last() == Some(&n) && self.stops.len() > old.stops.len() {
                            let tail = self
                                .stops
                                .iter()
                                .skip(old.stops.len())
                                .map(stop_xml)
                                .collect::<String>();
                            if let Some(i) = xml[n.range()].rfind("</") {
                                let p = n.range().start + i;
                                edits.push((p..p, tail))
                            } else {
                                let key = n.tag_name().name();
                                edits.push((n.range(), format!("<{key}>{tail}</{key}>")))
                            }
                        }
                    }
                    _ => {}
                }
            }
            edits.sort_by_key(|(r, _)| r.start);
            let mut out = xml.clone();
            for (range, s) in edits.into_iter().rev() {
                out.replace_range(range, &s)
            }
            return out;
        }
        if self.mode != ServiceMode::Scripted {
            return format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<openBVE><TrackFollowingObject>{}<Train>{}</Train></TrackFollowingObject></openBVE>\n",tags(&[(self.mode.key(),self.interval.to_string())]),tags(&self.train()));
        }
        format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<openBVE><TrackFollowingObject><Definition>{}</Definition><Train>{}</Train><Stops>{}</Stops></TrackFollowingObject></openBVE>\n",tags(&self.definition()),tags(&self.train()),self.stops.iter().map(stop_xml).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scripted_points_and_intervals_patch_only_selected_values() -> Result<(), String> {
        let xml = "<openBVE><TrackFollowingObject><PreTrain>+30</PreTrain><Train><Directory>EMU</Directory></Train></TrackFollowingObject><!--retain--><TrackFollowingObject><Definition><AppearanceStartPosition>12</AppearanceStartPosition><AppearanceEndPosition>80</AppearanceEndPosition></Definition><Train><Directory>A</Directory></Train><Stops><Stop><Direction>R</Direction></Stop></Stops><Points><Point><StopPosition>8</StopPosition><PassingSpeed>30</PassingSpeed><TargetSpeed>45</TargetSpeed><!--keep--></Point><Stop/></Points></TrackFollowingObject></openBVE>";
        let mut services = Service::parse_all(xml)?;
        let s = &mut services[0];
        assert_eq!(s.mode, ServiceMode::PreTrain);
        assert_eq!(s.xml(), xml);
        s.interval = Seconds(45.5);
        assert_eq!(s.xml(), xml.replace("+30", "45.5"));
        let s = &mut services[1];
        assert_eq!(s.stops[0].direction, -1);
        assert!(!s.can_appear(TrackPos(81.)));
        assert!(!s.can_appear(TrackPos(11.)));
        assert!(s.can_appear(TrackPos(80.)));
        s.appearance[1] = TrackPos(90.);
        s.stops[1].pos = TrackPos(9.);
        s.stops[1].passing_speed = SpeedKph(22.);
        assert_eq!(
            s.xml(),
            xml.replace(">8<", ">9<")
                .replace(">30<", ">22<")
                .replace(">80<", ">90<")
        );
        Ok(())
    }
    #[test]
    fn clock_traffic_and_xml() -> Result<(), String> {
        assert_eq!(
            Clock::parse("18.5930").ok_or("time")?.shift(45).csv(),
            "19.0015"
        );
        assert_eq!(Clock::parse("25:02:03"), Some(Clock(90123)));
        assert_eq!(Clock::parse("1.6060"), None);
        assert_eq!(Clock::parse("1::30"), None);
        let mut empty=Service::parse("<openBVE><TrackFollowingObject><Definition/><Train/><Stops/></TrackFollowingObject><Other><Train/></Other></openBVE>")?;
        empty.start = Clock(90);
        empty.directory = "A & B".into();
        empty.stops.push(Waypoint::default());
        let changed = empty.xml();
        assert!(changed.contains("<Other><Train/></Other>"));
        let decoded = Service::parse(&changed)?;
        assert_eq!(decoded.directory, empty.directory);
        assert_eq!(decoded.start, empty.start);
        assert_eq!(decoded.stops, empty.stops);
        let xml="<openBVE><TrackFollowingObject><Definition><AppearanceTime>00.0000</AppearanceTime></Definition><Train><Directory>A</Directory></Train><!-- keep --><Stops><Stop><Position>0</Position><Rail>12</Rail><Accelerate>3.6</Accelerate><TargetSpeed>36</TargetSpeed></Stop><Stop><StopPosition>100</StopPosition><Decelerate>3.6</Decelerate></Stop></Stops></TrackFollowingObject></openBVE>";
        let mut s = Service::parse(xml)?;
        assert_eq!(s.xml(), xml);
        assert_eq!(
            s.sample(Seconds(10.)),
            Some((TrackPos(50.), RailIndex(12), false))
        );
        s.stops[0].rail = RailIndex(10002);
        assert_eq!(s.xml(), xml.replace(">12<", ">10002<"));
        let doc=crate::RouteDocument::from_text("traffic.csv","Train.Folder Test\nTrain.Interval 90\nWith Track\n0,.Section 0;1;2,.RailStart 12;4;0,.Curve 300,.PreTrain 18.0000\n50,.Section 0;1;2\n100,.PreTrain 18.0100,.Pitch 0").map_err(|e|e.to_string())?;
        let idx = doc.index();
        assert_eq!(idx.traffic.len(), 4);
        let p = preceding(
            &[(Clock(0), TrackPos(0.)), (Clock(60), TrackPos(100.))],
            Seconds(30.),
        )
        .ok_or("no position")?;
        assert_eq!(aspect(&idx.sections, SectionIndex(0), p), Some(1));
        assert_eq!(aspect(&idx.sections, SectionIndex(1), p), Some(0));
        let cars = consist(
            "#CAR\n40\n2\n40\n1\n19",
            "[Car0]\nLength=22\nAxles=-8,8\nObject=a.x\nReversed=true",
        );
        assert_eq!(cars.len(), 3);
        assert_eq!(cars[0].length.0, 22.);
        let spline = idx
            .integrate(crate::IntegrationOptions::new(
                TrackPos(0.),
                idx.extent(),
                Meters(5.),
            ))
            .map_err(|e| e.to_string())?;
        let world = cars[0]
            .frame(&spline, RailIndex(12), p, false)
            .ok_or("no car")?;
        assert!(world.z_axis.z < 0. && world.w_axis.x > 4.);
        Ok(())
    }
}
