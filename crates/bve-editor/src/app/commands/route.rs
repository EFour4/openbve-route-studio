//! Allow-listed route authoring. Each call prepares one reversible transaction.
use super::*;
use bve_core::{parse_invocation, traffic::check_sound_path, Pose6, SignalAspect, TrackSpline};
use std::collections::{BTreeMap, HashSet};

// Field order doubles as the native argument-index mapping. No caller-supplied
// command names or unvalidated replacement strings reach the CST.
const KINDS: &[(&str, &str)] = &[
    ("Curve", "radius cant"),
    ("Pitch", "pitch"),
    ("Height", "height"),
    ("RailStart", "rail x y rail_type cant"),
    ("Rail", "rail x y rail_type cant"),
    ("RailEnd", "rail x y"),
    ("RailType", "rail rail_type"),
    ("FreeObj", "rail structure x y yaw pitch roll"),
    ("Beacon", "beacon_type structure section payload x y yaw pitch roll"),
    ("SigF", "signal section x y yaw pitch roll"),
    ("Signal", "aspect_code unused x y yaw pitch roll"),
    ("Sig", "aspect_code unused x y yaw pitch roll"),
    ("Section", "aspects"),
    ("SectionP", "aspects"),
    ("SectionS", "aspects"),
    ("Pole", "rail additional_rails location interval structure"),
    ("PoleEnd", "rail"),
    ("Wall", "rail direction structure"),
    ("WallEnd", "rail"),
    ("Dike", "rail direction structure"),
    ("DikeEnd", "rail"),
    ("Ground", "structure"),
    ("Crack", "rail rail2 structure"),
    ("Form", "rail rail2 roof structure"),
    ("Limit", "speed post course"),
    ("Stop", "direction backward forward cars"),
    ("StopPos", "direction backward forward cars"),
    ("Sta", "name arrival departure pass_alarm doors forced_red system arrival_sound duration passengers departure_sound timetable reopen_door reopen_limit interference max_interference"),
    ("Station", "name arrival departure forced_red system departure_sound"),
];
const POSE: [&str; 5] = ["x", "y", "yaw", "pitch", "roll"];

pub(in crate::app) fn specs() -> impl Iterator<Item = (&'static str, &'static str)> {
    KINDS
        .iter()
        .chain(bve_core::route::TRACK_EXTENSIONS)
        .copied()
}

pub(in crate::app) struct Row<'a> {
    pub node: CstNodeId,
    pub pos: TrackPos,
    pub raw: &'a str,
    pub file: &'a Path,
    pub line: usize,
}

/// One linear pass over the source even for large routes. Do not call
/// CstFile::expr (itself a linear search) for every Track node.
pub(in crate::app) fn rows<'a>(doc: &'a RouteDocument, kind: &str) -> Vec<Row<'a>> {
    let mut by_id = std::collections::HashMap::new();
    for file in doc.files() {
        for (line, _, e) in file.iter_exprs() {
            let raw = e.raw();
            let name = raw
                .trim_start()
                .trim_start_matches('@')
                .trim_start()
                .split([' ', '\t', '(', '='])
                .next()
                .unwrap_or_default();
            if name
                .rsplit('.')
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case(kind))
            {
                by_id.insert(e.id(), (file.path(), line + 1, raw));
            }
        }
    }
    doc.index()
        .track_nodes()
        .filter_map(|(pos, o)| {
            let (file, line, raw) = *by_id.get(&o.node)?;
            Some(Row {
                node: o.node,
                pos,
                raw,
                file,
                line,
            })
        })
        .collect()
}

fn catalogue() -> Value {
    let mut kinds = json!({});
    for (kind, fields) in specs() {
        kinds[kind] = json!(fields.split_whitespace().collect::<Vec<_>>());
    }
    json!({
        "kinds": kinds, "marker_pose": POSE,
        "usage":"insert requires kind and track_pos. update, duplicate or delete require node_id. Optional track_pos relocates. fields accepts field names or zero-based string keys in native route units. Named lengths are metres. Rotations in degrees, curve cant in mm, Track.Pitch in per mille. Section aspects and PatternObj types are nonempty integer arrays. For an explicit default supply null. Clock time uses H.MMSS or HH:MM:SS. Pass kind to list_track_tools for active source nodes. Limit/Sta/Station/Stop support named marker_pose fields as editor metadata. Defaults to dry_run.",
        "example":{"action":"insert","kind":"FreeObj","track_pos":25,"fields":{"rail":0,"structure":1,"x":2,"yaw":20}}
    })
}

fn kind_spec(name: &str) -> Result<(&'static str, &'static str)> {
    let name = name
        .rsplit_once('.')
        .filter(|(prefix, _)| prefix.is_empty() || prefix.eq_ignore_ascii_case("track"))
        .map_or(name, |(_, tail)| tail);
    specs()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .context("unsupported Track kind, see list_track_tools")
}

