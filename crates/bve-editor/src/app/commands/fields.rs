//! Editable CSV declarations for openBVE 1.14.1.4. Keys follow the dispatchers
//! in Plugins/Route.CsvRw/Namespaces/NonTrack. Indices and values are distinct
//! even when the command has a suffix after its indices (e.g. Timetable).
use super::*;
use bve_core::CommandOrigin;

pub(in crate::app) struct Spec {
    pub kind: &'static str,
    pub indices: &'static [&'static str],
    pub args: &'static [&'static str],
    pub repeated: bool,
}

macro_rules! specs {
    ($($kind:literal [$($index:literal),*] => [$($arg:literal),+] $($many:literal)?),* $(,)?) => {
        &[$(Spec { kind: $kind, indices: &[$($index),*], args: &[$($arg),+],
            repeated: false $(|| $many)? }),*]
    }
}

pub(in crate::app) static SPECS: &[Spec] = specs! {
    "Route.Comment" [] => ["description"],
    "Route.DeveloperID" [] => ["author"],
    "Route.Image" [] => ["file"],
    "Route.TimeTable" [] => ["description"],
    "Route.Change" [] => ["safety_mode"],
    "Route.Gauge" [] => ["gauge_mm"],
    "Route.Signal" ["aspect"] => ["speed"],
    "Route.AccelerationDueToGravity" [] => ["gravity"],
    "Route.StartTime" [] => ["time"],
    "Route.LoadingScreen" [] => ["file"],
    "Route.DisplaySpeed" [] => ["unit","factor"],
    "Route.Briefing" [] => ["file"],
    "Route.Elevation" [] => ["height"],
    "Route.Temperature" [] => ["temperature"],
    "Route.Pressure" [] => ["pressure"],
    "Route.AmbientLight" [] => ["red","green","blue"],
    "Route.DirectionalLight" [] => ["red","green","blue"],
    "Route.LightDirection" [] => ["pitch","yaw"],
    "Route.DynamicLight" [] => ["xml"],
    "Route.InitialViewPoint" [] => ["camera"],
    "Route.TfoXML" [] => ["xml"],
    "Options.BlockLength" [] => ["length"],
    "Options.XParser" [] => ["parser_x"],
    "Options.ObjParser" [] => ["parser_obj"],
    "Options.UnitOfLength" [] => ["metres"] true,
    "Options.UnitOfSpeed" [] => ["kmh"],
    "Options.ObjectVisibility" [] => ["visibility"],
    "Options.SectionBehavior" [] => ["mode"],
    "Options.CantBehavior" [] => ["mode"],
    "Options.FogBehavior" [] => ["mode"],
    "Options.EnableBveTsHacks" [] => ["mode"],
    "Options.ReverseDirection" [] => ["mode"],
    "Options.CompatibleTransparencyMode" [] => ["mode"],
    "Options.StartingDirection" [] => ["x","z"],
    "Train.Interval" [] => ["seconds"] true,
    "Train.Velocity" [] => ["speed"],
    "Train.Folder" [] => ["folder"],
    "Train.Run" ["rail_type"] => ["sound"],
    "Train.Flange" ["rail_type"] => ["sound"],
    "Train.Timetable.Day" ["timetable"] => ["file"],
    "Train.Timetable.Night" ["timetable"] => ["file"],
    "Train.Destination" [] => ["destination"],
    "Train.DownloadLocation" [] => ["url"],
    "Structure.Rail" ["index"] => ["object"],
    "Structure.Beacon" ["index"] => ["object"],
    "Structure.Pole" ["additional_rails","index"] => ["object"],
    "Structure.Ground" ["index"] => ["object"],
    "Structure.WallL" ["index"] => ["object"],
    "Structure.WallR" ["index"] => ["object"],
    "Structure.DikeL" ["index"] => ["object"],
    "Structure.DikeR" ["index"] => ["object"],
    "Structure.FormL" ["index"] => ["object"],
    "Structure.FormR" ["index"] => ["object"],
    "Structure.FormCL" ["index"] => ["object"],
    "Structure.FormCR" ["index"] => ["object"],
    "Structure.RoofL" ["index"] => ["object"],
    "Structure.RoofR" ["index"] => ["object"],
    "Structure.RoofCL" ["index"] => ["object"],
    "Structure.RoofCR" ["index"] => ["object"],
    "Structure.CrackL" ["index"] => ["object"],
    "Structure.CrackR" ["index"] => ["object"],
    "Structure.FreeObj" ["index"] => ["object"],
    "Structure.Back" ["index"] => ["file"],
    "Structure.Back.X" ["index"] => ["repetitions"],
    "Structure.Back.Aspect" ["index"] => ["mode"],
    "Structure.Weather" ["index"] => ["object"],
    "Structure.DynamicLight" ["index"] => ["xml"],
    "Signal" ["index"] => ["object","glow"],
    "Cycle.Ground" ["index"] => ["structure"] true,
    "Cycle.Rail" ["index"] => ["structure"] true,
};

