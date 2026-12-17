//! Newline-delimited MCP stdio. The local proxy negotiates its own MCP
//! session, forwarding only domain calls to a bounded GUI frame queue.
use super::*;
use anyhow::{bail, ensure};
use crossbeam_channel::{bounded, Receiver, Sender};
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::Arc,
    thread,
    time::Duration,
};

const ASSET_RELOAD_URI: &str = "bve://asset/reload";
const RESOURCES: [(&str, &str, &str); 6] = [
    (ASSET_RELOAD_URI, "Last GUI asset reload", "asset_reload"),
    ("bve://logs/latest", "Recent log entries", "get_recent_logs"),
    (
        "bve://route/summary",
        "Current workspace",
        "get_editor_status",
    ),
    (
        "bve://route/warnings",
        "Route diagnostics",
        "list_route_warnings",
    ),
    ("bve://route/stations", "Station positions", "stations"),
    ("bve://editor/selection", "Inspector selection", "selection"),
];

struct Tool {
    name: &'static str,
    description: &'static str,
    // A trailing ? marks optional parameters.
    args: &'static [(&'static str, &'static str)],
}
const TOOLS: &[Tool] = &[
    Tool {
        name: "inspect_asset_mesh",
        description: "Read mesh geometry statistics, material metadata or animation details. Supply a path or scene entity id, or omit both for the active local asset or selection.",
        args: &[("path","string?"), ("id","integer?")],
    },
    Tool {
        name: "get_editor_status",
        description: "Route, decoding progress, camera, GPU and selection. Check streaming before a live capture.",
        args: &[],
    },
    Tool {
        name: "open_route",
        description: "Open a CSV/RW route from a local path. Refuses to discard dirty edits.",
        args: &[("path", "string")],
    },
    Tool {
        name: "get_recent_logs",
        description: "Read recent lines in chronological order. Optional exact level and case-insensitive keyword.",
        args: &[("level", "string?"), ("keyword", "string?"), ("limit", "integer?")],
    },
    Tool {
        name: "list_route_warnings",
        description: "Get route diagnostics with source file and line.",
        args: &[("limit", "integer?")],
    },
    Tool {
        name: "query_track_frame",
        description: "Native left-handed f64 main track frame and active rail IDs at track_pos in metres.",
        args: &[("track_pos", "number")],
    },
    Tool {
        name: "inspect_block_entities",
        description: "List entities and editable Track commands with node_id in inclusive metre interval.",
        args: &[("start_m", "number"), ("end_m", "number")],
    },
    Tool {
        name: "search_assets",
        description: "Look up decoded or missing mesh and texture references by keyword.",
        args: &[("keyword", "string?"), ("missing_only", "boolean?"), ("limit", "integer?")],
    },
    Tool {
        name: "teleport_camera",
        description: "Move track-follow camera to a position in metres on an active rail (default 0).",
        args: &[("track_pos", "number"), ("rail", "integer?")],
    },
    Tool {
        name: "capture_viewport_png",
        description: "Render current camera or cab at track_pos. Optional new PNG path, dimensions (1–4096), and base64 thumbnail (default if no path).",
        args: &[("path", "string?"), ("track_pos", "number?"), ("rail", "integer?"), ("width", "integer?"), ("height", "integer?"), ("thumbnail", "boolean?")],
    },
    Tool {
        name: "decode_or_pack_beacon",
        description: "Decode 32-bit payload. Optional schema [{name,lsb,msb,scale?,offset?,labels?}] and values object keyed by field name to pack.",
        args: &[("payload", "integer?"), ("schema", "array?"), ("values", "object?")],
    },
    Tool {
        name: "apply_route_cst_edit",
        description: "Set one numeric Track command argument (zero-based). Get node_id via inspect_block_entities. Defaults to dry_run=true. False pushes one undoable edit in memory.",
        args: &[("node_id", "integer"), ("argument_index", "integer"), ("value", "numeric"), ("dry_run", "boolean?")],
    },
    Tool {
        name: "select_entity",
        description: "Select an entity by numeric id from inspect_block_entities or the stations resource.",
        args: &[("id", "integer")],
    },
    Tool {
        name: "set_playback",
        description: "Read or set HH:MM:SS, playback, rate, doors (auto/closed/open), distance and speeds. Time advances on GUI frames only.",
        args: &[("time","string?"),("playing","boolean?"),("rate","number?"),("doors","string?"),("distance_m","number?"),("speed_kph","number?"),("cruise_kph","number?"),("section","integer?")],
    },
    Tool {
        name: "list_announcements",
        description: "List active Track.Announce and Track.AnnounceAll cues and the station at or after each trigger.",
        args: &[],
    },
    Tool {
        name: "edit_announcement",
        description: "Insert, update or delete an announcement. Use action insert with a Railway/Sound relative sound and track_pos or station (optional before_m). For update/delete use node_id from list_announcements. all_cars is insert-only. Defaults to dry_run=true. Re-list after moving a cue.",
        args: &[("action","string"),("node_id","integer?"),("sound","string?"),("speed_kph","number?"),("all_cars","boolean?"),("track_pos","number?"),("station","string?"),("before_m","number?"),("dry_run","boolean?")],
    },
    Tool {
        name: "get_route_settings",
        description: "Read route units, block length, gauge, cant and section behavior, lighting and source nodes.",
        args: &[],
    },
    Tool {
        name: "edit_route_settings",
        description: "Preview or change gauge in mm, block length in metres, cant/section modes, RGB lighting and sun [pitch,yaw] degrees. Defaults to dry_run=true.",
        args: &[("gauge_mm","number?"),("block_length_m","number?"),("signed_cant","boolean?"),("simplified_sections","boolean?"),("ambient","array?"),("diffuse","array?"),("light_direction","array?"),("dry_run","boolean?")],
    },
    Tool {
        name: "set_camera",
        description: "mode free (eye xyz), orbit (target xyz + distance_m), cab, chase, focus (selection) or station (name). Native left-handed metres. Angles in degrees.",
        args: &[("mode","string"),("x","number?"),("y","number?"),("z","number?"),("yaw_deg","number?"),("pitch_deg","number?"),("distance_m","number?"),("station","string?")],
    },
    Tool {
        name: "pick_viewport",
        description: "Pick and select at pixel x,y in a viewport of given size using the live BVH. Miss clears selection.",
        args: &[("x","number"),("y","number"),("width","integer"),("height","integer")],
    },
    Tool {
        name: "configure_view",
        description: "Read or change render distance (500–15000 m), exposure (0.5–2.5), overlays and layers, GUI upscaling (native/fsr for FSR 3.1/fsr1/dlss), quality (quality/balanced/performance) and FSR optical-flow frame_gen. PNG capture stays native.",
        args: &[("draw_distance_m","number?"),("exposure","number?"),("grid","boolean?"),("rail_overlay","boolean?"),("fullbright","boolean?"),("sky","boolean?"),("gradient_only","boolean?"),("alignment","boolean?"),("smooth_straight","boolean?"),("rails","boolean?"),("free_objects","boolean?"),("scenery","boolean?"),("beacons","boolean?"),("signals_sections","boolean?"),("stations","boolean?"),("compass","boolean?"),("upscaling","string?"),("quality","string?"),("frame_gen","boolean?")],
    },
    Tool {
        name: "configure_workspace",
        description: "Session controls. workspace route/alignment/signals/timetable/spline/objects, timetable_tab schedule/pretrain/services/stops/announcements, tool select/translate/rotate/slide, icon_only toggles shelf labels, outliner all/stations/sections/signals/beacons/nearby/objects/walls/poles/rails/dikes/forms/roofs/cracks/ground/limits/stops.",
        args: &[("workspace","string?"),("timetable_tab","string?"),("floating","boolean?"),("console","boolean?"),("tool","string?"),("local","boolean?"),("snap","boolean?"),("step_m","number?"),("angle_deg","number?"),("filter","string?"),("outliner","string?"),("icon_only","boolean?")],
    },
    Tool {
        name: "preview_signal",
        description: "Preview an aspect at a zero-based section index. Use aspect 0 to reset.",
        args: &[("section","integer"),("aspect","integer")],
    },
    Tool {
        name: "animation_bench",
        description: "Read or set the selected animated object's variable overrides. Choose named numeric inputs from the returned names.",
        args: &[("cycle","boolean?"),("variables","object?"),("reset","boolean?")],
    },
    Tool {
        name: "review_changes",
        description: "Review all pending route diffs and companion names without saving.",
        args: &[],
    },
    Tool {
        name: "clear_selection",
        description: "Clear the current Inspector selection.",
        args: &[],
    },
    Tool {
        name: "get_diagnostics",
        description: "Get the Studio diagnostic report without using the clipboard.",
        args: &[],
    },
    Tool {
        name: "reload",
        description: "Reload the current route, refusing unsaved changes.",
        args: &[],
    },
    Tool {
        name: "edit_companion_fields",
        description: "List fields in supplied openBVE source (format xml/cfg/dat/ai/animated/b3d/csv). Supply zero-based index and value to return patched source. No filesystem access.",
        args: &[("format","string"),("source","string"),("index","integer?"),("value","string?")],
    },
    Tool {
        name: "list_route_commands",
        description: "List non-Track CSV route commands, index names, argument names and existing nodes. Filter by kind, page via offset and limit.",
        args: &[("kind","string?"),("offset","integer?"),("limit","integer?")],
    },
    Tool {
        name: "edit_route_command",
        description: "Non-Track command insert by kind or update/delete by node_id. Supply native indices and complete arguments arrays. Defaults to dry_run=true.",
        args: &[("action","string"),("kind","string?"),("node_id","integer?"),("indices","array?"),("arguments","array?"),("dry_run","boolean?")],
    },
    Tool {
        name: "list_track_tools",
        description: "Describe openBVE 1.14.1.4 Track commands and fields. Pass kind to page existing nodes by offset and limit.",
        args: &[("kind","string?"),("offset","integer?"),("limit","integer?")],
    },
    Tool {
        name: "edit_track_command",
        description: "Insert by kind + track_pos or update/duplicate/delete by node_id. See list_track_tools for fields. Default dry_run=true.",
        args: &[("action","string"),("node_id","integer?"),("kind","string?"),("track_pos","number?"),("fields","object?"),("dry_run","boolean?")],
    },
    Tool {
        name: "edit_alignment",
        description: "Change alignment along a block range. Default dry_run=true.",
        args: &[("start_m","number"),("end_m","number"),("radius","number?"),("cant","number?"),("pitch","number?"),("height","number?"),("hard","boolean?"),("dry_run","boolean?")],
    },
    Tool {
        name: "create_crossover",
        description: "Create a crossover to the target rail. Default dry_run=true.",
        args: &[("start_m","number"),("end_m","number"),("target_rail","integer"),("dry_run","boolean?")],
    },
    Tool {
        name: "get_timetable",
        description: "Read stations, stops, train directives, TFO services and waypoints.",
        args: &[],
    },
    Tool {
        name: "edit_timetable",
        description: "Atomic edits [{kind,action,node_id?,track_pos?,fields?}]. Kinds station/stop/pretrain/interval/folder/day/night. Insert, update, delete, shift, estimate or generate_pretrain. Default dry_run=true.",
        args: &[("edits","array"),("dry_run","boolean?")],
    },
    Tool {
        name: "edit_train_service",
        description: "Insert, update, duplicate or remove_reference for TFO services. Use zero-based indices and service shape from get_timetable. Removal affects the entire XML reference. Default dry_run=true. service.mode=scripted (2+ stops, Stop endpoints, appearance_start_m, appearance_end_m and passing_speed_kph on Points), run_interval or pre_train (interval_seconds, no waypoints).",
        args: &[("action","string"),("service_index","integer?"),("service","object?"),("dry_run","boolean?")],
    },
    Tool {
        name: "list_object_declarations",
        description: "Page through structure declarations in the current route.",
        args: &[("keyword","string?"),("kind","string?"),("limit","integer?"),("offset","integer?")],
    },
    Tool {
        name: "register_object",
        description: "Register an existing relative Object library path as a FreeObj. Default dry_run=true.",
        args: &[("path","string"),("dry_run","boolean?")],
    },
    Tool {
        name: "convert_legacy_route",
        description: "Preview an on-disk legacy BVE RW route as openBVE CSV. Only output_path writes a new CSV outside UserData. No source or active-route changes.",
        args: &[("path","string"),("output_path","string?")],
    },
    Tool {
        name: "convert_object_pack",
        description: "Convert an object including unencrypted OMSI O3D into openBVE B3D (default) or CSV. Without output_dir, verify in memory and return up to 512 KiB of text. An explicit output_dir creates a NEW pack with textures outside UserData.",
        args: &[("path","string"),("units","string?"),("flip_z","boolean?"),("mesh_format","string?"),("output_dir","string?")],
    },
    Tool {
        name: "preview_object_import",
        description: "Import a supported model into a temporary preview, without launching external applications.",
        args: &[("path","string"),("units","string?"),("flip_z","boolean?"),("mesh_format","string?")],
    },
    Tool {
        name: "edit_spline_run",
        description: "Plan a freeobj, wall, dike, pole or rail run, or preview a loft profile. Default dry_run=true.",
        args: &[("kind","string"),("start_m","number"),("end_m","number"),("rail","integer?"),("structure_id","integer?"),("step_m","number?"),("x0","number?"),("y0","number?"),("x1","number?"),("y1","number?"),("tangent","boolean?"),("profile","string?"),("dry_run","boolean?"),("mesh_format","string?")],
    },
    Tool {
        name: "jump_to_source",
        description: "Jump to a loaded route source file and 1-based line using the same Inspector as log links.",
        args: &[("file","string"),("line","integer")],
    },
    Tool {
        name: "undo",
        description: "Undo the last in-memory editor transaction.",
        args: &[],
    },
    Tool {
        name: "redo",
        description: "Redo the last undone transaction.",
        args: &[],
    },
    Tool {
        name: "save_route_copy",
        description: "Explicitly save a copy with included files in a NEW directory outside UserData. Never overwrites the source.",
        args: &[("path", "string")],
    },
];
impl Tool {
    fn descriptor(&self) -> Value {
        let mut props = json!({});
        let mut required = vec![];
        for &(key, ty) in self.args {
            if !ty.ends_with('?') {
                required.push(key)
            }
            let ty = ty.trim_end_matches('?');
            props[key] = match ty {
                "numeric" => json!({"type":["number", "string"]}),
                "array" if matches!(key, "ambient" | "diffuse") => {
                    json!({"type":"array","minItems":3,"maxItems":3,"items":{"type":"integer","minimum":0,"maximum":255}})
                }
                "array" if key == "light_direction" => {
                    json!({"type":"array","minItems":2,"maxItems":2,"items":{"type":"number","minimum":-360,"maximum":360}})
                }
                "array" => json!({"type":"array","items":{"type":"object"}}),
                "integer" if key != "payload" => json!({"type":"integer","minimum":0}),
                _ => json!({"type":ty}),
            };
        }
        json!({"name":self.name,"description":self.description,"inputSchema":{"type":"object","properties":props,"additionalProperties":false,"required":required}})
    }
    fn accepts(&self, a: &Value) -> bool {
        let Some(obj) = a.as_object() else {
            return false;
        };
        obj.keys()
            .all(|k| self.args.iter().any(|(arg, _)| arg == k))
            && self.args.iter().all(|&(key, ty)| {
                let Some(v) = obj.get(key) else {
                    return ty.ends_with('?');
                };
                match ty.trim_end_matches('?') {
                    "string" => v.is_string(),
                    "boolean" => v.is_boolean(),
                    "numeric" => v.is_string() || v.is_number(),
                    "number" => v.is_number(),
                    "integer" => v.is_u64() || (key == "payload" && v.is_i64()),
                    "object" => v.is_object(),
                    "array" => v.is_array(),
                    _ => false,
                }
            })
    }
}
fn error(id: &Value, code: i32, message: impl AsRef<str>) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message.as_ref()}})
}
#[derive(Default)]
struct Session {
    version: Option<&'static str>,
    ready: bool,
    // None is unsubscribed. Zero is the baseline before the first GUI save.
    reload_revision: Option<u64>,
}
type Call<'a> = dyn FnMut(&str, &Value) -> Result<Value> + 'a;
impl Session {
    fn poll_reload(&mut self, call: &mut Call<'_>) -> Option<Value> {
        let last = self.reload_revision?;
        let current = call("asset_reload", &json!({})).ok()?["revision"].as_u64()?;
        if current == last {
            return None;
        }
        self.reload_revision = Some(current);
        Some(
            json!({"jsonrpc":"2.0","method":"notifications/resources/updated","params":{"uri":ASSET_RELOAD_URI}}),
        )
    }