fn scalar(value: &Value) -> Result<f64> {
    let n = value.as_f64().context("expected a number")?;
    ensure!(
        n == 0. || (1e-12..=1e12).contains(&n.abs()),
        "invalid numeric magnitude"
    );
    Ok(n)
}

fn argument(kind: &str, field: &str, value: &Value, named: bool, unit: f64) -> Result<String> {
    if value.is_null() {
        ensure!(
            !matches!(field, "station_xml" | "sound" | "marker_file" | "time")
                && !(kind == "TextMarker" && field == "text"),
            "required {field}"
        );
        return Ok(String::new());
    }
    if field == "spring_return" {
        return Ok(value
            .as_bool()
            .context("expected true or false")?
            .to_string());
    }
    if let Some(s) = value.as_str() {
        ensure!(
            s.len() <= 1024
                && s.trim() == s
                && !s.chars().any(char::is_control)
                && !s.contains([',', ';', '；', '$']),
            "invalid text field"
        );
        match field {
            "sound" | "station_xml" | "marker_file" => {
                check_sound_path(s)
                    .map_err(|_| anyhow!("expected a safe relative path for {field}"))?;
                ensure!(
                    field != "station_xml" || s.to_ascii_lowercase().ends_with(".xml"),
                    "expected station XML file"
                );
            }
            "switch_name" | "track_name" | "track2_name" | "text" => {
                ensure!(
                    !s.contains(['(', ')'])
                        && !s.starts_with('=')
                        && !(s.is_empty() && kind == "TextMarker"),
                    "invalid {field}"
                );
            }
            "time" => {
                return Ok(Clock::parse(s)
                    .context("expected H.MMSS or HH:MM:SS")?
                    .csv())
            }
            "supply" => ensure!(
                matches!(
                    s.to_ascii_uppercase().as_str(),
                    "OHLE" | "THIRDRAIL" | "FOURTHRAIL"
                ),
                "expected OHLE, THIRDRAIL or FOURTHRAIL"
            ),
            "current" => ensure!(
                matches!(s.to_ascii_uppercase().as_str(), "AC" | "DC"),
                "expected AC or DC"
            ),
            "color" => ensure!(
                matches!(
                    s.to_ascii_lowercase().as_str(),
                    "black" | "gray" | "white" | "red" | "orange" | "green" | "blue" | "magenta"
                ),
                "invalid marker color"
            ),
            "arrival_sound" | "departure_sound" => {
                if !s.is_empty() {
                    check_sound_path(s).map_err(anyhow::Error::msg)?;
                }
            }
            "name" => ensure!(
                !s.is_empty() && !s.contains(['(', ')']),
                "invalid station name"
            ),
            "departure" if s == "=" => {}
            "arrival" | "departure" => ensure!(
                s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".:-".contains(&b)),
                "invalid station time"
            ),
            "doors" | "system" => ensure!(
                s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
                "invalid station option"
            ),
            "rail2" if kind == "Form" && matches!(s, "L" | "R" | "l" | "r") => {}
            "direction"
                if matches!(kind, "Wall" | "Dike")
                    && matches!(s.to_ascii_uppercase().as_str(), "L" | "R" | "B") => {}
            _ => bail!("expected numeric {field}"),
        }
        return Ok(s.to_owned());
    }
    let mut n = scalar(value)?;
    match field {
        "x" | "y" | "height" | "radius" | "interval" | "forward" | "backward" | "distance" => {
            if named && kind != "PatternObj" {
                n /= unit;
            }
            ensure!(n.is_finite() && (n * unit).abs() <= 1e12, "invalid length");
            if field == "interval" {
                ensure!(n * unit >= 0.01, "pole interval below 1 cm");
            }
        }
        "name" | "arrival_sound" | "departure_sound" | "time" | "sound" | "station_xml"
        | "marker_file" | "text" | "switch_name" | "track_name" | "track2_name" => {
            bail!("expected text for {field}")
        }
        "start" | "end" | "ratio" | "theta" | "phi" | "contact_height" | "span" => {}
        "interference" => ensure!(n >= 0., "expected non-negative delay"),
        "reopen_limit" => ensure!(
            n.fract() == 0. && (0.0..=i32::MAX as f64).contains(&n),
            "expected non-negative count"
        ),
        "max_interference" => ensure!(
            n.fract() == 0. && (1.0..=99.).contains(&n),
            "expected 1..99"
        ),
        "type" if kind == "Destination" => ensure!(
            n.fract() == 0. && (-1.0..=1.).contains(&n),
            "expected -1, 0 or 1"
        ),
        "type" if kind == "HornBlow" => ensure!(
            n.fract() == 0. && (0.0..=2.).contains(&n),
            "expected 0, 1 or 2"
        ),
        "section" if matches!(kind, "Tr" | "Transponder") => ensure!(
            n.fract() == 0. && (0.0..=i32::MAX as f64).contains(&n),
            "expected non-negative section offset"
        ),
        "reopen_door" => ensure!(
            (0.0..=100.0).contains(&n),
            "invalid door reopening probability"
        ),
        "accuracy" => ensure!((0.0..=4.0).contains(&n), "accuracy outside 0..4"),
        "brightness" => ensure!((0.0..=255.0).contains(&n), "brightness outside 0..255"),
        "red" | "green" | "blue" => ensure!(
            n.fract() == 0. && (0.0..=255.0).contains(&n),
            "expected integer 0..255"
        ),
        "adhesion" | "voltage" | "amps" => ensure!(n >= 0., "expected nonnegative {field}"),
        "spacing" => ensure!(n > 0., "expected positive pattern spacing"),
        "supply" => ensure!(
            n.fract() == 0. && (1.0..=3.0).contains(&n),
            "invalid supply"
        ),
        "current" | "trigger_once" | "affects_ai" => ensure!(n == 0. || n == 1., "expected 0 or 1"),
        "color" => ensure!(n.fract() == 0. && (1.0..=8.0).contains(&n), "invalid color"),
        "sound_index" | "light_set" | "background" | "pattern" | "initial_setting" | "rail"
        | "rail2"
            if kind != "FreeObj" =>
        {
            ensure!(
                n.fract() == 0. && (0.0..=i32::MAX as f64).contains(&n),
                "invalid {field}"
            )
        }
        "cant" | "location" | "pitch" | "yaw" | "roll" | "duration" | "passengers" | "speed"
        | "arrival" | "departure" => {}
        _ => ensure!(
            n.fract() == 0. && (i32::MIN as f64..=i32::MAX as f64).contains(&n),
            "expected 32-bit integer for {field}"
        ),
    }
    Ok(n.to_string())
}

