//! Domain operations shared by the interactive command line and MCP.
//! Neither surface accepts operating-system commands.
mod announcements;
pub(super) mod fields;
pub(super) mod route;
mod settings;
mod timetable;
mod view;
use super::*;
use anyhow::{bail, ensure};
use bve_core::CstNodeId;
use serde_json::{json, Value};
use std::io::Write as _;

pub(super) const COMMANDS: &[&str] = &[
    "help",
    "status",
    "open",
    "reload",
    "tp",
    "station",
    "select",
    "inspect-block",
    "warnings",
    "set-time",
    "play",
    "pause",
    "snap",
    "undo",
    "redo",
];

fn entity(e: &Entity) -> Value {
    json!({
        "id":e.id, "kind":e.kind.label(), "label":e.label, "track_pos":e.track_pos, "rail":e.rail,
        "file":e.provenance.file, "line":e.provenance.line, "node_id":e.provenance.node.map(|n|n.0), "raw":e.provenance.raw,
        "asset":e.asset.as_ref().map(|a|&a.resolved), "source_track_pos":e.source_track_pos, "details":e.details,
        "pose":e.pose.map(|p|json!({"x":p.x,"y":p.y,"yaw":p.yaw,"pitch":p.pitch,"roll":p.roll})),
        "bounds":[e.bounds.min,e.bounds.max]
    })
}
fn text<'a>(a: &'a Value, k: &str) -> Result<&'a str> {
    a[k].as_str()
        .filter(|v| !v.is_empty())
        .with_context(|| format!("expected {k}"))
}
fn number(a: &Value, k: &str) -> Result<f64> {
    a[k].as_f64()
        .filter(|n| n.is_finite())
        .with_context(|| format!("expected finite {k}"))
}
fn limit(a: &Value) -> usize {
    a["limit"].as_u64().unwrap_or(100).min(4096) as usize
}

// The parser opens legacy routes liberally. A new edit must not introduce
// a recovery, append ignored arguments, or overflow the render boundary.
fn edit_value(
    kind: &bve_core::RouteCommandKind,
    raw: &str,
    index: usize,
    input: &Value,
) -> Result<String> {
    use bve_core::RouteCommandKind as K;
    let invocation = bve_core::parse_invocation(raw).context("not a simple command")?;
    let slots: usize = match kind {
        K::Pitch(_) | K::Height(_) | K::Ground(_) => 1,
        K::Curve(_) => 2,
        K::Rail(r) => match r.action {
            bve_core::RailAction::TypeChange => 2,
            bve_core::RailAction::End => 3,
            _ => 4,
        },
        K::Pole(p) => {
            if p.spec.is_some() {
                5
            } else {
                1
            }
        }
        K::Wall(w) => {
            if matches!(w.action, bve_core::WallAction::End) {
                1
            } else {
                3
            }
        }
        K::Dike(d) => {
            if matches!(d.action, bve_core::WallAction::End) {
                1
            } else {
                3
            }
        }
        K::Crack(_) | K::Limit(_) => 3,
        K::Form(_) | K::Stop(_) => 4,
        K::FreeObj(_) | K::SigF(_) | K::FunctionalSignal(_) => 7,
        K::Beacon(_) => 9,
        K::Station(_) => {
            if invocation.name.to_ascii_lowercase().ends_with(".station") {
                6
            } else {
                12
            }
        }
        K::Section(_) => invocation.args.len(),
    };
    ensure!(
        index < slots,
        "argument_index outside {} (0..{})",
        kind.canonical_name(),
        slots.saturating_sub(1)
    );
    let value = match input {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => bail!("expected numeric value"),
    };
    ensure!(value.len() <= 512, "argument too long");
    let n = value.parse::<f64>().context("expected numeric argument")?;
    let is_zero = n == 0.
        && !value
            .split(['e', 'E'])
            .next()
            .unwrap_or_default()
            .bytes()
            .any(|b| matches!(b, b'1'..=b'9'));
    // Also avoid a tiny non-zero radius/interval producing an infinite reciprocal.
    ensure!(
        is_zero || (f64::from(f32::MIN_POSITIVE)..=f64::from(f32::MAX)).contains(&n.abs()),
        "argument outside renderable range"
    );
    Ok(value)
}
fn thumbnail(img: &image::RgbaImage) -> Result<String> {
    use base64::Engine;
    let scale = (480. / f64::from(img.width()))
        .min(270. / f64::from(img.height()))
        .min(1.);
    let dim = |n: u32| (f64::from(n) * scale).round().max(1.) as u32;
    let thumb = image::imageops::thumbnail(img, dim(img.width()), dim(img.height()));
    let mut bytes = std::io::Cursor::new(Vec::new());
    thumb.write_to(&mut bytes, image::ImageFormat::Png)?;
    Ok(base64::engine::general_purpose::STANDARD.encode(bytes.into_inner()))
}