fn lookup(kind: &str) -> Option<&'static Spec> {
    let name = kind.to_ascii_lowercase();
    let name = if let Some(tail) = name.strip_prefix("texture.") {
        format!("structure.{tail}")
    } else {
        name
    };
    let key = match name.as_str() {
        "options.enablehacks" => "options.enablebvetshacks",
        "route.runinterval" | "train.runinterval" => "train.interval",
        "train.gauge" => "route.gauge",
        "train.file" => "train.folder",
        "train.rail" => "train.run",
        "train.timetableday" => "train.timetable.day",
        "train.timetablenight" => "train.timetable.night",
        "structure.object" => "structure.freeobj",
        "structure.background" => "structure.back",
        "structure.background.x" | "structure.backgroundx" | "structure.backx" => {
            "structure.back.x"
        }
        "structure.background.aspect" | "structure.backgroundaspect" | "structure.backaspect" => {
            "structure.back.aspect"
        }
        _ => name.as_str(),
    };
    SPECS.iter().find(|s| s.kind.eq_ignore_ascii_case(key))
}

impl Spec {
    fn expression(&self, indices: &[String], args: &[String]) -> String {
        let suffix = if self.indices.is_empty() {
            String::new()
        } else {
            format!("({})", indices.join(";"))
        };
        let head = match self.kind {
            "Train.Timetable.Day" => format!("Train.Timetable{suffix}.Day"),
            "Train.Timetable.Night" => format!("Train.Timetable{suffix}.Night"),
            "Structure.Back.X" => format!("Texture.Background{suffix}.X"),
            "Structure.Back.Aspect" => format!("Texture.Background{suffix}.Aspect"),
            "Structure.Back" => format!("Texture.Background{suffix}"),
            name => format!("{name}{suffix}"),
        };
        format!("{head} {}", args.join(";"))
    }

