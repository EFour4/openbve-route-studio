//! Typed timetable and train-service operations for the shared MCP session.
use super::*;
use crate::app::timetable::{estimate, generate_pretrain, next_xml_name, shift, Table};
use bve_core::{
    traffic::{Service, ServiceMode, Waypoint},
    SpeedKph,
};
use serde::Deserialize;
use serde_json::Map;

fn service_json(s: &Service) -> Value {
    if s.mode != ServiceMode::Scripted {
        return json!({"mode":s.mode, "interval_seconds":s.interval.0, "directory":s.directory, "reversed":s.reversed});
    }
    let stops = s
        .stops
        .iter()
        .map(|w| {
            let mut row = json!({"track_pos":w.pos.0, "rail":w.rail.0, "speed_kph":w.speed.0,
            "acceleration":w.rates[0],"braking":w.rates[1],"point":w.point});
            if w.point {
                row["passing_speed_kph"] = json!(w.passing_speed.0);
            } else {
                row["dwell"] = json!(w.dwell.display());
                row["doors"] = json!(w.doors);
                row["direction"] = json!(w.direction);
            }
            row
        })
        .collect::<Vec<_>>();
    json!({
        "mode":s.mode, "appearance_start_m":s.appearance[0].0, "appearance_end_m":s.appearance[1].0,
        "directory": s.directory, "start": s.start.display(), "duration": s.leave.display(),
        "reversed": s.reversed, "stops": stops,
    })
}

fn overview(doc: &RouteDocument, table: &Table) -> Value {
    let i = doc.index();
    let stations = i.stations.iter().map(|s| {
        json!({
            "node_id": s.origin.node.0, "track_pos": s.track_pos.0, "name": s.name,
            "arrival": s.arrival_time, "departure": s.departure_time, "doors": s.doors,
            "pass_alarm": s.pass_alarm, "forced_red": s.forced_red_signal, "system": s.system,
            "arrival_sound": s.arrival_sound, "departure_sound": s.departure_sound,
            "dwell_seconds": s.stop_duration.map(|v| v.0),
            "passenger_ratio": s.passenger_ratio.map(|v| v.0), "timetable_index": s.timetable_index,
        })
    }).collect::<Vec<_>>();
    let stops = i.stops.iter().map(|s| {
        json!({
            "node_id": s.origin.node.0, "track_pos": s.track_pos.0, "direction": s.direction,
            "cars": s.cars, "before_m": s.backward_tolerance.0, "beyond_m": s.forward_tolerance.0,
        })
    }).collect::<Vec<_>>();
    let directives = i
        .traffic
        .iter()
        .map(|d| {
            json!({
                "node_id": d.origin.node.0, "track_pos": d.position.0,
                "name": d.name, "values": d.values,
            })
        })
        .collect::<Vec<_>>();
    let services = table
        .services
        .iter()
        .enumerate()
        .map(|(index, (node, path, service))| {
            json!({
                "service_index": index, "node_id": node.map(|n|n.0),
                "reference": path, "service": service_json(service),
            })
        })
        .collect::<Vec<_>>();
    json!({"stations": stations, "stops": stops, "directives": directives, "services": services})
}