#[derive(Default)]
struct Fields {
    args: BTreeMap<usize, String>,
    marker: Option<Pose6>,
    aspects: Option<Vec<SignalAspect>>,
}
impl Fields {
    fn parse(
        doc: &RouteDocument,
        node: Option<CstNodeId>,
        kind: &str,
        names: &str,
        a: &Value,
        rw: bool,
    ) -> Result<Self> {
        let mut out = Fields::default();
        let Some(fields) = a.get("fields") else {
            return Ok(out);
        };
        let unit = doc
            .index()
            .options
            .units_of_length
            .last()
            .copied()
            .unwrap_or(1.);
        ensure!(unit.is_finite() && unit > 0., "invalid route length unit");
        for (key, value) in fields.as_object().context("expected fields object")? {
            if matches!(kind, "Stop" | "StopPos" | "Limit" | "Sta" | "Station")
                && POSE.contains(&key.as_str())
            {
                let p = out.marker.get_or_insert_with(|| {
                    node.and_then(|n| doc.marker_pose(n)).unwrap_or_default()
                });
                let v = scalar(value)?;
                match key.as_str() {
                    "x" => p.x.0 = v,
                    "y" => p.y.0 = v,
                    "yaw" => p.yaw.0 = v,
                    "pitch" => p.pitch.0 = v,
                    _ => p.roll.0 = v,
                }
                continue;
            }
            if names == "aspects" {
                ensure!(key == "aspects", "use fields.aspects for a section");
                let aspects = value.as_array().context("expected array of aspects")?;
                ensure!(
                    (1..=256).contains(&aspects.len()),
                    "expected 1..256 aspects"
                );
                out.aspects = Some(
                    aspects
                        .iter()
                        .map(|v| {
                            let n = v
                                .as_u64()
                                .filter(|&v| v <= i32::MAX as u64)
                                .context("invalid aspect")?;
                            Ok(SignalAspect(n as u32))
                        })
                        .collect::<Result<_>>()?,
                );
                continue;
            }
            let index = key.parse::<usize>().ok();
            let (i, field) = names
                .split_whitespace()
                .enumerate()
                .find(|(i, f)| *f == key || index == Some(*i))
                .with_context(|| format!("unknown {kind} field {key}"))?;
            if field == "types" {
                let types = value.as_array().context("expected types array")?;
                ensure!(
                    (1..=256).contains(&types.len()),
                    "expected 1..256 structure IDs"
                );
                for (j, v) in types.iter().enumerate() {
                    let id = v
                        .as_u64()
                        .filter(|&id| id <= i32::MAX as u64)
                        .context("invalid structure ID")?;
                    ensure!(
                        out.args.insert(i + j, id.to_string()).is_none(),
                        "duplicate type list"
                    );
                }
                continue;
            }
            // Numeric keys (also used by the UI) refer to raw file units.
            // Named fields use the CSV convention irrespective of dialect.
            let arg = match (rw, kind, field, index.is_none()) {
                (true, "Form", "rail2", true) if value.as_f64() == Some(9.) => "9X".to_owned(),
                (true, "Form", "rail2", false)
                    if value.as_str().is_some_and(|v| v.eq_ignore_ascii_case("9X")) =>
                {
                    "9X".to_owned()
                }
                (true, "Form", "rail2", false) if value.as_f64() == Some(-9.) => "-9".to_owned(),
                (true, "Height", "height", true) if !value.is_null() => {
                    ((scalar(value)? - bve_core::rw::RAIL_HEIGHT) / unit).to_string()
                }
                _ => argument(kind, field, value, index.is_none(), unit)?,
            };
            ensure!(out.args.insert(i, arg).is_none(), "duplicate field {field}");
        }
        Ok(out)
    }
    fn insertion(&self, kind: &str, rw: bool) -> Result<String> {
        if matches!(kind, "Buffer" | "ATSP" | "ATSSn") {
            return Ok(format!("Track.{kind}"));
        }
        if let Some(i) = match kind {
            "StationXML" | "Marker" | "TextMarker" | "Announce" | "AnnounceAll" | "Doppler"
            | "DopplerAll" | "PreTrain" => Some(0),
            "RailAnnounce" | "RailAnnounceAll" => Some(1),
            "PatternObj" => Some(6),
            _ => None,
        } {
            ensure!(
                self.args.get(&i).is_some_and(|s| !s.is_empty()),
                "missing {kind} argument {}",
                i + 1
            );
        }
        if kind == "PatternObj" {
            ensure!(
                [0, 2]
                    .iter()
                    .all(|i| self.args.get(i).is_some_and(|s| !s.is_empty())),
                "provide pattern and spacing"
            );
        }
        let args = if let Some(aspects) = &self.aspects {
            aspects.iter().map(|a| a.0.to_string()).collect::<Vec<_>>()
        } else {
            ensure!(
                self.args.values().any(|v| !v.is_empty()),
                "supply insertion fields"
            );
            if kind == "FreeObj" {
                ensure!(
                    self.args.get(&1).is_some_and(|s| !s.is_empty()),
                    "expected structure"
                );
            }
            if matches!(kind, "Sta" | "Station") {
                ensure!(
                    self.args.get(&0).is_some_and(|s| !s.is_empty()),
                    "expected station name"
                );
            }
            let last = self
                .args
                .keys()
                .next_back()
                .copied()
                .context("missing fields")?;
            (0..=last)
                .map(|i| self.args.get(&i).cloned().unwrap_or_default())
                .collect()
        };
        if rw && matches!(kind, "Height" | "Form") {
            // Already in RW form, including the 9X escape and ballast datum.
            return Ok(format!("@{kind}({})", args.join(",")));
        }
        Ok(format!("Track.{kind} {}", args.join(";")))
    }
}