    pub(in crate::app) fn validate(&self, indices: &[String], args: &[String]) -> Result<()> {
        ensure!(
            indices.len() == self.indices.len(),
            "{} indices required / 索引數目不符",
            self.indices.len()
        );
        for (name, value) in self.indices.iter().zip(indices) {
            ensure!(
                value.parse::<u32>().is_ok_and(|x| x <= 1_000_000),
                "{name} · 0–1000000"
            );
        }
        let min = match self.kind {
            "Signal" | "Route.DirectionalLight" | "Route.AmbientLight" | "Route.LightDirection" => {
                1
            }
            _ => self.args.len(),
        };
        let max = if self.repeated { 1024 } else { self.args.len() };
        ensure!(
            (min..=max).contains(&args.len()),
            "{} · {min}–{max} arguments / 參數",
            self.kind
        );
        for (i, v) in args.iter().enumerate() {
            let name = self.args[if self.repeated { 0 } else { i }];
            ensure!(
                !v.is_empty()
                    && v.trim() == v
                    && v.len() <= 4096
                    && !v.contains(['\n', '\r', ',', ';', '；', '$'])
                    && !v.chars().any(char::is_control),
                "{name} · Enter one plain value / 請輸入單一數值或文字"
            );
            let mut depth = 0usize;
            for c in v.chars() {
                if c == '(' {
                    depth += 1;
                }
                if c == ')' {
                    depth = depth
                        .checked_sub(1)
                        .context("Unbalanced parentheses / 括號不配對")?;
                }
            }
            ensure!(depth == 0, "Unbalanced parentheses / 括號不配對");
            let integer = |lo, hi| v.parse::<i32>().is_ok_and(|n| (lo..=hi).contains(&n));
            let n = v.parse::<f64>().unwrap_or(f64::NAN);
            let finite = n.abs() <= 1e9;
            let valid = match name {
                "description" | "author" | "unit" => true,
                "file" | "folder" | "xml" | "object" | "glow" => {
                    !v.starts_with(['\\', '/'])
                        && !v.contains([':', '*', '?', '"', '<', '>', '|'])
                        && !v.split(['\\', '/']).any(|p| p.trim() == "..")
                }
                "url" => {
                    v.len() <= 100
                        && ["https://", "http://", "www."]
                            .iter()
                            .any(|p| v.starts_with(p))
                        && v.contains('.')
                        && !v.contains(char::is_whitespace)
                }
                "time" => Clock::parse(v).is_some() && !v.contains(':'),
                "mode" => integer(0, 1),
                "safety_mode" => integer(-1, 1),
                "parser_x" | "visibility" => integer(0, 3),
                "parser_obj" => integer(0, 2),
                "red" | "green" | "blue" => integer(0, 255),
                "sound" | "structure" => integer(0, i32::MAX),
                "destination" => integer(i32::MIN, i32::MAX),
                "camera" => {
                    integer(0, 4)
                        || matches!(
                            v.to_ascii_lowercase().as_str(),
                            "cab" | "exterior" | "track" | "flyby" | "flybyzooming"
                        )
                }
                "temperature" => n > -273.15 && n < 100.,
                "pressure" => n > 0. && n < 120.,
                "gauge_mm" | "length" => (1.0..=10000.0).contains(&n),
                "kmh" | "metres" | "gravity" | "factor" => finite && n > 0.,
                "repetitions" => integer(1, 100000),
                "speed" => finite && n >= 0.,
                "seconds" => finite && n != 0.,
                "x" | "z" | "pitch" | "yaw" | "height" => finite,
                _ => false,
            };
            ensure!(valid, "{} · invalid {} / 欄位值無效", self.kind, name);
        }
        if self.kind == "Options.StartingDirection" {
            ensure!(
                args.iter().any(|v| v.parse::<f64>().is_ok_and(|x| x != 0.)),
                "X and Z cannot both be zero / X 及 Z 不可同時為零"
            );
        }
        if self.kind == "Signal" && args[0].to_ascii_lowercase().ends_with(".animated") {
            ensure!(
                args.len() == 1,
                "Animated signals take one file / 動畫信號機只需一個檔案"
            );
        }
        Ok(())
    }
}

struct Header<'a> {
    spec: &'static Spec,
    origin: CommandOrigin,
    line: usize,
    raw: &'a str,
    indices: Vec<String>,
    args: Vec<String>,
    // Byte offset of first argument. Retain With-relative and indexed spelling.
    offset: usize,
}

fn cells(text: &str) -> Vec<String> {
    text.split([';', '；'])
        .map(|v| v.trim().to_owned())
        .collect()
}

fn parse<'a>(raw: &'a str, prefix: &str, origin: CommandOrigin, line: usize) -> Option<Header<'a>> {
    let body = raw.trim_start();
    let first = body.find(|c: char| c.is_whitespace() || matches!(c, '(' | '='))?;
    let mut name = body[..first].to_owned();
    if name.starts_with('.') {
        name.insert_str(0, prefix);
    }
    let mut tail = body[first..].trim_start();
    let mut indices = Vec::new();
    if tail.starts_with('(') && lookup(&name).is_none_or(|s| !s.indices.is_empty()) {
        let (inside, rest) = tail.strip_prefix('(')?.split_once(')')?;
        indices = inside
            .split([';', '；', ','])
            .map(|v| v.trim().to_owned())
            .collect();
        tail = rest;
        if tail.starts_with('.') {
            let end = tail.find(|c: char| c.is_whitespace() || c == '=')?;
            for suffix in tail[1..end].split('.') {
                if !matches!(
                    suffix.to_ascii_lowercase().as_str(),
                    "load" | "params" | "set" | "void"
                ) {
                    name.push('.');
                    name.push_str(suffix);
                }
            }
            tail = &tail[end..];
        }
    }
    let spec = lookup(&name)?;
    let mut arg = tail.trim_start();
    if let Some(rest) = arg.strip_prefix('=') {
        arg = rest.trim_start();
    }
    let offset = raw.len() - arg.len();
    let arg = arg.trim_end();
    let args = if arg.starts_with('(') && arg.ends_with(')') {
        cells(&arg[1..arg.len() - 1])
    } else {
        cells(arg)
    };
    if indices.len() < spec.indices.len() {
        indices.resize(spec.indices.len(), "0".into());
    }
    Some(Header {
        spec,
        origin,
        line,
        raw,
        indices,
        args,
        offset,
    })
}