impl EditorApp {
    pub(super) fn require_idle(&self) -> Result<()> {
        ensure!(self.local.is_none(), "finish local asset editing first");
        ensure!(
            !self.studio.table.pending_service(),
            "apply or discard the pending train service first"
        );
        ensure!(
            !self.studio.table.pending_announcement(),
            "apply or reset the announcement draft first"
        );
        let preview = self.work.current.as_ref().is_some_and(|draft| {
            self.route.as_ref().is_some_and(|r| {
                crate::tools::Draft::read(&r.history.doc, draft.node).as_ref() != Some(draft)
            })
        });
        ensure!(
            !preview
                && !self.work.gizmo.active()
                && self.work.diff.is_none()
                && self.work.discard.is_none(),
            "finish the current edit first"
        );
        Ok(())
    }

    fn loaded(&self) -> Result<&LoadedRoute> {
        self.route.as_ref().context("open a route first")
    }
    fn selection(&self) -> Value {
        self.route
            .as_ref()
            .and_then(|r| r.scene.entity(self.selected?))
            .map(entity)
            .or_else(|| {
                self.work
                    .current
                    .as_ref()
                    .map(|d| json!({"node_id":d.node.0}))
            })
            .unwrap_or_default()
    }
    fn status(&self) -> Value {
        let pose = self
            .current_pose()
            .map(|p| json!({"position":p.position,"forward":p.forward,"up":p.up}));
        let route=self.route.as_ref().map(|r|{
            json!({
                "path":r.scene.route_path, "extent":r.scene.extent, "encoding":r.scene.root_encoding,
                "block_length":r.scene.block_length, "entities":r.scene.entities.len(), "stations":r.scene.station_jumps.len(),
                "warnings":r.route_warnings.len(), "loaded":r.library.loaded_count(), "failed":r.library.failed_count(),
                "planned":self.planned_jobs, "completed":self.asset_events, "streaming":self.streaming, "dirty":self.is_dirty()
            })
        });
        json!({
            "local_asset":self.local.as_ref().map(|e|e.status()),"last_asset_reload":self.reload_notice,"route":route,"selection":self.selection(),"track_pos":self.track_pos,"rail":self.track_rail,
            "fps":self.fps, "route_load_ms":self.route_load_ms,"scene_build_ms":self.scene_build_ms, "camera":pose,"mode":format!("{:?}",self.mode),"time_seconds":self.studio.time,"playing":self.studio.play,
            "draw_distance_m":self.settings.draw_distance_m,
            "last_frame":{"draw_calls":self.last_stats.draw_calls,"visible_instances":self.last_stats.visible_instances,
                "distance_culled":self.last_stats.distance_culled,"frustum_culled":self.last_stats.frustum_culled,
                "cpu_ms":self.last_stats.total_ms},
            "adapter":self.wgpu_state.adapter.get_info().name,"bridge_port":self.bridge.as_ref().map(|b|b.port)
        })
    }
    pub(super) fn teleport(&mut self, pos: TrackPos, rail: RailIndex) -> Result<()> {
        let scene = &self.loaded()?.scene;
        ensure!(
            (0.0..=scene.extent).contains(&pos.0)
                && scene.spline.secondary_rail_at(rail, pos).is_some(),
            "track position or rail outside route"
        );
        self.mode = CameraMode::TrackFollow;
        self.mode_before_ui = self.mode;
        self.track_pos = pos.0;
        self.reference_track_pos = pos.0;
        self.track_rail = rail.0;
        self.track_view = TrackView::Cab;
        self.cached_pose = self.current_pose();
        self.selected_jump = None;
        Ok(())
    }
    fn query(&self, pos: TrackPos) -> Result<Value> {
        let s = &self.loaded()?.scene;
        ensure!((0.0..=s.extent).contains(&pos.0), "outside route");
        let f = s.spline.follow(pos).context("no frame")?;
        let mut rails = vec![0];
        rails.extend(
            s.spline
                .secondary_rails()
                .spans()
                .iter()
                .filter(|r| r.contains(pos))
                .map(|r| r.rail.0),
        );
        rails.sort_unstable();
        rails.dedup();
        Ok(json!({
            "track_pos":pos.0,"world_position":f.world_position,"direction":f.direction,"side":f.side,
            "up":f.up,"yaw_rad":f.yaw.0,"radius":f.radius.0,"pitch_permille":f.pitch_permille.0,
            "cant_m":f.cant.0,"cant_rad":f.cant_angle.0,"active_rails":rails
        }))
    }
    fn inspect(&self, start: TrackPos, end: TrackPos) -> Result<Value> {
        ensure!(
            start.is_finite() && end.is_finite() && start.0 >= 0. && end >= start,
            "invalid interval"
        );
        let route = self.loaded()?;
        let entities: Vec<_> = route
            .scene
            .entities
            .iter()
            .filter(|e| (start.0..=end.0).contains(&e.track_pos))
            .map(entity)
            .collect();
        let commands: Vec<_> = route
            .history
            .doc
            .index()
            .commands
            .iter()
            .filter(|c| (start..=end).contains(&c.track_pos))
            .map(|c| json!({"node_id":c.origin.node.0,"track_pos":c.track_pos.0,"command":c.kind}))
            .collect();
        Ok(json!({"start_m":start.0,"end_m":end.0,"entities":entities,"commands":commands}))
    }
    fn search(&self, a: &Value) -> Result<Value> {
        let route = self.loaded()?;
        let q = a["keyword"].as_str().unwrap_or("").to_lowercase();
        let missing = a["missing_only"].as_bool().unwrap_or(false);
        let mut rows = std::collections::BTreeSet::new();
        let mut add = |kind: &str, path: String, err: Option<&str>| {
            if (!missing || err.is_some()) && path.to_lowercase().contains(&q) {
                rows.insert((kind.to_owned(), path, err.map(str::to_owned)));
            }
        };
        for (key, asset) in &route.library.assets {
            if asset.parts.is_empty() && !asset.stats.animated && !asset.textures.is_empty() {
                continue;
            } // background
            add("mesh", key.path().display().to_string(), None);
            for part in &asset.parts {
                if part.source_path != key.path() {
                    add("mesh", part.source_path.display().to_string(), None)
                }
            }
            for w in &asset.warnings {
                if let Some(info) = w.strip_prefix("texture not found for ") {
                    if let Some((src, path)) = info.split_once(": ") {
                        let attempted = Path::new(src)
                            .parent()
                            .unwrap_or(Path::new("."))
                            .join(path.replace('\\', "/"));
                        add("texture", attempted.display().to_string(), Some(w));
                    }
                } else if let Some((_, path)) = w.split_once("not found: ") {
                    let attempted = key
                        .path()
                        .parent()
                        .unwrap_or(Path::new("."))
                        .join(path.replace('\\', "/"));
                    add("mesh", attempted.display().to_string(), Some(w));
                } else if let Some((path, _)) = w
                    .strip_prefix("animated part ")
                    .and_then(|w| w.split_once(" failed: "))
                {
                    add("mesh", path.into(), Some(w));
                }
            }
        }
        for (key, e) in &route.library.failed {
            add("mesh", key.path().display().to_string(), Some(e))
        }
        for a in route
            .history
            .doc
            .index()
            .assets
            .entries()
            .iter()
            .filter(|a| !a.exists)
        {
            add(
                if a.background_index().is_some() {
                    "texture"
                } else {
                    "mesh"
                },
                a.resolved_path.display().to_string(),
                Some("missing"),
            )
        }
        for t in route.library.textures() {
            add(
                "texture",
                t.key.path.path().display().to_string(),
                t.image
                    .as_ref()
                    .err()
                    .map(String::as_str)
                    .or_else(|| self.renderer.texture_failure(&t.key)),
            )
        }

        let total = rows.len();
        let matches:Vec<_>=rows.into_iter().take(limit(a)).map(|(kind,path,error)|{
 json!({"kind":kind,"path":path,"loaded":error.is_none(),"error":error})
 }).collect();
        Ok(json!({"streaming":self.streaming,"total":total,"matches":matches}))
    }
    fn edit_cst(&mut self, a: &Value) -> Result<Value> {
        self.require_idle()?;
        let route = self.loaded()?;
        let doc = &route.history.doc;
        let node = CstNodeId(a["node_id"].as_u64().context("node_id")?);
        let command = doc
            .index()
            .command_at(node)
            .context("not an active Track command")?;
        let file = doc.file(command.origin.span.file).context("file")?;
        let before = file.expr(node).context("node")?.raw();
        let index = a["argument_index"]
            .as_u64()
            .filter(|i| *i < 64)
            .context("argument_index must be 0..63")? as usize;
        let value = edit_value(&command.kind, before, index, &a["value"])?;
        let mut next = doc.clone();
        next.set_argument(node, index, &value)?;
        let line = file.line_number_of_node(node).context("source line")?;
        for warning in &next.index().warnings {
            if warning.file == file.path()
                && warning.line == line
                && !doc.index().warnings.contains(warning)
            {
                bail!("{}:{} {}", warning.file.display(), line, warning.message);
            }
        }
        let changed = next.file(file.id()).context("file")?;
        changed.render_bytes()?;
        let after = changed.expr(node).context("node")?.raw();
        let scene = RouteScene::build(&next)?;
        let dry = a
            .get("dry_run")
            .map(|v| v.as_bool().context("expected dry_run boolean"))
            .transpose()?
            .unwrap_or(true);
        let result = json!({"node_id":node.0,"file":file.path(),"line":line,"dry_run":dry,"changed":before!=after,"diff":format!("-{before}\n+{after}")});
        if !dry && before != after {
            let selection = self.work.current.as_ref().map(|d| d.node);
            self.route
                .as_mut()
                .context("route")?
                .history
                .commit(next, selection)?;
            self.present(scene, Some(node));
        }
        Ok(result)
    }
    fn capture_png(&mut self, a: &Value) -> Result<Value> {
        ensure!(
            !self.streaming,
            "assets still streaming, retry when completed"
        );
        let path = a
            .get("path")
            .map(|_| text(a, "path").and_then(|p| std::path::absolute(p).map_err(Into::into)))
            .transpose()?;
        let include_thumbnail = a
            .get("thumbnail")
            .map(|v| v.as_bool().context("expected thumbnail boolean"))
            .transpose()?
            .unwrap_or(path.is_none());
        ensure!(
            include_thumbnail || path.is_some(),
            "provide path or request thumbnail"
        );
        if let Some(p) = &path {
            ensure!(
                p.extension().is_some_and(|s| s.eq_ignore_ascii_case("png")) && !p.try_exists()?,
                "choose a new .png file"
            );
            crate::edits::check_destination(p)?;
        }
        let (w, h) = self
            .renderer
            .target()
            .map_or((1600, 900), |t| (t.width(), t.height()));
        let size = |key: &str, d: u32| {
            a.get(key).map_or(Ok(u64::from(d)), |v| {
                v.as_u64().context("integer dimensions required")
            })
        };
        let (w, h) = (size("width", w)?, size("height", h)?);
        ensure!(
            (1..=4096).contains(&w) && (1..=4096).contains(&h),
            "dimensions must be 1..4096"
        );
        let (w, h) = (w as u32, h as u32);
        let pose = if a.get("track_pos").is_some() {
            let (pos, rail) = camera_args(a)?;
            let s = &self.loaded()?.scene;
            ensure!(
                (0.0..=s.extent).contains(&pos.0)
                    && s.spline.secondary_rail_at(rail, pos).is_some(),
                "invalid camera"
            );
            track_follow_pose(
                &s.spline,
                &TrackCameraState {
                    track_pos: pos.0,
                    rail,
                    view: TrackView::Cab,
                },
                DEFAULT_FOV_Y_RAD,
                DEFAULT_NEAR,
                DEFAULT_FAR,
            )
        } else {
            ensure!(a.get("rail").is_none(), "rail requires track_pos");
            self.current_pose()
        }
        .context("no camera")?;
        let scope = self
            .wgpu_state
            .device
            .push_error_scope(wgpu::ErrorFilter::Validation);
        if self.local.is_some() {
            self.local_extras();
        } else {
            self.renderer.extras.clear();
            self.renderer.hidden.clear();
            self.scene_extras(
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32)),
                pose,
                usize::MAX,
            );
        }
        let route = self.route.as_ref().context("route")?;
        self.graphics.reset();
        self.renderer.ensure_target(w, h);
        self.renderer.upload_all(&route.library);
        self.last_stats = self.renderer.render(&FrameInput {
            scene: &route.scene,
            library: &route.library,
            pose: &pose,
            settings: &self.settings,
            selected_entity: self.selected.filter(|_| self.local.is_none()),
        });
        let rgba = self.renderer.read_target_rgba().map_err(anyhow::Error::msg);
        let err = pollster::block_on(scope.pop()).map(|e| e.to_string());
        logging::validation(err.as_deref());
        if let Some(e) = err {
            bail!(e)
        }
        let img = image::RgbaImage::from_raw(w, h, rgba?).context("invalid readback")?;
        if let Some(p) = &path {
            let mut tmp = tempfile::NamedTempFile::new_in(p.parent().context("parent")?)?;
            img.write_to(&mut tmp, image::ImageFormat::Png)?;
            tmp.flush()?;
            tmp.persist_noclobber(p)?;
        }
        let mut out = json!({"path":path,"width":w,"height":h,"position":pose.position});
        if include_thumbnail {
            out["thumbnail"] = json!(thumbnail(&img)?);
        }
        Ok(out)
    }
    pub(super) fn operation(&mut self, name: &str, a: &Value) -> Result<Value> {
        self.poll_stream();
        if self.local.is_some() {
            ensure!(
                !matches!(
                    name,
                    "teleport_camera"
                        | "set_camera"
                        | "configure_workspace"
                        | "pick_viewport"
                        | "jump_to_source"
                        | "clear_selection"
                        | "set_playback"
                        | "configure_view"
                        | "animation_bench"
                        | "preview_signal"
                ),
                "finish local editing first"
            );
        }
        match name {
            "convert_legacy_route" => legacy::convert(
                Path::new(text(a, "path")?),
                a["output_path"].as_str().map(Path::new),
            ),
            "edit_companion_fields" => companion::transform(a),
            "inspect_asset_mesh" => self.inspect_asset_mesh(a),
            "asset_reload" => Ok(self.reload_notice.clone()),
            "get_editor_status" => Ok(self.status()),
            "get_route_settings" => self.route_settings(),
            "edit_route_settings" => self.edit_settings(a),
            "selection" => Ok(self.selection()),
            "stations" => Ok(json!(self
                .loaded()?
                .scene
                .station_jumps
                .iter()
                .map(|s| json!({"name":s.name,"track_pos":s.track_pos,"id":s.entity}))
                .collect::<Vec<_>>())),
            "list_route_warnings" => Ok(json!(self
                .loaded()?
                .route_warnings
                .iter()
                .take(limit(a))
                .collect::<Vec<_>>())),
            "get_recent_logs" => {
                let level = a
                    .get("level")
                    .map(|v| v.as_str().context("level")?.parse::<Level>())
                    .transpose()?;
                let q = a["keyword"].as_str().unwrap_or("").to_lowercase();
                let mut logs = logging::entries()
                    .into_iter()
                    .rev()
                    .filter(|e| {
                        level.is_none_or(|l| l == e.level) && e.text.to_lowercase().contains(&q)
                    })
                    .take(limit(a))
                    .map(|e| e.text.clone())
                    .collect::<Vec<_>>();
                logs.reverse();
                Ok(json!(logs))
            }
            "query_track_frame" => self.query(TrackPos(number(a, "track_pos")?)),
            "inspect_block_entities" => self.inspect(
                TrackPos(number(a, "start_m")?),
                TrackPos(number(a, "end_m")?),
            ),
            "teleport_camera" => {
                let (pos, rail) = camera_args(a)?;
                self.teleport(pos, rail)?;
                Ok(self.status())
            }
            "open_route" | "reload" => {
                self.require_idle()?;
                ensure!(!self.is_dirty(), "unsaved edits");
                let path = if name == "reload" {
                    self.route_path.clone().context("no route")?
                } else {
                    PathBuf::from(text(a, "path")?)
                };
                ensure!(
                    route_file(&path) && path.is_file(),
                    "expected .csv or .rw route"
                );
                self.load_route(&path, name == "reload")?;
                self.browser.open = false;
                Ok(self.status())
            }
            "search_assets" => self.search(a),
            "capture_viewport_png" => self.capture_png(a),
            "decode_or_pack_beacon" => crate::payload::transform(a),
            "apply_route_cst_edit" => self.edit_cst(a),
            "list_announcements" => self.list_announcements(),
            "edit_announcement" => self.edit_announcement(a),
            "select_entity" => {
                self.require_idle()?;
                let id = usize::try_from(a["id"].as_u64().context("id")?)?;
                self.loaded()?.scene.entity(id).context("unknown entity")?;
                self.selected = Some(id);
                self.selected_hit = None;
                self.select_entity();
                Ok(self.selection())
            }
            "set_playback" => self.playback_settings(a),
            "set_camera"
            | "pick_viewport"
            | "configure_view"
            | "configure_workspace"
            | "preview_signal"
            | "animation_bench"
            | "review_changes"
            | "clear_selection"
            | "get_diagnostics"
            | "jump_to_source" => self.view_operation(name, a),
            "list_route_commands" | "edit_route_command" => self.route_field_operation(name, a),
            "list_track_tools" | "edit_track_command" | "edit_alignment" | "create_crossover" => {
                self.route_operation(name, a)
            }
            "get_timetable" | "edit_timetable" | "edit_train_service" => {
                self.traffic_operation(name, a)
            }
            "list_object_declarations"
            | "register_object"
            | "convert_object_pack"
            | "preview_object_import"
            | "edit_spline_run" => {
                if name != "list_object_declarations" {
                    self.require_idle()?;
                }
                self.object_operation(name, a)
            }
            "undo" | "redo" => {
                self.require_idle()?;
                self.loaded()?;
                self.history_step(name == "redo")?;
                Ok(self.status())
            }
            "save_route_copy" => {
                self.require_idle()?;
                let path = std::path::absolute(text(a, "path")?)?;
                crate::edits::check_destination(&path)?;
                ensure!(!path.try_exists()?, "destination must be a new directory");
                self.route
                    .as_mut()
                    .context("route")?
                    .history
                    .save(Some(&path), false)?;
                Ok(json!({"directory":path}))
            }
            _ => bail!("unknown operation"),
        }
    }
    pub(super) fn repl(&mut self, line: &str) -> Result<String> {
        let (cmd, tail) = line
            .trim()
            .split_once(char::is_whitespace)
            .unwrap_or((line.trim(), ""));
        let tail = tail.trim();
        let tail = if tail.starts_with('"') || tail.ends_with('"') {
            tail.strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .context("unmatched quote")?
        } else {
            tail
        };
        let words = tail.split_whitespace().collect::<Vec<_>>();
        let result = match (cmd, words.as_slice()) {
            ("help", []) => {
                return Ok(concat!(
                "status · open <path> · reload · tp <m> [rail] · station <name>\n",
                "select <kind> <id> · inspect-block <m> · warnings [limit] · set-time HH:MM:SS\n",
                "play · pause · snap <new.png> · undo · redo"
            )
                .into())
            }
            ("welcome", []) => {
                let route = self
                    .route
                    .as_ref()
                    .map(|r| r.scene.route_path.display().to_string())
                    .unwrap_or_else(|| tr(self.locale, "No route open", "尚未開啟路線").to_owned());
                let bridge = self.bridge.as_ref().map_or_else(
                    || tr(self.locale, "Off", "關閉").to_owned(),
                    |b| format!("127.0.0.1:{}", b.port),
                );
                return Ok(format!("openBVE Studio   |   {}   |   MCP {bridge}\n{route}\n{:.3} km   {} {}\n\n  studio help     studio status     studio station SHT     studio tp 27000\n  {}\n",tr(self.locale,"Live editor","即時編輯器"),self.track_pos/1000.,tr(self.locale,"Rail","軌道"),self.track_rail,tr(self.locale,"Use studio before editor commands. Other input goes to your shell.","編輯器指令請加上 studio 前綴，其他輸入由系統殼層執行。")));
            }
            ("status", []) => self.status(),
            ("open", _) => self.operation("open_route", &json!({"path":tail}))?,
            ("reload" | "undo" | "redo", []) => self.operation(cmd, &json!({}))?,
            ("tp", [m] | [m, _]) => {
                self.require_idle()?;
                self.teleport(
                    TrackPos(m.parse()?),
                    RailIndex(words.get(1).map(|s| s.parse()).transpose()?.unwrap_or(0)),
                )?;
                json!({"track_pos":self.track_pos,"rail":self.track_rail})
            }
            ("station", [_, ..]) => {
                self.require_idle()?;
                let i = self
                    .loaded()?
                    .scene
                    .station_jumps
                    .iter()
                    .position(|s| s.name.eq_ignore_ascii_case(tail))
                    .context("unknown station")?;
                self.jump_to_station(i);
                self.selection()
            }
            ("select", [kind, id]) => {
                self.require_idle()?;
                let id = id.parse()?;
                let e = self.loaded()?.scene.entity(id).context("unknown entity")?;
                ensure!(e.kind.label().eq_ignore_ascii_case(kind), "kind mismatch");
                self.operation("select_entity", &json!({"id":id}))?
            }
            ("inspect-block", [m]) => {
                let m = m.parse::<f64>()?;
                let scene = &self.loaded()?.scene;
                ensure!((0.0..=scene.extent).contains(&m), "outside route");
                let length = scene.block_length;
                let start = (m / length).floor() * length;
                self.inspect(TrackPos(start), TrackPos(start + length))?
            }
            ("warnings", [] | [_]) => {
                let limit = words
                    .first()
                    .map(|s| s.parse::<u64>())
                    .transpose()?
                    .unwrap_or(20);
                self.operation("list_route_warnings", &json!({"limit":limit}))?
            }
            ("set-time", [t]) => self.operation("set_playback", &json!({"time":t}))?,
            ("play" | "pause", []) => {
                self.operation("set_playback", &json!({"playing":cmd=="play"}))?
            }
            ("snap", [_, ..]) => self.capture_png(&json!({"path":tail}))?,
            _ => bail!("Invalid command or arguments. Type help."),
        };
        Ok(serde_json::to_string_pretty(&result)?)
    }
}
fn camera_args(a: &Value) -> Result<(TrackPos, RailIndex)> {
    Ok((
        TrackPos(number(a, "track_pos")?),
        RailIndex(u32::try_from(a.get("rail").map_or(Ok(0), |v| {
            v.as_u64().context("expected nonnegative rail")
        })?)?),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_camera_rails_are_never_treated_as_primary() -> Result<()> {
        for rail in [json!(-1), json!(0.5), json!(4294967296_u64), json!("zero")] {
            assert!(camera_args(&json!({"track_pos":42,"rail":rail})).is_err());
        }
        assert_eq!(
            camera_args(&json!({"track_pos":45678.0005}))?,
            (TrackPos(45678.0005), RailIndex::PRIMARY)
        );
        Ok(())
    }

    #[test]
    fn cst_edit_only_accepts_numeric_slots_with_renderable_values() -> Result<()> {
        let doc =
            RouteDocument::from_text("commands.csv", "With Track\n0,.Curve 300;0\n100,.Pitch 2\n")?;
        let curve = &doc.index().commands.first().context("curve")?.kind;
        let raw = ".Curve 300;0";
        assert_eq!(edit_value(curve, raw, 0, &json!("-420.05"))?, "-420.05");
        assert_eq!(edit_value(curve, raw, 1, &json!(0))?, "0");
        assert!(edit_value(curve, raw, 2, &json!(42)).is_err());
        for invalid in [
            "inf",
            "NaN",
            "1e350",
            "1e299",
            "1e-400",
            "1;2",
            "1\n$Include(x)",
        ] {
            assert!(edit_value(curve, raw, 0, &json!(invalid)).is_err());
        }
        Ok(())
    }

    #[test]
    fn thumbnail_preserves_aspect_and_uses_png() -> Result<()> {
        use base64::Engine;
        let img = image::RgbaImage::new(600, 600);
        let data = base64::engine::general_purpose::STANDARD.decode(thumbnail(&img)?)?;
        let decoded = image::load_from_memory_with_format(&data, image::ImageFormat::Png)?;
        assert_eq!((decoded.width(), decoded.height()), (270, 270));
        Ok(())
    }
}