#[derive(Default)]
pub(in crate::app) struct Change {
    selection: Option<CstNodeId>,
    moved: Vec<CstNodeId>,
}

pub(in crate::app) fn track_change(
    doc: &mut RouteDocument,
    a: &Value,
    extent: f64,
) -> Result<Change> {
    let action = text(a, "action")?;
    let mut change = Change::default();
    let at = a
        .get("track_pos")
        .map(|_| number(a, "track_pos").map(TrackPos))
        .transpose()?;
    ensure!(
        at.is_none_or(|p| (0.0..=extent).contains(&p.0)),
        "track_pos outside route"
    );
    let (node, marker) = if action == "insert" {
        ensure!(
            a.get("node_id").is_none(),
            "insert requires kind, not node_id"
        );
        let (kind, names) = kind_spec(text(a, "kind")?)?;
        let fields = Fields::parse(doc, None, kind, names, a, doc.is_rw())?;
        let node = crate::edits::insert(
            doc,
            at.context("expected track_pos")?,
            &fields.insertion(kind, doc.is_rw())?,
        )?;
        (node, fields.marker)
    } else {
        ensure!(
            matches!(action, "update" | "duplicate" | "delete"),
            "expected insert, update, duplicate or delete"
        );
        ensure!(a.get("kind").is_none(), "kind only applies to insert");
        let id = CstNodeId(a["node_id"].as_u64().context("expected node_id")?);
        let mut matching = doc.index().track_nodes().filter(|(_, o)| o.node == id);
        let (current, origin) = matching.next().context("unknown Track node")?;
        ensure!(
            matching.next().is_none()
                && !doc
                    .index()
                    .header_sources
                    .iter()
                    .any(|(_, o, _)| o.node == id),
            "ambiguous node in repeated include"
        );
        let raw = doc
            .file(origin.span.file)
            .and_then(|f| f.expr(id))
            .context("source")?
            .raw();
        ensure!(
            !raw.contains('$'),
            "cannot edit a computed Track command / 無法修改包含運算式的軌道指令"
        );
        let call = parse_invocation(raw).context("not a simple Track command")?;
        let (kind, names) = kind_spec(&call.name)?;
        drop(matching);
        if action == "delete" {
            ensure!(
                at.is_none() && a.get("fields").is_none(),
                "delete accepts only node_id"
            );
            doc.delete_track_command(id)?;
            change.moved.push(id);
            return Ok(change);
        }
        let mut fields = Fields::parse(
            doc,
            Some(id),
            kind,
            names,
            a,
            raw.trim_start().starts_with('@'),
        )?;
        let position = at.unwrap_or(current);
        let mut node = id;
        if action == "duplicate" || position != current {
            // A fully qualified name preserves short-form Station and SectionP/S.
            ensure!(
                raw.trim_start().starts_with('@') == doc.is_rw(),
                "cannot move across route dialects"
            );
            let command = if raw.trim_start().starts_with('@') {
                ensure!(
                    origin.span.file == doc.root_id(),
                    "move RW commands in the root only"
                );
                raw.trim().to_string()
            } else {
                format!("Track.{kind}{}", &raw[call.name_end..])
            };
            fields.marker = fields.marker.or_else(|| doc.marker_pose(id));
            if action == "update" {
                doc.delete_track_command(id)?;
                change.moved.push(id);
            }
            node = crate::edits::insert(doc, position, &command)?;
        }
        if let Some(aspects) = &fields.aspects {
            doc.set_aspects(node, aspects)?;
        }
        if kind == "PatternObj" && fields.args.contains_key(&6) {
            let types = fields
                .args
                .split_off(&6)
                .into_values()
                .map(|s| s.parse::<u32>())
                .collect::<std::result::Result<Vec<_>, _>>()?;
            doc.set_pattern_types(node, &types)?;
        }
        if !fields.args.is_empty() {
            doc.set_arguments(node, &fields.args.into_iter().collect::<Vec<_>>())?;
        }
        (node, fields.marker)
    };
    if let Some(marker) = marker {
        doc.set_entity_pose(node, marker)?;
    }
    let (position, _) = doc
        .index()
        .track_nodes()
        .find(|(_, origin)| origin.node == node)
        .context("edited Track command missing")?;
    ensure!(
        at.is_none_or(|p| (p.0 - position.0).abs() < 1e-7),
        "command misplaced"
    );
    change.selection = Some(node);
    Ok(change)
}