// Preserve existing separators and surrounding whitespace for in-place edits.
fn patch_cells(original: &str, values: &[String]) -> String {
    let separators = [';', '；', ','];
    if original.is_empty() || original.split(separators).count() != values.len() {
        return values.join(";");
    }
    let mut out = String::new();
    for (old, new) in original.split_inclusive(separators).zip(values) {
        let token = old.trim_end_matches(separators);
        let start = token.len() - token.trim_start().len();
        let end = token.trim_end().len().max(start);
        out.push_str(&old[..start]);
        out.push_str(new);
        out.push_str(&old[end..]);
    }
    if original.ends_with(separators) {
        if let Some(last) = values.last() {
            out.push_str(last);
        }
    }
    out
}

impl Header<'_> {
    fn patched(&self, indices: &[String], args: &[String]) -> String {
        let mut head = self.raw[..self.offset].to_owned();
        if self.indices != indices {
            if let Some((open, close)) = head.find('(').zip(head.find(')')).filter(|(a, b)| a < b) {
                head.replace_range(
                    open + 1..close,
                    &patch_cells(&head[open + 1..close], indices),
                );
            } else {
                return format!(
                    "{}{}{}",
                    &self.raw[..self.raw.len() - self.raw.trim_start().len()],
                    self.spec.expression(indices, args),
                    &self.raw[self.raw.trim_end().len()..]
                );
            }
        }
        let old = &self.raw[self.offset..];
        let body = old.trim_end();
        if body.starts_with('(') && body.ends_with(')') {
            head.push('(');
            head.push_str(&patch_cells(&body[1..body.len() - 1], args));
            head.push(')');
        } else {
            head.push_str(&patch_cells(body, args));
        }
        head.push_str(&old[body.len()..]);
        head
    }
}

fn headers(doc: &RouteDocument) -> impl Iterator<Item = Header<'_>> {
    doc.index()
        .header_sources
        .iter()
        .filter_map(|(prefix, origin, line)| {
            let f = doc.file(origin.span.file)?;
            let expr = f
                .line(line - 1)?
                .exprs()
                .iter()
                .find(|e| e.id() == origin.node)?;
            parse(expr.raw(), prefix, *origin, *line)
        })
}

fn list_headers(doc: &RouteDocument, a: &Value) -> Result<Value> {
    let filter = a
        .get("kind")
        .map(|_| lookup(text(a, "kind")?).context("unknown declaration"))
        .transpose()?;
    let matches = |s: &Spec| filter.is_none_or(|f| s.kind == f.kind);
    let catalogue = SPECS
        .iter()
        .filter(|s| matches(s))
        .map(|s| {
            json!({
                "kind":s.kind, "indices":s.indices, "arguments":s.args,"repeated":s.repeated
            })
        })
        .collect::<Vec<_>>();
    let start = a["offset"].as_u64().unwrap_or_default() as usize;
    let max = limit(a);
    let mut items = Vec::new();
    let mut total = 0;
    for h in headers(doc).filter(|h| matches(h.spec)) {
        if total >= start && items.len() < max {
            let file = doc.file(h.origin.span.file).context("source")?;
            items.push(json!({"kind":h.spec.kind, "file":file.path(),"line":h.line,"node_id":h.origin.node.0,"raw":h.raw,"indices":h.indices,"arguments":h.args,"computed":h.raw.contains('$')}));
        }
        total += 1;
    }
    Ok(
        json!({"catalogue":catalogue,"items":items,"total":total,"offset":start,"usage":"Use complete arrays in native order. Repeated = variable argument count. Use node_id for update or delete. Choose a CSV copy for legacy RW files."}),
    )
}