fn safe_path(path: &str) -> bool {
    bve_core::traffic::check_sound_path(path).is_ok()
}
fn clock(s: &str) -> Result<Clock> {
    Clock::parse(s)
        .filter(|_| !s.trim().is_empty())
        .context("expected a valid time")
}
fn pos(p: f64, doc: &RouteDocument) -> Result<TrackPos> {
    ensure!(
        (0.0..=doc.index().extent().0).contains(&p),
        "track_pos outside route"
    );
    Ok(TrackPos(p))
}
fn field(key: &str, v: &Value, unit: f64) -> Result<String> {
    let mut s = match v {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.trim().to_owned(),
        Value::Bool(b) if matches!(key, "pass_alarm" | "forced_red") => u8::from(*b).to_string(),
        _ => bail!("invalid {key}"),
    };
    ensure!(
        s.len() <= 1024
            && !s.chars().any(char::is_control)
            && !s.contains(['$', ',', ';', '；', '"']),
        "invalid characters in {key}"
    );
    let mut depth = 0;
    for c in s.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        ensure!(depth >= 0, "unbalanced {key}")
    }
    ensure!(depth == 0, "unbalanced {key}");
    match key {
        "arrival" | "departure" | "time" => {
            if key != "time" && matches!(s.as_str(), "" | "S" | "B" | "P" | "T" | "=") {
                return Ok(s);
            }
            let (prefix, token) = s
                .split_once(':')
                .filter(|(p, _)| key != "time" && matches!(*p, "S" | "T" | "C"))
                .map_or(("", s.as_str()), |(p, t)| (&s[..p.len() + 1], t));
            s = format!("{prefix}{}", clock(token)?.csv());
        }
        "path" | "arrival_sound" | "departure_sound" => ensure!(
            (key != "path" && s.is_empty()) || safe_path(&s),
            "expected relative path"
        ),
        "name" => ensure!(
            !s.is_empty() && !s.starts_with('('),
            "empty or ambiguous station name"
        ),
        "doors" => ensure!(
            matches!(s.as_str(), "L" | "R" | "B" | "N" | "-1" | "0" | "1"),
            "invalid doors"
        ),
        "pass_alarm" | "forced_red" => ensure!(s == "0" || s == "1", "expected 0 or 1"),
        "direction" => ensure!(matches!(s.as_str(), "-1" | "0" | "1"), "invalid direction"),
        "cars" => {
            s.parse::<u16>()?;
        }
        "timetable_index" => {
            s.parse::<u32>()?;
        }
        "seconds" => {
            s.parse::<i64>()?;
        }
        "before_m" | "beyond_m" | "dwell_seconds" | "passenger_ratio" => {
            let n = s.parse::<f64>()?;
            ensure!(n.is_finite() && n >= 0., "expected nonnegative {key}");
            if key.ends_with("_m") {
                ensure!((n / unit).is_finite(), "invalid distance");
                s = (n / unit).to_string();
            }
        }
        _ => {}
    }
    Ok(s)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    action: String,
    #[serde(default)]
    kind: String,
    node_id: Option<u64>,
    track_pos: Option<f64>,
    texture_index: Option<u32>,
    interval_index: Option<usize>,
    start_index: Option<usize>,
    seconds: Option<i64>,
    #[serde(default)]
    fields: Map<String, Value>,
}
fn schedule(doc: &RouteDocument, a: &Value, now: Clock) -> Result<(RouteDocument, Vec<CstNodeId>)> {
    let edits: Vec<Edit> = serde_json::from_value(a["edits"].clone())?;
    ensure!(
        !edits.is_empty() && edits.len() <= 1024,
        "expected 1..1024 edits"
    );
    let mut next = doc.clone();
    let mut moved = Vec::new();
    let mut ops = Vec::new();
    let mut relocations = Vec::new();
    // Group ordinary field updates into a single reindex. Computed actions must
    // use any changes already made in this batch (including moves and inserts).
    let flush = |next: &mut RouteDocument,
                 moved: &mut Vec<CstNodeId>,
                 ops: &mut Vec<Patch>,
                 relocations: &mut Vec<(CstNodeId, TrackPos)>|
     -> Result<()> {
        moved.extend(ops.iter().filter_map(|op| match op {
            Patch::Delete(id) => Some(*id),
            _ => None,
        }));
        if !ops.is_empty() {
            next.batch(ops)?;
            ops.clear();
        }
        for (id, p) in relocations.drain(..) {
            next.relocate_command(id, p)?;
            moved.push(id);
        }
        Ok(())
    };
    let unit = doc
        .index()
        .options
        .units_of_length
        .last()
        .copied()
        .unwrap_or(1.);
    for e in edits {
        if matches!(
            e.action.as_str(),
            "shift" | "estimate" | "generate_pretrain"
        ) {
            ensure!(
                e.kind.is_empty()
                    && e.node_id.is_none()
                    && e.track_pos.is_none()
                    && e.fields.is_empty()
                    && e.texture_index.is_none()
                    && e.interval_index.is_none(),
                "unexpected fields for {}",
                e.action
            );
            ensure!(
                e.action == "shift" || e.start_index.is_none(),
                "start_index only applies to shift"
            );
            let offset = e.seconds.unwrap_or_default();
            ensure!(
                (-86_400_000..=86_400_000).contains(&offset),
                "invalid shift"
            );
            flush(&mut next, &mut moved, &mut ops, &mut relocations)?;
            let idx = next.index();
            ops.extend(match e.action.as_str() {
                "shift" => {
                    let start = e.start_index.unwrap_or(0);
                    ensure!(start < idx.stations.len(), "unknown station index");
                    shift(idx, start, e.seconds.context("seconds")?)
                }
                "estimate" => {
                    ensure!(e.seconds.is_none(), "unexpected seconds");
                    estimate(idx, now)
                }
                _ => generate_pretrain(idx, e.seconds.context("seconds")?),
            });
            flush(&mut next, &mut moved, &mut ops, &mut relocations)?;
            continue;
        }
        let idx = next.index();
        ensure!(
            e.start_index.is_none() && e.seconds.is_none(),
            "unexpected shift parameters"
        );
        let insert = e.action == "insert";
        ensure!(
            insert || matches!(e.action.as_str(), "update" | "delete"),
            "expected insert/update/delete"
        );
        ensure!(
            insert == e.node_id.is_none(),
            "node_id required except when inserting"
        );
        let kind = e.kind.as_str();
        let track = matches!(kind, "station" | "stop" | "pretrain");
        ensure!(track || e.track_pos.is_none(), "not a track directive");
        ensure!(
            e.texture_index.is_none() || insert && matches!(kind, "day" | "night"),
            "texture_index is for new day/night entries"
        );
        ensure!(
            e.interval_index.is_none() || kind == "interval" && e.action == "update",
            "interval_index only applies when updating Train.Interval"
        );
        let node = e.node_id.map(CstNodeId);
        let mut short = false;
        let mut prior_time = None;
        if let Some(id) = node {
            if matches!(kind, "station" | "stop") {
                let cmd = idx.command_at(id).context("unknown command")?;
                ensure!(
                    idx.commands.iter().filter(|c| c.origin.node == id).count() == 1,
                    "ambiguous command in multiple includes"
                );
                let correct = match kind {
                    "station" => matches!(cmd.kind, bve_core::RouteCommandKind::Station(_)),
                    _ => matches!(cmd.kind, bve_core::RouteCommandKind::Stop(_)),
                };
                ensure!(correct, "wrong command kind");
                let raw = next
                    .file(cmd.origin.span.file)
                    .and_then(|f| f.expr(id))
                    .context("source")?
                    .raw();
                short = bve_core::parse_invocation(raw)
                    .is_some_and(|inv| inv.name.to_ascii_lowercase().ends_with(".station"));
            } else {
                let mut matches = idx.traffic.iter().filter(|d| d.origin.node == id);
                let d = matches.next().context("unknown traffic directive")?;
                ensure!(matches.next().is_none(), "ambiguous traffic source");
                let correct = match kind {
                    "folder" => d.name == "train.folder",
                    "interval" => d.name == "train.interval",
                    "pretrain" => d.name == "track.pretrain",
                    "day" | "night" => {
                        d.name.contains("timetable") && d.name.ends_with(&format!(".{kind}"))
                    }
                    _ => false,
                };
                ensure!(correct, "wrong traffic kind");
                if let Some(i) = e.interval_index {
                    ensure!(i < d.values.len(), "interval_index out of range");
                }
                prior_time = d.values.first();
            }
            if e.action == "delete" {
                ensure!(
                    e.fields.is_empty() && e.track_pos.is_none(),
                    "unexpected delete fields"
                );
                ops.push(Patch::Delete(id));
                continue;
            }
        }
        let slots: &[&str] = match kind {
            "station" if short => &[
                "name",
                "arrival",
                "departure",
                "forced_red",
                "system",
                "departure_sound",
            ],
            "station" => &[
                "name",
                "arrival",
                "departure",
                "pass_alarm",
                "doors",
                "forced_red",
                "system",
                "arrival_sound",
                "dwell_seconds",
                "passenger_ratio",
                "departure_sound",
                "timetable_index",
            ],
            "stop" => &["direction", "before_m", "beyond_m", "cars"],
            "pretrain" => &["time"],
            "day" | "night" | "folder" => &["path"],
            "interval" => &["seconds"],
            _ => bail!("unknown timetable kind"),
        };
        let mut args = vec![String::new(); slots.len()];
        if kind == "stop" {
            args = vec![
                "0".into(),
                (5. / unit).to_string(),
                (5. / unit).to_string(),
                "0".into(),
            ];
        }
        let at = e.track_pos.map(|p| pos(p, doc)).transpose()?;
        for (key, value) in &e.fields {
            let i = slots
                .iter()
                .position(|&k| k == key)
                .with_context(|| format!("unknown {kind} field: {key}"))?;
            args[i] = field(key, value, unit)?;
            if let Some(id) = node.filter(|_| kind != "pretrain" || at.is_none()) {
                ops.push(Patch::Set(
                    id,
                    e.interval_index.unwrap_or(i),
                    args[i].clone(),
                ));
            }
        }
        if let Some(id) = node {
            ensure!(!e.fields.is_empty() || at.is_some(), "empty update");
            if let Some(p) = at {
                if kind == "pretrain" {
                    let v = if args[0].is_empty() {
                        clock(prior_time.context("missing time")?)?.csv()
                    } else {
                        args[0].clone()
                    };
                    ops.push(Patch::Delete(id));
                    ops.push(Patch::Insert(Some(p), format!("Track.PreTrain {v}")));
                } else {
                    relocations.push((id, p));
                }
            }
        } else {
            ensure!(!track || at.is_some(), "track_pos required");
            ensure!(!args[0].is_empty(), "missing {}", slots[0]);
            let command = match kind {
                "station" => "Track.Sta".into(),
                "stop" => "Track.Stop".into(),
                "pretrain" => "Track.PreTrain".into(),
                "folder" => "Train.Folder".into(),
                "interval" => "Train.Interval".into(),
                _ => format!(
                    "Train.Timetable({}).{}",
                    e.texture_index.unwrap_or(0),
                    if kind == "day" { "Day" } else { "Night" }
                ),
            };
            ops.push(Patch::Insert(at, format!("{command} {}", args.join(";"))));
        }
    }
    flush(&mut next, &mut moved, &mut ops, &mut relocations)?;
    Ok((next, moved))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TrainEdit {
    mode: Option<ServiceMode>,
    interval_seconds: Option<f64>,
    appearance_start_m: Option<f64>,
    appearance_end_m: Option<f64>,
    start: Option<String>,
    duration: Option<String>,
    directory: Option<String>,
    reversed: Option<bool>,
    stops: Option<Vec<StopEdit>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StopEdit {
    track_pos: f64,
    rail: Option<u32>,
    dwell: Option<String>,
    doors: Option<String>,
    direction: Option<i8>,
    speed_kph: Option<f64>,
    passing_speed_kph: Option<f64>,
    acceleration: Option<f64>,
    braking: Option<f64>,
    point: Option<bool>,
}
impl StopEdit {
    fn waypoint(self, doc: &RouteDocument) -> Result<Waypoint> {
        let mut w = Waypoint {
            pos: pos(self.track_pos, doc)?,
            rail: RailIndex(self.rail.unwrap_or(0)),
            direction: self.direction.unwrap_or(1),
            point: self.point.unwrap_or(false),
            ..Default::default()
        };
        if let Some(speed) = self.passing_speed_kph {
            ensure!(w.point, "passing_speed_kph is only valid for Point");
            w.passing_speed = SpeedKph(speed);
        }
        ensure!(
            !w.point || (self.dwell.is_none() && self.direction.is_none() && self.doors.is_none()),
            "dwell, doors and direction are Stop fields"
        );
        if let Some(side) = self.doors {
            w.doors = side;
        }
        if let Some(s) = self.dwell {
            w.dwell = clock(&s)?;
        }
        if let Some(v) = self.speed_kph {
            w.speed = SpeedKph(v);
        }
        if let Some(v) = self.acceleration {
            w.rates[0] = v;
        }
        if let Some(v) = self.braking {
            w.rates[1] = v;
        }
        ensure!(
            matches!(w.direction, -1 | 1)
                && [w.speed.0, w.rates[0], w.rates[1]]
                    .iter()
                    .all(|&v| v >= 0. && v.is_finite()),
            "invalid movement"
        );
        Ok(w)
    }
}
struct Change {
    next: RouteDocument,
    moved: Vec<CstNodeId>,
    companion: Option<(String, String)>,
    details: Value,
}
fn service_edit(h: &crate::edits::History, table: &Table, a: &Value) -> Result<Change> {
    let action = text(a, "action")?;
    let index = a["service_index"]
        .as_u64()
        .map(usize::try_from)
        .transpose()?;
    ensure!(
        (action == "insert") == index.is_none(),
        "service_index required except for insert"
    );
    let original = index
        .map(|i| table.services.get(i).context("unknown service"))
        .transpose()?;
    let mut next = h.doc.clone();
    let mut source = original.and_then(|s| s.0);
    if let Some(node) = source {
        ensure!(
            h.doc
                .index()
                .traffic
                .iter()
                .filter(|d| d.origin.node == node)
                .count()
                == 1,
            "ambiguous XML reference"
        );
    }
    if action == "remove_reference" {
        ensure!(
            a.get("service").is_none(),
            "remove_reference takes only service_index"
        );
        let node = source.context("no route XML reference")?;
        next.batch(&[Patch::Delete(node)])?;
        return Ok(Change {
            next,
            moved: vec![node],
            companion: None,
            details: json!({"removed_services":table.services.iter().filter(|s|s.0==source).count()}),
        });
    }
    ensure!(
        matches!(action, "insert" | "update" | "duplicate"),
        "unknown service action"
    );
    let mut draft = original.map(|s| s.2.clone()).unwrap_or_default();
    if action == "duplicate" {
        draft.detach();
        source = None;
    }
    let before = service_json(&draft);
    let changes: TrainEdit =
        serde_json::from_value(a.get("service").cloned().unwrap_or(json!({})))?;
    if let Some(mode) = changes.mode {
        ensure!(
            draft.mode == mode || action != "update",
            "Use insert or duplicate to change the XML service mode"
        );
        if mode != draft.mode {
            draft.mode = mode;
            if mode != ServiceMode::Scripted {
                draft.stops.clear();
            }
        }
    }
    if draft.mode == ServiceMode::Scripted {
        ensure!(
            changes.interval_seconds.is_none(),
            "interval_seconds only applies to run_interval or pre_train"
        );
        if let Some(start) = changes.appearance_start_m {
            draft.appearance[0] = TrackPos(start);
        }
        if let Some(end) = changes.appearance_end_m {
            draft.appearance[1] = TrackPos(end);
        }
    } else {
        ensure!(
            changes.start.is_none()
                && changes.duration.is_none()
                && changes.appearance_start_m.is_none()
                && changes.appearance_end_m.is_none()
                && changes.stops.is_none(),
            "Interval trains use interval_seconds instead of a Definition or waypoints"
        );
        if let Some(seconds) = changes.interval_seconds {
            draft.interval = bve_core::Seconds(seconds);
        }
    }
    if let Some(path) = changes.directory {
        ensure!(
            draft.directory == path || safe_path(&path),
            "relative train directory expected"
        );
        draft.directory = path;
    }
    if let Some(t) = changes.start {
        draft.start = clock(&t)?;
    }
    if let Some(t) = changes.duration {
        draft.leave = clock(&t)?;
    }
    if let Some(v) = changes.reversed {
        draft.reversed = v;
    }
    if let Some(stops) = changes.stops {
        draft.stops = stops
            .into_iter()
            .map(|s| s.waypoint(&h.doc))
            .collect::<Result<Vec<_>>>()?;
    }
    draft.validate().map_err(anyhow::Error::msg)?;
    let after = service_json(&draft);
    let details = json!({"before":before,"after":after});
    if action == "update" && before == after {
        return Ok(Change {
            next,
            moved: vec![],
            companion: None,
            details,
        });
    }
    let ordinal = match (index, source) {
        (Some(i), Some(_)) => table.services[..i].iter().filter(|s| s.0 == source).count(),
        _ => 0,
    };
    let xml = draft.xml();
    let parsed = Service::parse_all(&xml).map_err(anyhow::Error::msg)?;
    ensure!(
        parsed.get(ordinal).map(service_json).as_ref() == Some(&after),
        "XML round-trip failed"
    );
    let name = next_xml_name(&h.doc, &h.companions);
    let patch = if let Some(id) = source {
        Patch::Set(id, 0, name.clone())
    } else {
        Patch::Insert(None, format!("Route.TfoXML {name}"))
    };
    next.batch(&[patch])?;
    ensure!(
        next.index()
            .traffic
            .iter()
            .any(|d| d.name.ends_with(".tfoxml") && d.values.first() == Some(&name)),
        "missing XML reference"
    );
    Ok(Change {
        next,
        moved: vec![],
        companion: Some((name, xml)),
        details,
    })
}
impl EditorApp {
    pub(super) fn traffic_operation(&mut self, name: &str, a: &Value) -> Result<Value> {
        if name == "get_timetable" {
            return Ok(overview(&self.loaded()?.history.doc, &self.studio.table));
        }
        self.require_idle()?;
        let h = &self.loaded()?.history;
        let change = match name {
            "edit_timetable" => {
                let (next, moved) = schedule(&h.doc, a, Clock(self.studio.time as u32))?;
                Change {
                    next,
                    moved,
                    companion: None,
                    details: Value::Null,
                }
            }
            "edit_train_service" => service_edit(h, &self.studio.table, a)?,
            _ => bail!("unknown timetable tool"),
        };
        let dry = a["dry_run"].as_bool().unwrap_or(true);
        let diff = h.preview(change.next.clone(), &change.moved)?;
        let scene = RouteScene::build(&change.next)?;
        if !dry && !diff.is_empty() {
            let h = &mut self.route.as_mut().context("route")?.history;
            h.transaction(change.next, None, &change.moved)?;
            if let Some((name, xml)) = change.companion {
                h.companions.insert(name, xml);
            }
            self.present(scene, None);
        }
        Ok(json!({"dry_run":dry,"changed":!diff.is_empty(),"diff":diff,"service":change.details}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edits::History;
    #[test]
    fn timetable_batch_targets_declared_fields_and_undo_restores_route() -> Result<()> {
        let src = "With Track\r\n0,.Sta A;12.0000;12.0010;0;L;0;0;;20;100\r\n10,.Stop 0;5;5;0\r\n100,.Pitch 0\r\n";
        let mut h = History::new(RouteDocument::from_text("demo.csv", src)?);
        let read = overview(&h.doc, &Table::default());
        let station = &read["stations"][0]["node_id"];
        let stop = &read["stops"][0]["node_id"];
        let v = json!({"edits":[
        {"action":"update","kind":"station","node_id":station,"fields":{"name":"Central","departure":"12:03:10","dwell_seconds":30}},
        {"action":"update","kind":"stop","node_id":stop,"track_pos":25,"fields":{"cars":9,"direction":-1}},
        {"action":"insert","kind":"pretrain","track_pos":50,"fields":{"time":"12:10:15"}},
        {"action":"insert","kind":"day","texture_index":3,"fields":{"path":"schedule.png"}}
        ]});
        let (next, moved) = schedule(&h.doc, &v, Clock(0))?;
        assert!(!h.preview(next.clone(), &moved)?.is_empty());
        assert_eq!(h.doc.render_root(), src);
        h.transaction(next, None, &moved)?;
        assert_eq!(h.doc.index().stations[0].departure_time, "12.0310");
        assert_eq!(h.doc.index().stops[0].track_pos, TrackPos(25.));
        assert_eq!(h.doc.index().stops[0].cars, 9);
        assert!(h
            .doc
            .render_root()
            .contains("Train.Timetable(3).Day schedule.png"));
        h.step(false, None)?;
        assert_eq!(h.doc.render_root(), src);
        for invalid in [
            json!({"kind":"station","action":"update","node_id":stop,"fields":{"name":"Wrong"}}),
            json!({"kind":"station","action":"update","node_id":station,"fields":{"name":"bad,.Pitch 1"}}),
            json!({"kind":"stop","action":"delete","node_id":station}),
            json!({"kind":"day","action":"insert","fields":{"path":"../file.png"}}),
        ] {
            assert!(schedule(&h.doc, &json!({"edits":[invalid]}), Clock(0)).is_err());
        }
        Ok(())
    }
    #[test]
    fn arithmetic_reads_prior_batch_edits_and_interval_slot() -> Result<()> {
        let src = "Train.Interval 60;120\nWith Track\n0,.Sta A;10.0000;10.0010\n100,.Pitch 0\n";
        let doc = RouteDocument::from_text("demo.csv", src)?;
        let interval = doc.index().traffic[0].origin.node.0;
        let edits = json!({"edits": [
            {"action":"update","kind":"interval","node_id":interval,"interval_index":1,"fields":{"seconds":180}},
            {"action":"shift","seconds":60},
            {"action":"shift","seconds":90},
            {"action":"generate_pretrain","seconds":-30}
        ]});
        let (next, _) = schedule(&doc, &edits, Clock(0))?;
        assert!(next.render_root().contains("Train.Interval 60;180"));
        assert_eq!(next.index().stations[0].arrival_time, "10.0230");
        assert!(next.render_root().contains("Track.PreTrain 10.0200"));
        Ok(())
    }
    #[test]
    fn xml_interval_and_scripted_services_follow_openbve_fields() -> Result<()> {
        let h = History::new(RouteDocument::from_text(
            "demo.csv",
            "With Track\n0,.Pitch 0\n200,.Pitch 0\n",
        )?);
        let table = Table::default();
        let edit = |service: Value| {
            service_edit(&h, &table, &json!({"action":"insert","service":service}))
        };
        for mode in ["run_interval", "pre_train"] {
            let change = edit(json!({"directory":"EMU","mode":mode,"interval_seconds":-15.5}))?;
            let (_, body) = change.companion.context("interval")?;
            let train = Service::parse(&body).map_err(anyhow::Error::msg)?;
            assert_eq!(service_json(&train)["mode"], mode);
            assert!(!body.contains("Definition"));
            assert_eq!(train.interval.0, -15.5);
        }
        let stop = json!({"track_pos":0});
        let point = json!({"track_pos":75,"point":true,"passing_speed_kph":35.5,"speed_kph":65});
        for bad in [
            json!([stop]),
            json!([point, stop]),
            json!([stop, point]),
            json!([stop,{"track_pos":150,"passing_speed_kph":5}]),
        ] {
            assert!(edit(json!({"directory":"EMU","stops":bad})).is_err());
        }
        let change = edit(
            json!({"directory":"EMU","appearance_start_m":12,"appearance_end_m":23,
            "stops":[stop,point,{"track_pos":150}]}),
        )?;
        let (_, body) = change.companion.context("scripted")?;
        let draft = Service::parse(&body).map_err(anyhow::Error::msg)?;
        assert_eq!(draft.stops[1].passing_speed.0, 35.5);
        assert_eq!(draft.appearance, [TrackPos(12.), TrackPos(23.)]);
        assert!(edit(service_json(&draft)).is_ok());
        Ok(())
    }
    #[test]
    fn train_service_update_keeps_other_xml_nodes_and_never_writes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("demo.csv");
        let route = "Route.TfoXML both.xml\nWith Track\n0,.Pitch 0\n200,.Pitch 0\n";
        let single = "<TrackFollowingObject><Train><Directory>EMU</Directory></Train><Stops><Stop><StopPosition>10</StopPosition></Stop><Stop><StopPosition>150</StopPosition></Stop></Stops></TrackFollowingObject>";
        let xml = format!("<openBVE>{single}<!--keep-->{single}</openBVE>");
        std::fs::write(&path, route)?;
        std::fs::write(dir.path().join("both.xml"), &xml)?;
        let mut h = History::new(RouteDocument::load(&path)?);
        let mut table = Table::default();
        table.refresh(&h.doc, &h.companions);
        assert_eq!(table.services.len(), 2);
        let update = json!({"action":"update","service_index":1,"service":{"directory":"new","start":"12:30:15","stops":[{"track_pos":125,"doors":"R","speed_kph":60},{"track_pos":150}]}});
        let change = service_edit(&h, &table, &update)?;
        let (name, body) = change.companion.context("companion")?;
        assert!(body.contains(&format!("{single}<!--keep-->")));
        assert!(!dir.path().join(&name).exists());
        h.transaction(change.next, None, &change.moved)?;
        h.companions.insert(name, body);
        table.refresh(&h.doc, &h.companions);
        assert_eq!(table.services[1].2.directory, "new");
        assert_eq!(table.services[0].2.directory, "EMU");
        assert_eq!(table.services[1].2.stops[0].pos, TrackPos(125.));
        assert_eq!(std::fs::read_to_string(dir.path().join("both.xml"))?, xml);
        h.step(false, None)?;
        table.refresh(&h.doc, &h.companions);
        assert_eq!(table.services[1].2.directory, "EMU");
        assert_eq!(h.doc.render_root(), route);
        let duplicate = service_edit(&h, &table, &json!({"action":"duplicate","service_index":0}))?;
        let (_, body) = duplicate.companion.context("duplicate")?;
        assert_eq!(
            Service::parse_all(&body).map_err(anyhow::Error::msg)?.len(),
            1
        );
        let remove = service_edit(
            &h,
            &table,
            &json!({"action":"remove_reference","service_index":1}),
        )?;
        assert!(remove.next.index().traffic.is_empty());
        Ok(())
    }
}