    fn receive(&mut self, request: &Value, call: &mut Call<'_>) -> Option<Value> {
        if let Some(items) = request.as_array() {
            if items.is_empty() || self.version != Some("2025-03-26") {
                return Some(error(&Value::Null, -32600, "invalid batch"));
            }
            let replies: Vec<_> = items.iter().filter_map(|v| self.single(v, call)).collect();
            return (!replies.is_empty()).then_some(Value::Array(replies));
        }
        self.single(request, call)
    }
    fn single(&mut self, r: &Value, call: &mut Call<'_>) -> Option<Value> {
        let id = &r["id"];
        let invalid = || Some(error(&Value::Null, -32600, "Invalid request"));
        if r["jsonrpc"] != "2.0" {
            return invalid();
        }
        let Some(method) = r["method"].as_str() else {
            return invalid();
        };
        if r.get("id").is_none() {
            if method == "notifications/initialized" && self.version.is_some() {
                self.ready = true;
            }
            return None;
        }
        if !(id.is_i64() || id.is_u64() || id.is_string()) {
            return invalid();
        }
        let p = &r["params"];
        let bad = || Some(error(id, -32602, "Invalid params"));
        if r.get("params").is_some() && !p.is_object() {
            return bad();
        }
        let result = match method {
            "initialize" if self.version.is_none() => {
                let Some(requested) = p["protocolVersion"].as_str() else {
                    return bad();
                };
                let version = if requested == "2024-11-05" {
                    "2024-11-05"
                } else {
                    "2025-03-26"
                };
                self.version = Some(version);
                logging::record(Level::Info, "mcp", format!("initialize {version}"));
                json!({"protocolVersion":version,"capabilities":{"tools":{},"resources":{"subscribe":true}},"serverInfo":{"name":"openbve-studio","version":env!("CARGO_PKG_VERSION")}})
            }
            "ping" => json!({}),
            _ if !self.ready => return Some(error(id, -32002, "MCP session not initialized")),
            "tools/list" => json!({"tools":TOOLS.iter().map(Tool::descriptor).collect::<Vec<_>>()}),
            "resources/list" => {
                json!({"resources":RESOURCES.iter().map(|(uri,name,_)|json!({"uri":uri,"name":name,"mimeType":"application/json"})).collect::<Vec<_>>()})
            }
            "resources/subscribe" | "resources/unsubscribe" => {
                if p["uri"] != ASSET_RELOAD_URI {
                    return bad();
                }
                if method == "resources/unsubscribe" {
                    self.reload_revision = None;
                } else if self.reload_revision.is_none() {
                    match call("asset_reload", &json!({})) {
                        Ok(v) => self.reload_revision = Some(v["revision"].as_u64().unwrap_or(0)),
                        Err(e) => return Some(error(id, -32603, e.to_string())),
                    }
                }
                json!({})
            }
            "resources/read" => {
                let Some(uri) = p["uri"].as_str() else {
                    return bad();
                };
                let Some((_, _, name)) = RESOURCES.iter().find(|(k, _, _)| *k == uri) else {
                    return Some(error(id, -32002, "Unknown resource"));
                };
                let args = if *name == "list_route_warnings" {
                    json!({"limit":4096})
                } else {
                    json!({})
                };
                match call(name, &args) {
                    Ok(v) => {
                        json!({"contents":[{"uri":uri,"mimeType":"application/json","text":v.to_string()}]})
                    }
                    Err(e) => return Some(error(id, -32603, e.to_string())),
                }
            }
            "tools/call" => {
                let Some(tool) = TOOLS.iter().find(|t| p["name"] == t.name) else {
                    return Some(error(id, -32602, "Unknown tool"));
                };
                let empty = json!({});
                let args = p.get("arguments").unwrap_or(&empty);
                if !tool.accepts(args) {
                    return bad();
                }
                match call(tool.name, args) {
                    Ok(mut value) => {
                        let image = if tool.name == "capture_viewport_png" {
                            value.as_object_mut().and_then(|m| m.remove("thumbnail"))
                        } else {
                            None
                        };
                        let mut content = vec![json!({"type":"text","text":value.to_string()})];
                        if let Some(data) = image {
                            content.push(json!({"type":"image","mimeType":"image/png","data":data}))
                        }
                        json!({"content":content,"isError":false})
                    }
                    Err(e) => {
                        json!({"content":[{"type":"text","text":format!("{e:#}")}],"isError":true})
                    }
                }
            }
            _ => return Some(error(id, -32601, "Method not found")),
        };
        Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }

    fn line(&mut self, line: &str, call: &mut Call<'_>) -> Option<Value> {
        match serde_json::from_str::<Value>(line) {
            Ok(request) => self.receive(&request, call),
            Err(_) => Some(error(&Value::Null, -32700, "Parse error")),
        }
    }
}

fn reply(output: &mut impl Write, response: Option<Value>) -> Result<()> {
    if let Some(value) = response {
        serde_json::to_writer(&mut *output, &value)?;
        writeln!(output)?;
        output.flush()?;
    }
    Ok(())
}

fn messages(
    input: impl BufRead,
    mut output: impl Write,
    mut call: impl FnMut(&str, &Value) -> Result<Value>,
) -> Result<()> {
    let mut session = Session::default();
    for line in input.lines() {
        reply(&mut output, session.line(&line?, &mut call))?;
    }
    Ok(())
}

// A single writer serializes responses and unsolicited notifications. Stdin
// may be idle indefinitely while the user edits an asset in the GUI.
fn bridge_messages(
    input: Receiver<io::Result<String>>,
    mut output: impl Write,
    port: u16,
) -> Result<()> {
    let mut session = Session::default();
    let tick = crossbeam_channel::tick(Duration::from_millis(500));
    let mut call = |name: &str, args: &Value| {
        if name != "asset_reload" {
            logging::record(Level::Info, "mcp", format!("bridge call {name}"));
        }
        forward(port, name, args)
    };
    loop {
        let response = crossbeam_channel::select! {
            recv(input) -> line => match line {
                Ok(line)=>session.line(&line?,&mut call),
                Err(_)=>break,
            },
            recv(tick) -> _ => session.poll_reload(&mut call),
        };
        reply(&mut output, response)?;
    }
    Ok(())
}