fn alignment_change(
    doc: &mut RouteDocument,
    spline: &TrackSpline,
    name: &str,
    a: &Value,
) -> Result<Change> {
    let mut panel = alignment::Panel::span(number(a, "start_m")?, number(a, "end_m")?);
    let idx = doc.index();
    let step = idx.options.block_length.0;
    let on_grid = |v: f64| (v / step - (v / step).round()).abs() < 1e-7;
    ensure!(
        panel.at >= 0.
            && panel.end > panel.at
            && panel.end <= idx.extent().0
            && on_grid(panel.at)
            && on_grid(panel.end),
        "expected an increasing range of whole route blocks"
    );
    let mut change = Change::default();
    if name == "create_crossover" {
        panel.target = u32::try_from(a["target_rail"].as_u64().context("target_rail")?)?;
        change.moved = idx
            .free_objects
            .iter()
            .filter(|v| v.track_pos.0 >= panel.at)
            .map(|v| v.origin.node)
            .collect();
        let unique: HashSet<_> = change.moved.iter().collect();
        ensure!(
            unique.len() == change.moved.len(),
            "repeated include in crossover"
        );
        alignment::swap(doc, &panel)?;
    } else {
        ensure!(name == "edit_alignment", "unknown route tool");
        panel.hard = a["hard"].as_bool().unwrap_or(false);
        panel.values = alignment::state(idx, panel.at, spline);
        let mut mask = [false; 3];
        for (i, key) in ["radius", "cant", "pitch", "height"].iter().enumerate() {
            if let Some(v) = a.get(key) {
                mask[i.saturating_sub(1)] = true;
                panel.values[i] = scalar(v)?;
            }
        }
        ensure!(
            mask.iter().any(|v| *v),
            "provide radius, cant, pitch or height"
        );
        let ops = alignment::transition(idx, spline, &panel, mask);
        let mut seen = HashSet::new();
        let repeated: HashSet<_> = idx
            .commands
            .iter()
            .filter_map(|v| (!seen.insert(v.origin.node)).then_some(v.origin.node))
            .collect();
        ensure!(
            !ops.iter()
                .any(|p| matches!(p,Patch::Set(id,..) if repeated.contains(id))),
            "repeated include in range"
        );
        doc.batch(&ops)?;
    }
    Ok(change)
}