fn values(a: &Value, key: &str) -> Result<Option<Vec<String>>> {
    a.get(key)
        .map(|v| {
            v.as_array()
                .context("expected array")?
                .iter()
                .map(|v| match v {
                    Value::Number(n) => Ok(n.to_string()),
                    Value::String(s) => Ok(s.clone()),
                    _ => bail!("expected text or number"),
                })
                .collect()
        })
        .transpose()
}

fn change(doc: &RouteDocument, a: &Value) -> Result<(RouteDocument, CstNodeId, Vec<CstNodeId>)> {
    let mut next = doc.clone();
    let action = text(a, "action")?;
    let old = if action == "insert" {
        ensure!(a.get("node_id").is_none(), "insert by kind");
        None
    } else {
        ensure!(
            matches!(action, "update" | "delete") && a.get("kind").is_none(),
            "update or delete by node_id"
        );
        let node = CstNodeId(a["node_id"].as_u64().context("expected node_id")?);
        let mut found = headers(doc).filter(|h| h.origin.node == node);
        let h = found.next().context("unknown declaration / 找不到指令")?;
        ensure!(
            found.next().is_none()
                && doc
                    .index()
                    .header_sources
                    .iter()
                    .filter(|(_, org, _)| org.node == node)
                    .count()
                    == 1
                && doc.index().command_at(node).is_none()
                && !doc
                    .index()
                    .extra_track
                    .iter()
                    .any(|(_, org)| org.node == node),
            "repeated include / 重複引用"
        );
        ensure!(
            !h.raw.contains('$'),
            "computed declaration / 指令包含運算式"
        );
        Some(h)
    };
    let file = doc
        .file(old.as_ref().map_or(doc.root_id(), |h| h.origin.span.file))
        .context("source")?;
    ensure!(
        !file
            .path()
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("rw"))
            || !bve_core::rw::is_legacy(&file.render()),
        "Convert RW to CSV first / 請先將 RW 轉換為 CSV"
    );
    let spec = if let Some(h) = &old {
        h.spec
    } else {
        lookup(text(a, "kind")?).context("unknown declaration")?
    };
    let node = if action == "delete" {
        ensure!(
            a.get("arguments").is_none() && a.get("indices").is_none(),
            "delete takes only node_id"
        );
        let id = old.context("node")?.origin.node;
        next.batch(&[Patch::Delete(id)])?;
        id
    } else {
        ensure!(
            a.get("arguments").is_some() || a.get("indices").is_some(),
            "provide arguments or indices"
        );
        let indices = values(a, "indices")?
            .or_else(|| old.as_ref().map(|h| h.indices.clone()))
            .unwrap_or_default();
        let args = values(a, "arguments")?
            .or_else(|| old.as_ref().map(|h| h.args.clone()))
            .context("expected arguments")?;
        spec.validate(&indices, &args)?;
        let id = if let Some(h) = old {
            let mut source = file.clone();
            source
                .replace_expr_raw(h.origin.node, h.patched(&indices, &args))
                .context("node")?;
            next.restore_files(&[source])?;
            h.origin.node
        } else {
            next.batch(&[Patch::Insert(None, spec.expression(&indices, &args))])?;
            next.file(doc.root_id())
                .and_then(|f| f.line(0))
                .and_then(|line| line.exprs().first())
                .context("missing insertion")?
                .id()
        };
        ensure!(
            headers(&next).any(|h| h.origin.node == id
                && h.spec.kind == spec.kind
                && h.indices == indices
                && h.args == args),
            "failed declaration round-trip / 指令無法重新讀取"
        );
        id
    };
    // Changing the distance scale intentionally reinterprets positions.
    // Reject a rebuild that loses Track commands even in tolerant mode.
    let mut moved = Vec::new();
    if spec.kind == "Options.UnitOfLength" {
        let ids = |d: &RouteDocument| {
            let mut nodes = d
                .index()
                .track_nodes()
                .map(|(_, origin)| origin.node)
                .collect::<Vec<_>>();
            nodes.sort_unstable();
            nodes
        };
        let before = ids(doc);
        ensure!(
            before == ids(&next),
            "length scale would drop route commands / 更改長度單位會遺失指令"
        );
        moved.extend(before);
    }
    ensure!(
        next.index().options.block_length.0 >= 0.1
            && next.index().extent().0 / next.index().options.block_length.0 <= 2_000_000.,
        "invalid block count / 區塊數目超出限制"
    );
    if matches!(spec.kind, "Options.UnitOfLength" | "Options.BlockLength") {
        ensure!(
            next.index()
                .warnings
                .iter()
                .filter(|w| w.message.starts_with("Skipped expression."))
                .count()
                <= doc
                    .index()
                    .warnings
                    .iter()
                    .filter(|w| w.message.starts_with("Skipped expression."))
                    .count(),
            "invalid route scale / 無效路線比例"
        );
    }
    Ok((next, node, moved))
}