impl EditorApp {
    fn direct() -> Result<Self> {
        use eframe::egui_wgpu;
        let gpu = headless::create_gpu_context()?;
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let painter = egui_wgpu::Renderer::new(&gpu.device, format, Default::default());
        let state = egui_wgpu::RenderState {
            adapter: gpu.adapter,
            available_adapters: vec![],
            device: gpu.device,
            queue: gpu.queue,
            target_format: format,
            renderer: Arc::new(egui::epaint::mutex::RwLock::new(painter)),
            surface_config: egui_wgpu::SurfaceConfig::HIGH_THROUGHPUT,
        };
        let mut app = Self::with_renderer(state);
        app.offscreen = true;
        app.studio.rate = 1.;
        app.studio.distance = 5.;
        Ok(app)
    }
    fn invoke(&mut self, name: &str, args: &Value) -> Result<Value> {
        if name != "asset_reload" {
            logging::record(Level::Info, "mcp", format!("call {name}"));
        }
        if self.offscreen
            && matches!(
                name,
                "capture_viewport_png" | "search_assets" | "pick_viewport" | "animation_bench"
            )
        {
            let start = Instant::now();
            while self.streaming {
                self.poll_stream();
                ensure!(
                    start.elapsed() < Duration::from_secs(180),
                    "asset load timeout"
                );
                thread::sleep(Duration::from_millis(4));
            }
        }
        let result = self.operation(name, args);
        if let Err(e) = &result {
            logging::record(Level::Warn, "mcp", format!("{name}: {e:#}"))
        }
        result
    }
    pub(super) fn process_bridge(&mut self) {
        if let Some(job) = self
            .console
            .terminal
            .as_ref()
            .and_then(|terminal| terminal.bridge.jobs.try_recv().ok())
        {
            let result = job
                .args
                .as_str()
                .context("missing Studio command")
                .and_then(|line| {
                    logging::record(
                        Level::Info,
                        "studio",
                        format!(
                            "Terminal · {}",
                            line.split_whitespace().next().unwrap_or_default()
                        ),
                    );
                    self.repl(line).map(Value::String)
                });
            let _ = job.reply.send(result);
        }
        let Some(job) = self
            .bridge
            .as_ref()
            .and_then(|bridge| bridge.jobs.try_recv().ok())
        else {
            return;
        };
        let result = self.invoke(&job.name, &job.args);
        let _ = job.reply.send(result);
    }
}

