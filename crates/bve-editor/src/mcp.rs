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

const RESOURCES: [(&str, &str, &str); 5] = [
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
}
type Call<'a> = dyn FnMut(&str, &Value) -> Result<Value> + 'a;
impl Session {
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
                json!({"protocolVersion":version,"capabilities":{"tools":{},"resources":{}},"serverInfo":{"name":"openbve-studio","version":env!("CARGO_PKG_VERSION")}})
            }
            "ping" => json!({}),
            _ if !self.ready => return Some(error(id, -32002, "MCP session not initialized")),
            "tools/list" => json!({"tools":TOOLS.iter().map(Tool::descriptor).collect::<Vec<_>>()}),
            "resources/list" => {
                json!({"resources":RESOURCES.iter().map(|(uri,name,_)|json!({"uri":uri,"name":name,"mimeType":"application/json"})).collect::<Vec<_>>()})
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
}

fn messages(
    input: impl BufRead,
    mut output: impl Write,
    mut call: impl FnMut(&str, &Value) -> Result<Value>,
) -> Result<()> {
    let mut session = Session::default();
    for line in input.lines() {
        let line = line?;
        let response = match serde_json::from_str::<Value>(&line) {
            Ok(request) => session.receive(&request, &mut call),
            Err(_) => Some(error(&Value::Null, -32700, "Parse error")),
        };
        if let Some(reply) = response {
            serde_json::to_writer(&mut output, &reply)?;
            writeln!(output)?;
            output.flush()?;
        }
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
        logging::record(Level::Info, "mcp", format!("call {name}"));
        if self.offscreen && matches!(name, "capture_viewport_png" | "search_assets") {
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
        return messages(stdin.lock(), stdout.lock(), |name, args| {
            logging::record(Level::Info, "mcp", format!("bridge call {name}"));
            forward(port, name, args)
        });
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
}
impl Drop for Bridge {
    fn drop(&mut self) {
        logging::record(
            Level::Info,
            "mcp",
            format!("GUI bridge stopped 127.0.0.1:{}", self.port),
        );
        let _ = self.stop.try_send(());
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}
impl Bridge {
    pub(super) fn start(port: u16) -> Result<Self> {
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
                            let (slot, tx) = (slots.clone(), tx.clone());
                            thread::spawn(move || {
                                let _guard = slot;
                                if let Err(e) = serve_local(stream, tx) {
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
        logging::record(Level::Info, "mcp", format!("GUI bridge 127.0.0.1:{port}"));
        Ok(Self {
            port,
            jobs,
            stop,
            worker: Some(worker),
        })
    }
}
fn serve_local(mut stream: TcpStream, tx: Sender<Job>) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(4)))?;
    stream.set_write_timeout(Some(Duration::from_secs(15)))?;
    let mut line = Vec::new();
    BufReader::new((&stream).take(65536)).read_until(b'\n', &mut line)?;
    ensure!(
        line.ends_with(b"\n") && line.starts_with(MAGIC),
        "invalid bridge frame"
    );
    let (name, args): (String, Value) = serde_json::from_slice(&line[MAGIC.len()..])?;
    // Validate again at the GUI trust boundary, independent of the stdio peer.
    ensure!(
        TOOLS.iter().any(|t| t.name == name && t.accepts(&args))
            || matches!(name.as_str(), "selection" | "stations") && args == json!({}),
        "invalid operation"
    );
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
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .with_context(|| format!("enable GUI bridge on 127.0.0.1:{port}"))?;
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

#[cfg(test)]
mod tests {
    use super::*;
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
            Some(5)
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