impl EditorApp {
    pub(in crate::app) fn route_operation(&mut self, name: &str, a: &Value) -> Result<Value> {
        if name == "list_track_tools" {
            let mut result = catalogue();
            if a.get("kind").is_some() {
                let (kind, _) = kind_spec(text(a, "kind")?)?;
                let doc = &self.loaded()?.history.doc;
                let list = rows(doc, kind);
                let offset = usize::try_from(a["offset"].as_u64().unwrap_or(0))?;
                result["total"] = json!(list.len());
                result["nodes"]=Value::Array(list.iter().skip(offset).take(limit(a)).map(|r|
                    json!({"node_id":r.node.0,"file":r.file,"line":r.line,"track_pos":r.pos.0,"raw":r.raw})
                ).collect());
            }
            return Ok(result);
        }
        self.require_idle()?;
        let route = self.loaded()?;
        let doc = &route.history.doc;
        let mut next = doc.clone();
        let change = if name == "edit_track_command" {
            track_change(&mut next, a, route.scene.extent)?
        } else {
            alignment_change(&mut next, &route.scene.spline, name, a)?
        };
        // Legacy routes contain recoverable warnings. Avoid suppressing a new
        // diagnostic merely because insertion shifted source line numbers.
        let mut previous = std::collections::HashMap::new();
        for w in &doc.index().warnings {
            *previous
                .entry((&w.file, &w.command, &w.message))
                .or_insert(0_usize) += 1;
        }
        for w in &next.index().warnings {
            let count = previous
                .entry((&w.file, &w.command, &w.message))
                .or_default();
            ensure!(*count > 0, "{}:{} {}", w.file.display(), w.line, w.message);
            *count -= 1;
        }
        let diff = route.history.preview(next.clone(), &change.moved)?;
        let scene = RouteScene::build(&next)?;
        let dry = a
            .get("dry_run")
            .map(|v| v.as_bool().context("expected boolean dry_run"))
            .transpose()?
            .unwrap_or(true);
        if !dry && !diff.is_empty() {
            self.route.as_mut().context("route")?.history.transaction(
                next,
                change.selection,
                &change.moved,
            )?;
            self.present(scene, change.selection);
        }
        Ok(
            json!({"dry_run":dry,"changed":!diff.is_empty(),"node_id":change.selection.map(|n|n.0),"diff":diff}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edits::History;

    fn fixture() -> Result<RouteDocument> {
        Ok(RouteDocument::from_text("r.csv", "With Track\n0,.RailStart 5;4;0;0,.Curve 0,.Pitch 0\n50,.Section 0;2;4\n100,.FreeObj 0;7;0;1;00.0, ; retain\n200,.RailEnd 5\n300,.Pitch 0\n")?)
    }

    #[test]
    fn track_tools_place_move_copy_and_undo_with_named_fields() -> Result<()> {
        let mut history = History::new(fixture()?);
        let original = history.doc.render_root();
        let mut d = history.doc.clone();
        let id = d.index().free_objects[0].origin.node;
        let c = track_change(
            &mut d,
            &json!({"action":"update","node_id":id.0,"fields":{"rail":5,"x":2.5,"roll":8}}),
            300.,
        )?;
        assert_eq!(c.selection, Some(id));
        assert!(d
            .render_root()
            .contains(".FreeObj 5;7;2.5;1;00.0; ; 8, ; retain"));
        let c = track_change(
            &mut d,
            &json!({"action":"duplicate","node_id":id.0,"track_pos":150,"fields":{"1":9}}),
            300.,
        )?;
        let copy = c.selection.context("copy")?;
        assert_ne!(copy, id);
        assert_eq!(d.index().free_objects[1].structure.0, 9);
        let c = track_change(
            &mut d,
            &json!({"action":"update","node_id":copy.0,"track_pos":175}),
            300.,
        )?;
        assert_eq!(c.moved, [copy]);
        assert_eq!(d.index().free_objects[1].track_pos, TrackPos(175.));
        let changed = d.render_root();
        assert!(!history.preview(d.clone(), &c.moved)?.is_empty());
        assert_eq!(history.doc.render_root(), original);
        history.transaction(d, c.selection, &c.moved)?;
        history.step(false, None)?;
        assert_eq!(history.doc.render_root(), original);
        history.step(true, None)?;
        assert_eq!(history.doc.render_root(), changed);
        Ok(())
    }

    #[test]
    fn station_marker_units_and_signal_tools_round_trip() -> Result<()> {
        let mut d = RouteDocument::from_text(
            "markers.csv",
            "Options.UnitOfLength 2\nWith Track\n0,.Pitch 0\n150,.Pitch 0\n",
        )?;
        for (kind, fields) in [
            ("Station", json!({"name":"SHT","x":2.5,"roll":2})),
            ("Stop", json!({"cars":9,"backward":4})),
            ("Limit", json!({"speed":40,"post":1,"yaw":45})),
            (
                "Beacon",
                json!({"beacon_type":80,"structure":-1,"payload":-2147483648,"x":2.5}),
            ),
            ("SigF", json!({"section":0,"signal":1,"yaw":30})),
            ("Signal", json!({"aspect_code":-2})),
            ("Section", json!({"aspects":[0,2,4]})),
        ] {
            let c = track_change(
                &mut d,
                &json!({"action":"insert","kind":kind,"track_pos":100,"fields":fields}),
                300.,
            )?;
            let id = c.selection.context("selection")?;
            if kind == "Station" {
                let c = track_change(
                    &mut d,
                    &json!({"action":"update","node_id":id.0,"track_pos":140,"fields":{"pitch":5}}),
                    300.,
                )?;
                let pose = d
                    .marker_pose(c.selection.context("station")?)
                    .context("pose")?;
                assert_eq!((pose.x.0, pose.pitch.0, pose.roll.0), (2.5, 5., 2.));
                assert!(d
                    .render_root()
                    .contains("70, Track.Station SHT,;@studio-pose"));
            }
            if kind == "Section" {
                track_change(
                    &mut d,
                    &json!({"action":"update","node_id":id.0,"fields":{"aspects":[1,3]}}),
                    300.,
                )?;
                assert!(d.render_root().contains("Track.Section 1;3"));
                track_change(&mut d, &json!({"action":"delete","node_id":id.0}), 300.)?;
                assert!(!d.render_root().contains("Track.Section"));
            }
        }
        assert_eq!(d.index().stops[0].backward_tolerance.0, 4.);
        assert_eq!(d.index().beacons[0].pose.x.0, 2.5);
        assert_eq!(d.index().beacons[0].payload.0, i32::MIN);
        Ok(())
    }

    #[test]
    fn rejection_of_bad_commands_and_injected_fields() -> Result<()> {
        let mut doc = fixture()?;
        let before = doc.render_root();
        for (kind, fields) in [
            ("$Include", json!({"file":"a.csv"})),
            ("CurveTransition", json!({"radius":500})),
            ("Fog", json!({"red":256})),
            ("StationXML", json!({"station_xml":"../outside.xml"})),
            ("AnnounceAll", json!({"sound":"a.wav,$Include(x.csv)"})),
            ("RailAnnounce", json!({"rail":0})),
            ("TextMarker", json!({"text":"stop;Track.Buffer"})),
            ("SwitchT", json!({"spring_return":"false"})),
            ("PowerSupply", json!({"supply":"Unknown"})),
            ("PatternObj", json!({"spacing":0,"types":[0]})),
            ("Rail", json!({"rail":0})),
            ("Sta", json!({"name":"SHT,.Beacon 99"})),
            ("Sta", json!({"name":"$Include(x.csv)"})),
            ("Sta", json!({"name":"SHT","arrival_sound":"../x.wav"})),
            ("FreeObj", json!({"rail":0,"structure":0,"1":2})),
            ("FreeObj", json!({"structure":0,"x":1e250})),
            ("Section", json!({"aspects":[-1]})),
            ("Pole", json!({"interval":1e-10})),
            ("Beacon", json!({"payload":2147483648_u64})),
        ] {
            assert!(
                track_change(
                    &mut doc,
                    &json!({"action":"insert","kind":kind,"track_pos":80,"fields":fields}),
                    300.
                )
                .is_err(),
                "{kind}"
            );
            assert_eq!(doc.render_root(), before);
        }
        Ok(())
    }

    #[test]
    fn pattern_tail_replacement_preserves_source_and_anchor() -> Result<()> {
        let mut d=RouteDocument::from_text("r.csv","With Track\n0, .Pitch 0\n25, .PatternObj(2; 0; 3.5; 25; 0; 0; 12;14;16), ; keep\n50, .Buffer\n")?;
        let id = rows(&d, "PatternObj")[0].node;
        track_change(
            &mut d,
            &json!({"action":"update","node_id":id.0,"fields":{"types":[7,8]}}),
            50.,
        )?;
        assert!(d
            .render_root()
            .contains(".PatternObj(2; 0; 3.5; 25; 0; 0; 7;8), ; keep"));
        track_change(
            &mut d,
            &json!({"action":"insert","kind":"ATSP","track_pos":40}),
            50.,
        )?;
        assert!(d.render_root().contains("40, Track.ATSP\n50, .Buffer"));
        track_change(&mut d, &json!({"action":"delete","node_id":id.0}), 50.)?;
        assert!(!d.render_root().contains("PatternObj"));
        assert!(d.render_root().contains("; keep"));
        Ok(())
    }

    #[test]
    fn alignment_and_crossover_tools_use_viewport_transactions() -> Result<()> {
        let mut d = fixture()?;
        let s = RouteScene::build(&d)?.spline;
        assert!(alignment_change(
            &mut d,
            &s,
            "edit_alignment",
            &json!({"start_m":1,"end_m":75,"radius":300})
        )
        .is_err());
        alignment_change(
            &mut d,
            &s,
            "edit_alignment",
            &json!({"start_m":25,"end_m":100,"radius":300,"cant":20,"pitch":5,"hard":true}),
        )?;
        let s = RouteScene::build(&d)?.spline;
        assert_eq!(&alignment::state(d.index(), 50., &s)[..3], &[300., 20., 5.]);
        assert_eq!(&alignment::state(d.index(), 100., &s)[..3], &[0., 0., 0.]);
        let h = History::new(d.clone());
        let change = alignment_change(
            &mut d,
            &s,
            "create_crossover",
            &json!({"start_m":25,"end_m":125,"target_rail":5}),
        )?;
        assert_eq!(change.moved.len(), 1);
        RouteScene::build(&d)?;
        assert!(!h.preview(d, &change.moved)?.is_empty());
        Ok(())
    }

    #[test]
    fn rw_native_and_named_updates_agree() -> Result<()> {
        let raw =
            "[Options]\nUnitOfLength=2\n[Railway]\n0 @Height(2)@Form(0,9,0,1)\n100 @Pitch(0)\n";
        let mut d = RouteDocument::from_text("scaled.rw", raw)?;
        assert!((d.index().alignment.heights[0].height.0 - 4.3).abs() < 1e-8);
        let id = rows(&d, "Height")[0].node.0;
        track_change(
            &mut d,
            &json!({"action":"update","node_id":id,"fields":{"height":6.3}}),
            200.,
        )?;
        assert!(d.render_root().contains("@Height(3)"));
        let id = rows(&d, "Form")[0].node.0;
        track_change(
            &mut d,
            &json!({"action":"update","node_id":id,"fields":{"rail2":9}}),
            200.,
        )?;
        assert!(d.render_root().contains("@Form(0,9X,0,1)"));
        track_change(
            &mut d,
            &json!({"action":"insert","kind":"Height","track_pos":10,"fields":{"0":2}}),
            200.,
        )?;
        let csv = RouteDocument::from_text("scaled.csv", &bve_core::rw::to_csv(&d.render_root()))?;
        assert_eq!(csv.index().alignment.heights, d.index().alignment.heights);
        Ok(())
    }
    #[test]
    fn computed_and_shared_source_edits_are_protected() -> Result<()> {
        let mut d =
            RouteDocument::from_text("r.csv", "With Track\n0,.Fog $Chr(49);20\n100,.Pitch 0\n")?;
        let id = rows(&d, "Fog")[0].node.0;
        assert!(track_change(
            &mut d,
            &json!({"action":"update","node_id":id,"fields":{"end":800}}),
            100.
        )
        .is_err());
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("r.csv");
        std::fs::write(dir.path().join("shared.csv"), ".Rail 1\n")?;
        std::fs::write(&root,"With Train\n$Include(shared.csv)\nWith Track\n0,.RailStart 1;2;0;0\n25\n$Include(shared.csv)\n100,.Pitch 0\n")?;
        let mut d = RouteDocument::load(root)?;
        let id = rows(&d, "Rail")[0].node.0;
        assert!(track_change(&mut d, &json!({"action":"delete","node_id":id}), 100.).is_err());
        Ok(())
    }

    #[test]
    fn track_aliases_and_field_limits() -> Result<()> {
        for (kind, name, value) in [
            ("Wall", "direction", "L"),
            ("Dike", "direction", "R"),
            ("Sta", "departure", "="),
            ("Station", "departure", "="),
            ("Form", "rail2", "r"),
        ] {
            assert_eq!(argument(kind, name, &json!(value), true, 1.)?, value);
        }
        for (kind, name, value) in [
            ("HornBlow", "type", 3),
            ("Destination", "type", 2),
            ("Tr", "section", -1),
            ("Sta", "reopen_limit", -1),
            ("Sta", "interference", -1),
            ("Sta", "max_interference", 100),
        ] {
            assert!(argument(kind, name, &json!(value), true, 1.).is_err());
        }
        Ok(())
    }
}