/// Start a private MCP session or forward tool calls to an opted-in GUI.
pub fn serve(route: Option<PathBuf>, port: Option<u16>) -> Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    if let Some(port) = port {
        let (tx, input) = bounded(8);
        thread::Builder::new()
            .name("mcp-stdio".into())
            .spawn(move || {
                for line in stdin.lock().lines() {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            })?;
        return bridge_messages(input, stdout.lock(), port);
    }
    let mut app = EditorApp::direct()?;
    if let Some(path) = route {
        app.invoke("open_route", &json!({"path":path}))?;
    }
    messages(stdin.lock(), stdout.lock(), |name, args| {
        app.invoke(name, args)
    })
}

// One request per local connection. This is a private proxy protocol, not HTTP.
// The listener never owns editor state. Disabling drops the receiver, including
// any queued work, and wakes the listener without blocking the frame on a read.
const MAGIC: &[u8] = b"BVE-Studio-1 ";
struct Job {
    name: String,
    args: Value,
    reply: Sender<Result<Value>>,
}
pub(super) struct Bridge {
    pub(super) port: u16,
    jobs: Receiver<Job>,
    stop: Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
    terminal: bool,
}
impl Drop for Bridge {
    fn drop(&mut self) {
        logging::record(
            Level::Info,
            "mcp",
            format!(
                "{} stopped 127.0.0.1:{}",
                if self.terminal {
                    "Studio terminal"
                } else {
                    "GUI bridge"
                },
                self.port
            ),
        );
        let _ = self.stop.try_send(());
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}
impl Bridge {
    pub(super) fn start(port: u16) -> Result<Self> {
        Self::listen(port, None)
    }
    fn listen(port: u16, session: Option<Arc<str>>) -> Result<Self> {
        let terminal = session.is_some();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let (tx, jobs) = bounded(8);
        let (stop, done) = bounded(1);
        let worker = thread::Builder::new()
            .name("studio-bridge".into())
            .spawn(move || {
                let slots = Arc::new(());
                loop {
                    match listener.accept() {
                        Ok((stream, _)) if Arc::strong_count(&slots) <= 8 => {
                            let session = session.clone();
                            let (slot, tx) = (slots.clone(), tx.clone());
                            thread::spawn(move || {
                                let _guard = slot;
                                if let Err(e) = serve_local(stream, tx, session.as_deref()) {
                                    logging::record(Level::Warn, "mcp", format!("bridge: {e}"))
                                }
                            });
                        }
                        Err(e) if e.kind() != io::ErrorKind::WouldBlock => {
                            logging::record(Level::Error, "mcp", e.to_string());
                            break;
                        }
                        _ => {}
                    }
                    if done.recv_timeout(Duration::from_millis(10)).is_ok() {
                        break;
                    }
                }
            })?;
        logging::record(
            Level::Info,
            "mcp",
            format!(
                "{} 127.0.0.1:{port}",
                if terminal {
                    "Studio terminal"
                } else {
                    "GUI bridge"
                }
            ),
        );
        Ok(Self {
            port,
            jobs,
            stop,
            worker: Some(worker),
            terminal,
        })
    }
}
fn serve_local(mut stream: TcpStream, tx: Sender<Job>, session: Option<&str>) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(4)))?;
    stream.set_write_timeout(Some(Duration::from_secs(15)))?;
    let mut line = Vec::new();
    BufReader::new((&stream).take(65536)).read_until(b'\n', &mut line)?;
    ensure!(
        line.ends_with(b"\n") && line.starts_with(MAGIC),
        "invalid bridge frame"
    );
    let (name, args): (String, Value) = serde_json::from_slice(&line[MAGIC.len()..])?;
    // Separate listeners. The terminal only accepts a Studio REPL line,
    // and the public MCP bridge never accepts that private operation.
    if let Some(expected) = session {
        ensure!(
            name == expected && args.is_string(),
            "invalid terminal request"
        );
    } else {
        ensure!(
            TOOLS.iter().any(|t| t.name == name && t.accepts(&args))
                || matches!(name.as_str(), "selection" | "stations" | "asset_reload")
                    && args == json!({}),
            "invalid operation"
        );
    }
    let (reply, rx) = bounded(1);
    tx.try_send(Job { name, args, reply })
        .map_err(|_| anyhow!("bridge unavailable"))?;
    let response = match rx.recv()? {
        Ok(v) => json!({"value":v}),
        Err(e) => json!({"error":format!("{e:#}")}),
    };
    let mut writer = io::BufWriter::new(&mut stream);
    serde_json::to_writer(&mut writer, &response)?;
    writeln!(writer)?;
    writer.flush()?;
    Ok(())
}
pub(super) fn forward(port: u16, name: &str, args: &Value) -> Result<Value> {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).with_context(|| {
        format!("Studio connection closed on 127.0.0.1:{port} · reopen from the editor")
    })?;
    stream.set_read_timeout(Some(Duration::from_secs(200)))?;
    stream.write_all(MAGIC)?;
    writeln!(stream, "{}", json!([name, args]))?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    let mut response: Value = serde_json::from_str(&line)?;
    if let Some(err) = response["error"].as_str() {
        bail!("{err}")
    }
    Ok(response["value"].take())
}