impl EditorApp {
    pub(in crate::app) fn route_field_operation(&mut self, name: &str, a: &Value) -> Result<Value> {
        let h = &self.loaded()?.history;
        if name == "list_route_commands" {
            return list_headers(&h.doc, a);
        }
        ensure!(name == "edit_route_command", "unknown route editor");
        self.require_idle()?;
        let dry = a
            .get("dry_run")
            .map(|v| v.as_bool().context("expected boolean dry_run"))
            .transpose()?
            .unwrap_or(true);
        let (next, id, moved) = change(&h.doc, a)?;
        let diff = h.preview(next.clone(), &moved)?;
        let scene = RouteScene::build(&next)?;
        if !dry && !diff.is_empty() {
            self.route
                .as_mut()
                .context("route")?
                .history
                .transaction(next, None, &moved)?;
            self.present(scene, None);
        }
        Ok(json!({"node_id":id.0,"dry_run":dry,"changed":!diff.is_empty(),"diff":diff}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edits::History;
    use bve_core::{IntegrationMode, IntegrationOptions};

    #[test]
    fn indexed_audio_and_signal_declarations_are_effective_and_reversible() -> Result<()> {
        let text = "With Options
.ObjectVisibility 1
With Train
.Run(5) 1
.Rail(5) 2
Train.Flange(5) 3
With Route
.Signal(1) 40
With Track
0,.Pitch 0
";
        let doc = RouteDocument::from_text("demo.csv", text)?;
        let idx = doc.index();
        assert!(idx.warnings.is_empty(), "{:?}", idx.warnings);
        assert_eq!(idx.options.object_visibility, Some(1));
        assert_eq!(idx.options.run_sounds[&5], 2);
        assert_eq!(idx.options.flange_sounds[&5], 3);
        assert_eq!(idx.options.signal_speeds[&1], 40.);
        let mut h = History::new(doc);
        let (next, _, moved) = change(
            &h.doc,
            &json!({"action":"insert","kind":"Train.Run","indices":[7],"arguments":[4]}),
        )?;
        h.transaction(next, None, &moved)?;
        assert_eq!(h.doc.index().options.run_sounds[&7], 4);
        h.step(false, None)?;
        assert_eq!(h.doc.render_root(), text);
        Ok(())
    }

    #[test]
    fn every_declaration_can_be_inserted_listed_updated_and_removed() -> Result<()> {
        let base = RouteDocument::from_text("route.csv", "With Track\n0,.Pitch 0\n100,.Pitch 0\n")?;
        assert_eq!(SPECS.len(), 70);
        for spec in SPECS {
            let indices = vec![1; spec.indices.len()];
            let args = spec
                .args
                .iter()
                .map(|key| match *key {
                    "xml" => "notice.xml",
                    "file" => "sign.bmp",
                    "object" | "glow" => "wall.b3d",
                    "folder" => "Train (A)",
                    "url" => "https://example.org/train",
                    "gauge_mm" => "1435",
                    "length" => "25",
                    "time" => "10.1234",
                    _ => "1",
                })
                .collect::<Vec<_>>();
            let (next, node, _) = change(
                &base,
                &json!({"action":"insert","kind":spec.kind,"indices":indices,"arguments":args}),
            )
            .with_context(|| spec.kind)?;
            let rows = list_headers(&next, &json!({"kind":spec.kind}))?;
            assert_eq!(rows["total"], 1, "{}", spec.kind);
            assert_eq!(rows["items"][0]["arguments"], json!(args));
            let (next, id, _) = change(
                &next,
                &json!({"action":"update","node_id":node.0,"arguments":args}),
            )?;
            assert_eq!(node, id);
            let (after, _, _) = change(&next, &json!({"action":"delete","node_id":id.0}))?;
            assert_eq!(after.index().commands.len(), 2);
            assert!(headers(&after).next().is_none());
        }
        Ok(())
    }

    #[test]
    fn indexed_declarations_keep_scope_comments_order_and_undo_bytes() -> Result<()> {
        let src="With Structure\r\n  .Pole(1;2).Load A (pole).b3d  , ; keep\r\n$If(0)\r\n.Pole(1;2) ignored.csv\r\n$EndIf()\r\nWith Train\r\n.Timetable(4).Night.Load evening.bmp\r\nWith Track\r\n0,.Pitch 0\n100,.Pitch 0\n";
        let mut h = History::new(RouteDocument::from_text("route.csv", src)?);
        let rows = list_headers(&h.doc, &json!({}))?;
        assert_eq!(rows["total"], 2, "{rows}");
        assert_eq!(rows["items"][0]["indices"], json!(["1", "2"]));
        assert_eq!(rows["items"][1]["kind"], "Train.Timetable.Night");
        let node = &rows["items"][0]["node_id"];
        let (next, _, _) = change(
            &h.doc,
            &json!({"action":"update","node_id":node,"arguments":["B (pole).b3d"]}),
        )?;
        assert_eq!(next.render_root(), src.replace("A (pole)", "B (pole)"));
        h.commit(next, None)?;
        h.step(false, None)?;
        assert_eq!(h.doc.render_root(), src);
        h.step(true, None)?;
        assert_eq!(h.doc.render_root(), src.replace("A (pole)", "B (pole)"));
        let (next, _, _) = change(
            &h.doc,
            &json!({"action":"update","node_id":node,"indices":[0,12]}),
        )?;
        assert!(next
            .render_root()
            .contains(".Pole(0;12).Load B (pole).b3d  , ; keep"));
        Ok(())
    }

    #[test]
    fn starting_direction_and_length_scale_update_the_world() -> Result<()> {
        let doc = RouteDocument::from_text(
            "route.csv",
            "With Options\n.StartingDirection 1;0\nWith Track\n0,.Pitch 0\n100,.Pitch 0\n",
        )?;
        for mode in [IntegrationMode::SmoothPchip, IntegrationMode::OpenBveBlock] {
            let spline = doc
                .index()
                .integrate(IntegrationOptions::to(TrackPos(100.)).with_mode(mode))?;
            let pos = spline
                .follow(TrackPos(50.))
                .context("frame")?
                .world_position;
            assert!((pos.x - 50.).abs() < 1e-8 && pos.z.abs() < 1e-8);
        }
        let (next, _, moved) = change(
            &doc,
            &json!({"action":"insert","kind":"Options.UnitOfLength","arguments":[2]}),
        )?;
        assert_eq!(next.index().extent().0, 200.);
        let mut history = History::new(doc);
        history.transaction(next, None, &moved)?;
        history.step(false, None)?;
        assert_eq!(history.doc.index().extent().0, 100.);
        Ok(())
    }

    #[test]
    fn unsafe_and_malformed_declarations_do_not_apply() -> Result<()> {
        let doc = RouteDocument::from_text("route.csv", "With Track\n0,.Pitch 0\n100,.Pitch 0\n")?;
        for (kind, args) in [
            ("Route.Comment", json!(["text,Track.Pitch 4"])),
            ("Route.Comment", json!(["$Include(a)"])),
            ("Route.TfoXML", json!(["../test.xml"])),
            ("Options.UnitOfLength", json!([0])),
            ("Options.StartingDirection", json!([0, 0])),
            ("Route.Temperature", json!([-280])),
            ("Route.Pressure", json!([140])),
            ("Route.AmbientLight", json!([255, 256, 0])),
            ("Route.StartTime", json!(["10.7788"])),
            ("Train.Folder", json!(["C:\\Train"])),
            ("Cycle.Ground", json!([1])),
            ("Options.ReverseDirection", json!([-1])),
            ("Track.Rail", json!([1])),
        ] {
            assert!(
                change(
                    &doc,
                    &json!({"action":"insert","kind":kind,"arguments":args})
                )
                .is_err(),
                "{kind}"
            );
        }
        Ok(())
    }

    #[test]
    fn patch_preserves_native_separators_and_parentheses() -> Result<()> {
        let src = "With Route\n.AmbientLight(1 ;  2;3),;keep\n";
        let doc = RouteDocument::from_text("a.csv", src)?;
        let id = headers(&doc).next().context("light")?.origin.node.0;
        let (next, _, _) = change(
            &doc,
            &json!({"action":"update","node_id":id,"arguments":[1,200,3]}),
        )?;
        assert_eq!(next.render_root(), src.replace("2;3", "200;3"));
        Ok(())
    }

    #[test]
    fn nested_includes_inherit_namespace_and_ambiguous_edits_are_rejected() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("route.csv");
        let sheet = dir.path().join("inner.csv");
        let inner = ".Signal(3).Set 25,;keep\n";
        std::fs::write(&sheet, inner)?;
        std::fs::write(dir.path().join("outer.csv"), "$Include(inner.csv)\n")?;
        let src = "With Route\n$Include(outer.csv)\nWith Track\n0,.Pitch 0\n100,.Pitch 0\n";
        std::fs::write(&root, src)?;
        let doc = RouteDocument::load(&root)?;
        let hdr = headers(&doc).next().context("source")?;
        assert_eq!(hdr.spec.kind, "Route.Signal");
        let (next, _, _) = change(
            &doc,
            &json!({"action":"update","node_id":hdr.origin.node.0,"arguments":[45]}),
        )?;
        assert_eq!(next.render_root(), src);
        assert_eq!(
            next.file(hdr.origin.span.file).context("child")?.render(),
            inner.replace("25", "45")
        );
        assert_eq!(std::fs::read_to_string(&sheet)?, inner);
        std::fs::write(
            &root,
            src.replace("With Track", "$Include(outer.csv)\nWith Track"),
        )?;
        let repeated = RouteDocument::load(&root)?;
        let id = headers(&repeated).next().context("repeated")?.origin.node.0;
        assert!(change(&repeated, &json!({"action":"delete","node_id":id})).is_err());
        Ok(())
    }

    #[test]
    fn aliases_keep_their_native_spelling_and_rebuild_preview() -> Result<()> {
        let src="With Train\n.Gauge(1435)\n.RunInterval 300;600\nWith Texture\n.Background(1).X 6\nCycle.Ground(0).Params 1;2\nOptions.EnableHacks 1\nWith Track\n0,.Pitch 0\n100,.Pitch 0\n";
        let doc = RouteDocument::from_text("route.csv", src)?;
        assert_eq!(
            headers(&doc).map(|h| h.spec.kind).collect::<Vec<_>>(),
            [
                "Route.Gauge",
                "Train.Interval",
                "Structure.Back.X",
                "Cycle.Ground",
                "Options.EnableBveTsHacks"
            ]
        );
        let gauge = headers(&doc).next().context("source")?.origin.node.0;
        let (next, _, _) = change(
            &doc,
            &json!({"action":"update","node_id":gauge,"arguments":[1520]}),
        )?;
        assert_eq!(next.render_root(), src.replace("1435", "1520"));
        assert_eq!(next.index().options.gauge.0, 1.52);
        assert_eq!(next.index().traffic[0].name, "train.interval");
        assert_eq!(
            next.index().ground_cycles[&bve_core::StructureId(0)].len(),
            2
        );
        Ok(())
    }
}