/// A console launched by this desktop uses an ephemeral local channel.
/// It neither enables nor depends on the opt-in MCP server.
pub(super) struct Terminal {
    pub(super) bridge: Bridge,
    pub(super) session: Arc<str>,
}

impl Terminal {
    pub(super) fn start() -> Result<Self> {
        let mut bytes = [0u8; 24];
        getrandom::fill(&mut bytes).map_err(|err| anyhow!("{err}"))?;
        let session: Arc<str> = bytes
            .iter()
            .map(|v| format!("{v:02x}"))
            .collect::<String>()
            .into();
        Ok(Self {
            bridge: Bridge::listen(0, Some(session.clone()))?,
            session,
        })
    }
}

/// Send a domain command to the editor that opened this prompt.
pub fn studio_command(args: Vec<String>) -> Result<String> {
    let port = std::env::var("BVE_STUDIO_PORT")
        .context("Open Terminal with F12 in the editor")?
        .parse()?;
    let session =
        std::env::var("BVE_STUDIO_SESSION").context("Open Terminal with F12 in the editor")?;
    let line = if args.is_empty() {
        "help".to_string()
    } else {
        let line = args.join(" ");
        if let Some((verb, path)) = line
            .split_once(' ')
            .filter(|(cmd, _)| matches!(*cmd, "open" | "snap"))
        {
            format!("{verb} {}", std::path::absolute(path)?.display())
        } else {
            line
        }
    };
    let result = forward(port, &session, &Value::String(line))?;
    Ok(result
        .as_str()
        .context("unexpected editor response")?
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn studio_commands_reach_only_the_launching_editor() -> Result<()> {
        let mut app = EditorApp::direct()?;
        let terminal = Terminal::start()?;
        let port = terminal.bridge.port;
        let session = terminal.session.clone();
        app.console.terminal = Some(terminal);
        assert!(app.bridge.is_none());
        let client = thread::spawn(move || -> Result<()> {
            assert!(forward(port, "get_editor_status", &json!({})).is_err());
            let reply = forward(port, &session, &json!("status"))?;
            let status: Value = serde_json::from_str(reply.as_str().context("status string")?)?;
            assert!(status["bridge_port"].is_null());
            assert!(forward(port, &session, &json!("shell")).is_err());
            Ok(())
        });
        let start = Instant::now();
        while !client.is_finished() {
            app.process_bridge();
            ensure!(start.elapsed().as_secs() < 15, "Studio prompt timeout");
            thread::sleep(Duration::from_millis(2));
        }
        client
            .join()
            .map_err(|_| anyhow!("Studio command test failed"))?
    }

    // Only the domain CLI runs here. No CMD, Bash or terminal launcher.
    #[test]
    #[ignore = "set BVE_SMOKE_EXE and BVE_EAST to check the external Studio client"]
    fn external_studio_commands_on_real_route() -> Result<()> {
        let exe = std::env::var_os("BVE_SMOKE_EXE").context("editor executable")?;
        let route = PathBuf::from(std::env::var_os("BVE_EAST").context("route")?);
        let original = std::fs::read(&route)?;
        let mut app = EditorApp::direct()?;
        app.load_route(&route, false)?;
        let terminal = Terminal::start()?;
        let port = terminal.bridge.port;
        let session = terminal.session.clone();
        app.console.terminal = Some(terminal);
        let client = thread::spawn(move || -> Result<()> {
            let run = |args: &[&str]| -> Result<String> {
                let out = std::process::Command::new(&exe)
                    .arg("--studio")
                    .args(args)
                    .env("BVE_STUDIO_PORT", port.to_string())
                    .env("BVE_STUDIO_SESSION", session.as_ref())
                    .output()?;
                ensure!(
                    out.status.success(),
                    "{}",
                    String::from_utf8_lossy(&out.stderr)
                );
                Ok(String::from_utf8(out.stdout)?)
            };
            ensure!(run(&["welcome"])?.contains("openBVE Studio"));
            ensure!(run(&["help"])?.contains("inspect-block"));
            run(&["station", "SHT"])?;
            let status: Value = serde_json::from_str(&run(&["status"])?)?;
            ensure!(
                status["track_pos"] == 27000.0 && status["bridge_port"].is_null(),
                "wrong camera position or bridge"
            );
            run(&["inspect-block", "27000"])?;
            run(&["tp", "27050"])?;
            Ok(())
        });
        let start = Instant::now();
        while !client.is_finished() {
            app.poll_stream();
            app.process_bridge();
            ensure!(start.elapsed().as_secs() < 60, "Studio command timeout");
            thread::sleep(Duration::from_millis(3));
        }
        client.join().map_err(|_| anyhow!("client failure"))??;
        ensure!(app.track_pos == 27050. && !app.is_dirty() && std::fs::read(&route)? == original);
        Ok(())
    }

    #[test]
    fn bridge_publishes_reload_while_stdin_is_idle() -> Result<()> {
        // The writer sends each flushed line separately, just like the
        // client's stdio reader. No artificial requests drive the polling.
        struct Lines(Vec<u8>, Sender<Value>);
        impl Write for Lines {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                let value = serde_json::from_slice(&self.0)?;
                self.0.clear();
                self.1.send(value).map_err(io::Error::other)
            }
        }
        let bridge = Bridge::start(0)?;
        let port = bridge.port;
        let (tx, input) = bounded(8);
        let (out, rx) = bounded(8);
        let client = thread::spawn(move || bridge_messages(input, Lines(Vec::new(), out), port));
        let timeout = Duration::from_secs(5);
        let message = |v: Value| tx.send(Ok(v.to_string()));
        let subscription = |id: u32, method: &str| json!({"jsonrpc":"2.0","method":method,"id":id,"params":{"uri":ASSET_RELOAD_URI}});
        message(
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}),
        )?;
        message(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        assert_eq!(rx.recv_timeout(timeout)?["id"], 1);
        message(subscription(2, "resources/subscribe"))?;
        let initial = bridge.jobs.recv_timeout(timeout)?;
        assert_eq!(initial.name, "asset_reload");
        initial.reply.send(Ok(json!({"revision":0})))?;
        assert_eq!(rx.recv_timeout(timeout)?["id"], 2);
        let notice = json!({"revision":1,"path":"sign.csv","assets":2});
        let poll = bridge.jobs.recv_timeout(timeout)?;
        assert_eq!(poll.name, "asset_reload");
        poll.reply.send(Ok(notice.clone()))?;
        assert_eq!(
            rx.recv_timeout(timeout)?,
            json!({"jsonrpc":"2.0","method":"notifications/resources/updated","params":{"uri":ASSET_RELOAD_URI}})
        );
        let again = bridge.jobs.recv_timeout(timeout)?;
        again.reply.send(Ok(notice))?;
        message(subscription(3, "resources/unsubscribe"))?;
        assert_eq!(
            rx.recv_timeout(timeout)?["id"],
            3,
            "no duplicate notification"
        );
        assert!(bridge
            .jobs
            .recv_timeout(Duration::from_millis(650))
            .is_err());
        drop(tx);
        client.join().map_err(|_| anyhow!("proxy thread"))??;
        Ok(())
    }
    #[test]
    fn lifecycle_batch_notifications_and_tool_boundary() {
        let mut session = Session::default();
        let mut calls = 0;
        let mut call = |_: &str, _: &Value| {
            calls += 1;
            Ok(json!({}))
        };
        let mut recv = |v: Value| session.receive(&v, &mut call).unwrap_or_default();
        let request = |id, method: &str, params: Value| json!({"jsonrpc":"2.0","method":method,"id":id,"params":params});
        assert_eq!(
            recv(request(1, "tools/list", json!({})))["error"]["code"],
            -32002
        );
        assert_eq!(
            recv(request(
                2,
                "initialize",
                json!({"protocolVersion":"2025-03-26"})
            ))["result"]["protocolVersion"],
            "2025-03-26"
        );
        assert!(recv(json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_null());
        let batch = recv(
            json!([request(3,"ping",json!({})),request(4,"resources/list",json!({})),{"jsonrpc":"2.0","method":"notifications/unknown"}]),
        );
        assert_eq!(batch.as_array().map(Vec::len), Some(2));
        assert_eq!(
            batch[1]["result"]["resources"].as_array().map(Vec::len),
            Some(6)
        );
        for args in [
            json!({"name":"shell"}),
            json!({"name":"teleport_camera","arguments":{"track_pos":2,"rail":-1}}),
            json!({"name":"get_editor_status","arguments":{"command":"status"}}),
        ] {
            assert_eq!(
                recv(request(5, "tools/call", args))["error"]["code"],
                -32602
            );
        }
        assert_eq!(calls, 0);
    }

    // Opt-in because this exercises a separately built binary and requires Python.
    #[test]
    #[ignore = "set BVE_SMOKE_EXE to the built bve-editor binary"]
    fn all_tools_over_gui_bridge() -> Result<()> {
        let exe = std::env::var_os("BVE_SMOKE_EXE").context("set BVE_SMOKE_EXE")?;
        let mut app = EditorApp::direct()?;
        let bridge = Bridge::start(0)?;
        let mut client =
            std::process::Command::new(if cfg!(windows) { "python" } else { "python3" })
                .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mcp_smoke.py"))
                .arg(exe)
                .arg(bridge.port.to_string())
                .spawn()?;
        app.bridge = Some(bridge);
        let start = Instant::now();
        loop {
            app.process_bridge();
            if let Some(status) = client.try_wait()? {
                ensure!(status.success(), "MCP bridge smoke test failed");
                break;
            }
            if start.elapsed() > Duration::from_secs(90) {
                let _ = client.kill();
                let _ = client.wait();
                bail!("MCP bridge smoke test timed out")
            }
            thread::sleep(Duration::from_millis(2));
        }
        ensure!(!app.is_dirty());
        Ok(())
    }

    #[test]
    fn repl_and_gui_dispatch_share_history() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("demo.csv");
        let source = "With Track\n0,.Curve 400;0\n25,.FreeObj 0;1;2\n100,.Curve 0\n";
        std::fs::write(&path, source)?;
        let mut app = EditorApp::direct()?;
        app.offscreen = false;
        app.repl(&format!("open \"{}\"", path.display()))?;
        app.repl("tp 42")?;
        let status: Value = serde_json::from_str(&app.repl("status")?)?;
        assert_eq!(status["track_pos"], 42.);
        ensure!(app.repl("tp NaN").is_err() && app.repl("tp 42 1234").is_err());
        let entities: Value = serde_json::from_str(&app.repl("inspect-block 0")?)?;
        let node = entities["commands"][0]["node_id"]
            .as_u64()
            .context("curve")?;
        let bridge = Bridge::start(0)?;
        let port = bridge.port;
        app.bridge = Some(bridge);
        let client = thread::spawn(move || -> Result<Value> {
            let mut input = Vec::new();
            for v in [
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}),
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"apply_route_cst_edit","arguments":{"node_id":node,"argument_index":0,"value":300,"dry_run":false}}}),
                json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"query_track_frame","arguments":{"track_pos":10}}}),
            ] {
                writeln!(input, "{v}")?;
            }
            let mut output = vec![];
            messages(input.as_slice(), &mut output, |name, args| {
                forward(port, name, args)
            })?;
            let data = String::from_utf8(output)?;
            let replies: Vec<Value> = data
                .lines()
                .map(serde_json::from_str)
                .collect::<std::result::Result<_, _>>()?;
            ensure!(
                replies.len() == 3 && replies[1]["result"]["isError"] == false,
                "{data}"
            );
            Ok(serde_json::from_str(
                replies[2]["result"]["content"][0]["text"]
                    .as_str()
                    .context("frame")?,
            )?)
        });
        let start = Instant::now();
        while !client.is_finished() {
            app.process_bridge();
            ensure!(start.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(2));
        }
        let frame = client.join().map_err(|_| anyhow!("client thread"))??;
        assert_eq!(frame["radius"], 300.);
        assert!(app.is_dirty());
        app.workspace(3);
        let ctx = egui::Context::default();
        let modifiers = egui::Modifiers {
            command: true,
            ctrl: true,
            ..egui::Modifiers::NONE
        };
        let input = egui::RawInput {
            modifiers,
            events: vec![egui::Event::Key {
                key: egui::Key::Z,
                physical_key: Some(egui::Key::Z),
                modifiers,
                pressed: true,
                repeat: false,
            }],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| app.workspace_ui(ui));
        assert!(!app.is_dirty(), "Ctrl+Z while timetable docked");
        app.repl("redo")?;
        assert!(app.is_dirty());
        app.repl("undo")?;
        app.studio.table.draft.directory = "Unapplied".into();
        ensure!(app.repl("reload").is_err());
        assert_eq!(app.studio.table.draft.directory, "Unapplied");
        assert!(
            app.is_dirty(),
            "unapplied drafts must trigger the discard prompt"
        );
        assert!(app
            .route
            .as_ref()
            .context("route")?
            .history
            .dirty
            .is_empty());
        app.studio.table.draft.directory.clear();
        assert!(!app.is_dirty());
        assert_eq!(
            app.route
                .as_ref()
                .context("route")?
                .history
                .doc
                .render_root(),
            source
        );
        assert_eq!(std::fs::read_to_string(path)?, source);
        app.bridge = None;
        let _another = Bridge::start(port)?;
        Ok(())
    }
}
