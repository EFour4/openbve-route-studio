//! Studio diagnostics and domain commands. The OS terminal is a separate
//! native window. It never receives command text from the editor.
use super::*;
use egui::{Color32, Key, Modifiers, RichText, ScrollArea, TextEdit, Ui};
use std::sync::Arc;

const ACCENT: Color32 = Color32::from_rgb(109, 201, 247);
const WARN: Color32 = Color32::from_rgb(250, 195, 103);
const ERROR: Color32 = Color32::from_rgb(255, 128, 125);
const NORMAL: Color32 = Color32::from_gray(202);
const SUCCESS: Color32 = Color32::from_rgb(96, 218, 170);
const ROWS: usize = 2000;
type Lines = VecDeque<(Color32, String)>;

#[derive(Default)]
pub(super) struct StudioConsole {
    pub(super) open: bool,
    pub(super) terminal: Option<mcp::Terminal>,
    pub(super) location: Option<logging::Location>,
    tab: usize,
    filter: usize,
    search: String,
    cleared: u64,
    revision: u64,
    filtered: Vec<Arc<logging::Entry>>,
    #[cfg(not(test))]
    launching: Option<Launch>,
    prompt: Prompt,
    output: Lines,
}
#[cfg(not(test))]
struct Launch {
    reply: crossbeam_channel::Receiver<Result<String, String>>,
    first: bool,
}
#[cfg(not(test))]
struct Opened {
    label: String,
    child: Option<std::process::Child>,
}

fn terminal_paths(route: Option<PathBuf>) -> std::io::Result<(PathBuf, PathBuf)> {
    let route = route
        .as_deref()
        .map(crate::asset::normalize_fs_path)
        .unwrap_or_default();
    let folder = match route.parent().filter(|dir| dir.is_dir()) {
        Some(dir) => dir.to_path_buf(),
        None => std::env::current_dir()?,
    };
    Ok((route, folder))
}

// Desktop-only. No route, REPL or MCP input can reach the launcher.
// A parent using redirected standard handles cannot reliably attach a
// child prompt to a fresh console with Command::spawn. Start-Process uses
// Windows ShellExecute and supplies an independent interactive window.
#[cfg(all(windows, not(test)))]
fn spawn_terminal(port: u16, session: &str, route: Option<PathBuf>) -> std::io::Result<Opened> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    const LAUNCH: &str = r#"
        $ErrorActionPreference = 'Stop'
        $exe = Join-Path ([Environment]::SystemDirectory) 'cmd.exe'
        $q = [string][char]34
        $editor = $q + '%BVE_EDITOR%' + $q
        $doskey = $q + '%SystemRoot%\System32\doskey.exe' + $q
        $init = 'title openBVE Studio & prompt [Studio] $P$G & ' + $doskey + ' studio=' + $editor + ' --studio $* & ' + $editor + ' --studio welcome'
        $p = Start-Process -FilePath $exe -ArgumentList '/D','/V:OFF','/K',$init -WorkingDirectory $env:BVE_PROJECT -WindowStyle Normal -PassThru
        if ($p.WaitForExit(400)) { throw ('cmd.exe exited immediately, code ' + $p.ExitCode) }
        Write-Output $p.Id
    "#;
    let root = std::env::var_os("SystemRoot")
        .ok_or_else(|| std::io::Error::other("missing SystemRoot"))?;
    let (route, folder) = terminal_paths(route)?;
    let output =
        Command::new(PathBuf::from(root).join("System32/WindowsPowerShell/v1.0/powershell.exe"))
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                LAUNCH,
            ])
            .env("BVE_EDITOR", std::env::current_exe()?)
            .env("BVE_PROJECT", folder)
            .env("BVE_ROUTE", route)
            .env("BVE_LOG", logging::path().unwrap_or(Path::new("")))
            .env("BVE_STUDIO_PORT", port.to_string())
            .env("BVE_STUDIO_SESSION", session)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .output()?;
    if !output.status.success() {
        return Err(std::io::Error::other(format!(
            "{} · {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let pid = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u32>()
        .map_err(std::io::Error::other)?;
    Ok(Opened {
        label: format!("cmd.exe · PID {pid}"),
        child: None,
    })
}
// Terminal.app and D-Bus terminal servers may already be running and
// therefore cannot reliably inherit environment variables from this process.
// Keep the startup code constant. The separate owner-only data file is
// NUL-delimited so spaces, quotes, dollar signs and newlines are just data.
#[cfg(any(not(windows), test))]
mod unix_terminal {
    use super::*;
    use std::process::Command;

    const MAC_LAUNCH: &str = r#"#!/bin/sh
exec /bin/bash --noprofile --rcfile "${0%/*}/studio.bash" -i
"#;
    const INIT: &str = r#"
_bve_dir=${BASH_SOURCE[0]%/*}
_bve_fail() { : > "$_bve_dir/failed"; exit 1; }
unset BVE_STUDIO_SESSION BVE_STUDIO_PORT
{
    IFS= read -r -d '' BVE_EDITOR &&
    IFS= read -r -d '' BVE_PROJECT &&
    IFS= read -r -d '' BVE_ROUTE &&
    IFS= read -r -d '' BVE_LOG &&
    IFS= read -r -d '' BVE_STUDIO_PORT &&
    IFS= read -r -d '' BVE_STUDIO_SESSION
} < "$_bve_dir/session" || _bve_fail
builtin cd -- "$BVE_PROJECT" || _bve_fail
export BVE_EDITOR BVE_PROJECT BVE_ROUTE BVE_LOG
studio() {
    BVE_STUDIO_PORT="$BVE_STUDIO_PORT" BVE_STUDIO_SESSION="$BVE_STUDIO_SESSION" "$BVE_EDITOR" --studio "$@"
}
PS1='[Studio] \w\$ '
: > "$_bve_dir/ready" || _bve_fail
unset _bve_dir
unset -f _bve_fail
studio welcome
"#;

    fn data(
        editor: &Path,
        folder: &Path,
        route: &Path,
        log: &Path,
        port: u16,
        session: &str,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        for path in [editor, folder, route, log] {
            out.extend(path.as_os_str().as_encoded_bytes());
            out.push(0);
        }
        out.extend(port.to_string().bytes());
        out.push(0);
        out.extend(session.bytes());
        out.push(0);
        out
    }

    // These are distinct argument vectors, never strings passed through a
    // shell. In particular no launcher receives the private channel token.
    fn candidates(dir: &Path, mac: bool) -> Vec<Command> {
        if mac {
            let mut cmd = Command::new("/usr/bin/open");
            cmd.args(["-a", "Terminal"]).arg(dir.join("Studio.command"));
            return vec![cmd];
        }
        let mut choices = Vec::new();
        for (program, flag) in [
            ("x-terminal-emulator", "-e"),
            ("gnome-terminal", "--"),
            ("konsole", "-e"),
            ("kgx", "--"),
            ("xfce4-terminal", "-x"),
            ("mate-terminal", "-x"),
            ("kitty", ""),
            ("alacritty", "-e"),
            ("foot", ""),
            ("xterm", "-e"),
        ] {
            for prefix in ["/usr/bin", "/usr/local/bin", "/bin"] {
                let mut cmd = Command::new(Path::new(prefix).join(program));
                if !flag.is_empty() {
                    cmd.arg(flag);
                }
                cmd.args(["/bin/bash", "--noprofile", "--rcfile"])
                    .arg(dir.join("studio.bash"))
                    .arg("-i");
                choices.push(cmd);
            }
        }
        choices
    }

    #[cfg(not(test))]
    pub(super) fn spawn(
        port: u16,
        session: &str,
        route: Option<PathBuf>,
    ) -> std::io::Result<Opened> {
        use std::io::{Error, ErrorKind};
        use std::os::unix::fs::PermissionsExt;
        use std::process::Stdio;
        use std::time::{Duration, Instant};

        if !Path::new("/bin/bash").is_file() {
            return Err(Error::other("Studio terminal requires /bin/bash"));
        }
        let (route, folder) = terminal_paths(route)?;
        let temp = tempfile::Builder::new().prefix("bve-studio-").tempdir()?;
        let dir = temp.path().canonicalize()?;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
        std::fs::write(
            dir.join("session"),
            data(
                &std::env::current_exe()?,
                &folder,
                &route,
                logging::path().unwrap_or(Path::new("")),
                port,
                session,
            ),
        )?;
        std::fs::write(dir.join("studio.bash"), INIT)?;
        let mac = cfg!(target_os = "macos");
        if mac {
            let script = dir.join("Studio.command");
            std::fs::write(&script, MAC_LAUNCH)?;
            std::fs::set_permissions(script, std::fs::Permissions::from_mode(0o700))?;
        }
        let mut failure = None;
        for mut command in candidates(&dir, mac) {
            let program = command.get_program().to_string_lossy().into_owned();
            let mut child = match command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(c) => c,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => {
                    failure = Some(format!("{program}: {e}"));
                    continue;
                }
            };
            let start = Instant::now();
            loop {
                if dir.join("ready").exists() {
                    return Ok(Opened {
                        label: format!("{program} · Studio ready"),
                        child: Some(child),
                    });
                }
                if dir.join("failed").exists() || start.elapsed() >= Duration::from_secs(15) {
                    // Don't close the user's terminal window, even if its
                    // startup didn't complete. Reap the launcher when it exits.
                    let _ = std::thread::Builder::new()
                        .name("terminal-wait".into())
                        .spawn(move || {
                            let _ = child.wait();
                        });
                    return Err(Error::other(format!(
                        "{program} · Studio startup failed or timed out · {}",
                        folder.display()
                    )));
                }
                // open(1) and some desktop launchers exit successfully before
                // their separate terminal has initialized. Wait for the marker.
                if let Some(status) = child.try_wait()? {
                    if !status.success() {
                        failure = Some(format!("{program}: {status}"));
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        Err(Error::other(failure.unwrap_or_else(|| {
            "No supported terminal found / 找不到可用的終端機".into()
        })))
    }

    #[test]
    fn startup_keeps_paths_and_session_out_of_command_text() -> Result<()> {
        let dir = Path::new("/tmp/Studio test");
        let project = Path::new("/routes/Alan's $HOME & 春\nsecond");
        let editor = Path::new("/opt/openBVE Studio/bin/editor");
        let token = "test-session";
        let bytes = data(
            editor,
            project,
            Path::new(""),
            Path::new("/log"),
            6000,
            token,
        );
        let fields = std::str::from_utf8(&bytes)?.split('\0').collect::<Vec<_>>();
        assert_eq!(
            fields,
            [
                "/opt/openBVE Studio/bin/editor",
                "/routes/Alan's $HOME & 春\nsecond",
                "",
                "/log",
                "6000",
                token,
                ""
            ]
        );
        for text in [INIT, MAC_LAUNCH] {
            assert!(!text.contains(token));
            assert!(!text.contains("$HOME"));
        }
        assert!(INIT.contains(r#""$BVE_EDITOR" --studio "$@""#));
        assert!(INIT.contains(r#"builtin cd -- "$BVE_PROJECT""#));
        for mac in [true, false] {
            let choices = candidates(dir, mac);
            assert!(!choices.is_empty());
            for cmd in choices {
                assert!(cmd.get_program().to_string_lossy().starts_with('/'));
                let path = dir.join(if mac { "Studio.command" } else { "studio.bash" });
                assert!(cmd.get_args().any(|a| a == path));
                assert!(!cmd.get_args().any(|a| a.to_string_lossy().contains(token)));
            }
        }
        Ok(())
    }
}
pub(super) fn terminal_key(ctx: &egui::Context) -> bool {
    ctx.input_mut(|i| {
        let mut launch = false;
        i.events.retain(|e| {
            let egui::Event::Key {
                key,
                physical_key,
                pressed: true,
                repeat,
                modifiers,
            } = e
            else {
                return true;
            };
            let matched = (*key == Key::F12 && modifiers.is_none())
                || ((*key == Key::Backtick || *physical_key == Some(Key::Backtick))
                    && modifiers.ctrl
                    && !modifiers.alt
                    && !modifiers.shift);
            launch |= matched && !*repeat;
            !matched
        });
        launch
    })
}
impl EditorApp {
    pub(super) fn open_terminal(&mut self) {
        #[cfg(not(test))]
        if self.console.launching.is_none() {
            if let Err(error) = self.launch_terminal() {
                self.terminal_error(error.to_string());
            }
        }
    }

    #[cfg(not(test))]
    fn launch_terminal(&mut self) -> Result<()> {
        #[cfg(not(windows))]
        use unix_terminal::spawn as spawn_terminal;
        let first = self.console.terminal.is_none();
        if first {
            self.console.terminal = Some(mcp::Terminal::start()?);
        }
        let terminal = self
            .console
            .terminal
            .as_ref()
            .context("Studio terminal unavailable")?;
        let port = terminal.bridge.port;
        let session = terminal.session.clone();
        let route = self.route.as_ref().map(|r| r.scene.route_path.clone());
        let (send, reply) = crossbeam_channel::bounded(1);
        logging::record(Level::Info, "terminal", "Opening native terminal");
        let worker = std::thread::Builder::new()
            .name("studio-terminal".into())
            .spawn(move || match spawn_terminal(port, &session, route) {
                Ok(Opened { label, child }) => {
                    logging::record(Level::Info, "terminal", &label);
                    let _ = send.send(Ok(label));
                    if let Some(mut child) = child {
                        let _ = child.wait();
                    }
                }
                Err(e) => {
                    let _ = send.send(Err(e.to_string()));
                }
            });
        if let Err(err) = worker {
            if first {
                self.console.terminal = None;
            }
            return Err(err.into());
        }
        self.console.launching = Some(Launch { reply, first });
        Ok(())
    }

    #[cfg(not(test))]
    fn terminal_error(&mut self, error: String) {
        let message = format!(
            "{} · {error}",
            tr(self.locale, "Unable to open terminal", "無法開啟終端機")
        );
        logging::record(Level::Error, "terminal", &message);
        if let Some(ed) = &mut self.local {
            ed.message = Some(message);
        } else {
            self.last_error = Some(message);
        }
    }

    #[cfg(not(test))]
    pub(super) fn poll_terminal(&mut self, ctx: &egui::Context) {
        let Some(launch) = &self.console.launching else {
            return;
        };
        let first = launch.first;
        let error = match launch.reply.try_recv() {
            Ok(Ok(_)) => None,
            Ok(Err(error)) => Some(error),
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                Some("Launcher closed".to_owned())
            }
            Err(crossbeam_channel::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
        };
        self.console.launching = None;
        if let Some(error) = error {
            if first {
                self.console.terminal = None;
            }
            self.terminal_error(error);
        }
    }
}

#[test]
fn terminal_directory_tracks_route_or_defaults_to_editor() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("route.csv");
    std::fs::write(&path, "")?;
    let (route, folder) = terminal_paths(Some(path.clone()))?;
    assert_eq!(route, crate::asset::normalize_fs_path(&path));
    assert_eq!(folder, crate::asset::normalize_fs_path(dir.path()));
    let (route, folder) = terminal_paths(None)?;
    assert!(route.as_os_str().is_empty());
    assert_eq!(folder, std::env::current_dir()?);
    Ok(())
}

impl StudioConsole {
    pub(super) fn hotkeys(&mut self, ctx: &egui::Context) {
        if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::L)) {
            self.open = !self.open;
        }
    }
    // No ring snapshot or string filtering on unchanged frames.
    fn refresh_log(
        &mut self,
        revision: u64,
        changed: bool,
        clear: bool,
        snapshot: impl FnOnce() -> Vec<Arc<logging::Entry>>,
    ) {
        if clear {
            self.revision = revision;
            self.cleared = revision;
            self.filtered.clear();
            return;
        }
        if !changed && self.revision == revision {
            return;
        }
        self.revision = revision;
        let query = self.search.to_lowercase();
        let entries = snapshot();
        let count = revision.saturating_sub(self.cleared) as usize;
        let skip = entries.len().saturating_sub(count);
        self.filtered = entries
            .into_iter()
            .skip(skip)
            .filter(|e| {
                let category = match self.filter {
                    1 => e.level == Level::Info,
                    2 => e.level == Level::Warn,
                    3 => e.level == Level::Error,
                    4 => matches!(e.target, "asset" | "texture"),
                    5 => e.target == "gpu",
                    6 => e.target == "mcp",
                    _ => true,
                };
                category && (query.is_empty() || e.text.to_lowercase().contains(&query))
            })
            .collect::<Vec<_>>();
    }
    fn live_log(&mut self, ui: &mut Ui, l: Locale) -> Option<logging::Location> {
        let t = |a, b| tr(l, a, b);
        let mut changed = false;
        let mut copy = false;
        let mut clear = false;
        ui.horizontal_wrapped(|ui| {
            for (i, label) in [
                t("All", "全部"),
                t("Info", "資訊"),
                t("Warnings", "警告"),
                t("Errors", "錯誤"),
                t("Assets", "資產"),
                "GPU",
                "MCP",
            ]
            .iter()
            .enumerate()
            {
                changed |= ui.selectable_value(&mut self.filter, i, *label).changed();
            }
            ui.separator();
            changed |= ui
                .add(
                    TextEdit::singleline(&mut self.search)
                        .desired_width(220.)
                        .hint_text(t("Search logs…", "搜尋日誌…")),
                )
                .changed();
            clear = ui
                .button(t("Clear", "清除"))
                .on_hover_text(t("Clear this view only", "只清除此檢視的內容"))
                .clicked();
            copy = ui
                .button(t("Copy", "複製"))
                .on_hover_text(t("Copy filtered entries", "複製篩選後的日誌"))
                .clicked();
        });
        self.refresh_log(logging::revision(), changed, clear, logging::entries);
        let filtered = &self.filtered;
        if copy {
            ui.ctx().copy_text(
                filtered
                    .iter()
                    .map(|e| e.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
        if filtered.is_empty() {
            ui.weak(t("No matching messages", "沒有符合條件的日誌"));
            return None;
        }
        let mut jump = None;
        ui.spacing_mut().interact_size.y = 20.;
        ScrollArea::vertical()
            .id_salt(("log", self.filter))
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show_rows(ui, 20., filtered.len(), |ui, range| {
                for e in &filtered[range] {
                    let color = match e.level {
                        Level::Error => ERROR,
                        Level::Warn => WARN,
                        Level::Info if e.target == "mcp" => SUCCESS,
                        Level::Info if e.target == "gpu" => ACCENT,
                        Level::Info => NORMAL,
                        _ => Color32::from_gray(160),
                    };
                    ui.horizontal(|ui| {
                        let mut text = e.text.as_str();
                        if let Some(loc) = &e.location {
                            let full = format!("{}:{}", loc.file.display(), loc.line);
                            let name = loc.file.file_name().unwrap_or_default().to_string_lossy();
                            let mut link = format!("{name}:{}", loc.line);
                            if let Some((header, detail)) = text.split_once(&full) {
                                ui.label(RichText::new(header.trim_end()).color(color).monospace());
                                text = detail.trim();
                            }
                            if let Some(p) = loc.pos {
                                let pos = format!("@ {:.3} m", p.0);
                                link.push(' ');
                                link.push_str(&pos);
                                text = text.strip_prefix(&pos).unwrap_or(text).trim_start();
                            }
                            if ui
                                .link(RichText::new(link).monospace())
                                .on_hover_text(&e.text)
                                .clicked()
                            {
                                jump = Some(loc.clone());
                            }
                        }
                        ui.add(
                            egui::Label::new(RichText::new(text).color(color).monospace())
                                .truncate(),
                        )
                        .on_hover_text(&e.text);
                    });
                }
            });
        jump
    }
}

fn append(lines: &mut Lines, color: Color32, text: &str) {
    for line in text.lines() {
        if lines.len() >= ROWS {
            lines.pop_front();
        }
        lines.push_back((color, line.to_owned()));
    }
}
fn transcript(ui: &mut Ui, lines: &Lines) {
    let height =
        ui.available_height() - ui.spacing().interact_size.y - ui.spacing().item_spacing.y - 3.;
    let row = ui.text_style_height(&egui::TextStyle::Monospace);
    ScrollArea::both()
        .auto_shrink([false, false])
        .max_height(height.max(24.))
        .stick_to_bottom(true)
        .show_rows(ui, row, lines.len(), |ui, range| {
            for i in range {
                let (color, line) = &lines[i];
                ui.add(egui::Label::new(RichText::new(line).color(*color).monospace()).extend());
            }
        });
}

#[derive(Default)]
struct Prompt {
    input: String,
    history: VecDeque<String>,
    cursor: Option<usize>,
    draft: String,
}
impl Prompt {
    fn navigate(&mut self, up: bool) {
        let end = self.history.len();
        let current = self.cursor.unwrap_or(end);
        if current == end {
            self.draft = self.input.clone();
        }
        let next = if up {
            current.saturating_sub(1)
        } else {
            (current + 1).min(end)
        };
        self.cursor = (next < end).then_some(next);
        self.input = self.history.get(next).unwrap_or(&self.draft).clone();
    }
    fn complete(&mut self, output: &mut Lines) {
        let choices = commands::COMMANDS
            .iter()
            .copied()
            .filter(|c| c.starts_with(&self.input))
            .collect::<Vec<_>>();
        match choices.as_slice() {
            [name] => self.input = format!("{name} "),
            [] => {}
            _ => append(output, ACCENT, &choices.join(" · ")),
        }
    }
    fn show(&mut self, ui: &mut Ui, l: Locale, lines: &mut Lines, focus: bool) -> Option<String> {
        let id = ui.make_persistent_id("studio-prompt");
        if focus {
            ui.memory_mut(|m| m.request_focus(id));
        }
        if ui.memory(|m| m.has_focus(id)) {
            let key = ui.input_mut(|i| {
                [Key::ArrowUp, Key::ArrowDown, Key::Tab]
                    .into_iter()
                    .find(|&k| i.consume_key(Modifiers::NONE, k))
            });
            if let Some(key) = key {
                if key == Key::Tab {
                    self.complete(lines)
                } else {
                    self.navigate(key == Key::ArrowUp)
                }
                if let Some(mut state) = TextEdit::load_state(ui.ctx(), id) {
                    let end = egui::text::CCursor::new(self.input.chars().count());
                    state
                        .cursor
                        .set_char_range(Some(egui::text::CCursorRange::one(end)));
                    TextEdit::store_state(ui.ctx(), id, state);
                }
            }
        }
        transcript(ui, lines);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Studio ›").color(ACCENT).monospace());
            let r = ui.add(
                TextEdit::singleline(&mut self.input)
                    .id(id)
                    .font(egui::TextStyle::Monospace)
                    .lock_focus(true)
                    .desired_width(f32::INFINITY)
                    .hint_text(tr(
                        l,
                        "help · ↑↓ history · Tab complete · Enter run",
                        "help 顯示指令 · ↑↓ 歷史 · Tab 補全 · Enter 執行",
                    )),
            );
            if r.changed() {
                self.cursor = None;
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                r.request_focus();
                let line = std::mem::take(&mut self.input).trim().to_owned();
                self.cursor = None;
                if !line.is_empty() {
                    if self.history.back() != Some(&line) {
                        if self.history.len() == 100 {
                            self.history.pop_front();
                        }
                        self.history.push_back(line.clone());
                    }
                    return Some(line);
                }
            }
            None
        })
        .inner
    }
}

pub(super) fn log_actions(ui: &mut Ui, l: Locale) {
    if ui.button(tr(l, "📁 Open log", "📁 開啟日誌檔")).clicked() {
        if let Some(path) = logging::path() {
            #[cfg(windows)]
            let cmd = std::process::Command::new("notepad.exe");
            #[cfg(target_os = "macos")]
            let cmd = {
                let mut cmd = std::process::Command::new("open");
                cmd.arg("-t");
                cmd
            };
            #[cfg(all(not(windows), not(target_os = "macos")))]
            let cmd = std::process::Command::new("xdg-open");
            std::thread::spawn(move || {
                let mut cmd = cmd;
                if let Err(e) = cmd.arg(path).status() {
                    logging::record(Level::Error, "studio", format!("{}: {e}", path.display()));
                }
            });
        }
    }
    if ui
        .button(tr(l, "Copy diagnostics", "複製診斷報告"))
        .clicked()
    {
        ui.ctx().copy_text(logging::report());
    }
}

pub(super) fn system_preferences(
    ui: &mut Ui,
    l: Locale,
    port: &mut u16,
    bridge: &mut Option<mcp::Bridge>,
    error: &mut Option<String>,
) {
    let t = |a, b| tr(l, a, b);
    ui.horizontal(|ui| log_actions(ui, l));
    if let Some(path) = logging::path() {
        ui.add(egui::Label::new(RichText::new(path.display().to_string()).monospace()).wrap());
    }
    ui.separator();
    ui.label(t(
        "Local clients can inspect, move and edit the open route while enabled.",
        "啟用期間，本機用戶端可檢視路線、移動鏡頭及編輯指令。",
    ));
    ui.horizontal(|ui| {
        ui.label(t("Loopback port", "本機連接埠"));
        ui.add_enabled_ui(bridge.is_none(), |ui| {
            ui.add(egui::DragValue::new(port).range(1..=65535));
            if ui.button(t("Reset", "重設")).clicked() {
                *port = 19527;
            }
        });
    });
    let mut enabled = bridge.is_some();
    if ui
        .checkbox(
            &mut enabled,
            format!(
                "{}   127.0.0.1:{}",
                t("Enable live MCP bridge", "啟用即時 MCP 橋接"),
                port
            ),
        )
        .changed()
    {
        if enabled {
            match mcp::Bridge::start(*port) {
                Ok(server) => {
                    *bridge = Some(server);
                    *error = None;
                }
                Err(e) => {
                    logging::record(Level::Error, "mcp", e.to_string());
                    *error = Some(e.to_string());
                }
            }
        } else {
            *bridge = None;
        }
    }
    ui.weak(t(
        "The port is saved in preferences. Enable the bridge per session.",
        "可儲存連接埠設定，每次啟動需重新啟用橋接。",
    ));
}

impl EditorApp {
    pub(super) fn console_panel(&mut self, ui: &mut Ui) {
        if !self.console.open {
            return;
        }
        let l = self.locale;
        let t = |a, b| tr(l, a, b);
        let mut jump = None;
        let mut line = None;
        let mut settings = false;
        let panel = &mut self.console;
        let max = (ui.available_height() * 0.65).max(160.);
        egui::Panel::bottom("studio-console")
            .resizable(true)
            .default_size(211.)
            .size_range(145.0..=max)
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(19, 24, 30))
                    .inner_margin(6.),
            )
            .show(ui, |ui| {
                let old = panel.tab;
                ui.horizontal_wrapped(|ui| {
                    ui.strong(t("Studio Console", "Studio 主控台"));
                    ui.separator();
                    for (i, label) in [t("Live log", "即時日誌"), t("Studio REPL", "Studio 指令台")]
                        .into_iter()
                        .enumerate()
                    {
                        ui.selectable_value(&mut panel.tab, i, label);
                    }
                    ui.separator();
                    if let Some(b) = &self.bridge {
                        settings = ui
                            .button(
                                RichText::new(format!("● MCP   127.0.0.1:{}", b.port))
                                    .color(SUCCESS),
                            )
                            .clicked();
                    } else {
                        settings = ui.button(t("MCP settings…", "MCP 設定…")).clicked();
                    }
                    log_actions(ui, l);
                    if ui.button(t("Hide", "收起")).clicked() {
                        panel.open = false;
                    }
                });
                ui.separator();
                ui.push_id(panel.tab, |ui| match panel.tab {
                    0 => jump = panel.live_log(ui, l),
                    _ => line = panel.prompt.show(ui, l, &mut panel.output, old != 1),
                });
            });
        if settings {
            self.studio.open_system();
        }
        if let Some(loc) = jump {
            if let Err(e) = self.jump_to_log(loc) {
                self.last_error = Some(e.to_string());
            }
        }
        if let Some(command) = line {
            append(&mut self.console.output, ACCENT, &format!("› {command}"));
            match self.repl(&command) {
                Ok(text) => append(&mut self.console.output, NORMAL, &text),
                Err(e) => append(&mut self.console.output, ERROR, &format!("{e:#}")),
            }
        }
    }
    pub(super) fn jump_to_log(&mut self, loc: logging::Location) -> Result<()> {
        let route = self
            .route
            .as_ref()
            .context("Open the source route first / 請先開啟來源路線")?;
        let file = route
            .history
            .doc
            .files()
            .find(|f| f.path() == loc.file)
            .context("Open the source route first / 請先開啟來源路線")?;
        anyhow::ensure!(
            file.line(loc.line.saturating_sub(1))
                .is_some_and(|line| line.content() == loc.source),
            "The source line has changed / 來源行已變更"
        );
        let matching = route
            .scene
            .entities
            .iter()
            .find(|e| e.provenance.file == loc.file && e.provenance.line == loc.line)
            .or_else(|| {
                route.scene.entities.iter().find(|e| {
                    loc.pos.is_none()
                        && e.asset.as_ref().is_some_and(|a| {
                            !a.declared.is_empty() && loc.source.contains(&a.declared)
                        })
                })
            });
        let selected = matching.map(|e| e.id);
        let pos = loc.pos.or_else(|| matching.map(|e| TrackPos(e.track_pos)));
        let rail = matching.map_or(0, |e| e.rail);
        if let Some(p) = pos {
            if self.teleport(p, RailIndex(rail)).is_err() && self.teleport(p, RailIndex(0)).is_err()
            {
                self.last_error = Some(
                    tr(
                        self.locale,
                        "Source line outside the integrated track",
                        "來源行位於軌道路段以外",
                    )
                    .to_owned(),
                );
            }
        }
        self.workspace(0);
        self.selected = selected;
        self.selected_hit = None;
        self.select_entity();
        self.console.location = Some(loc);
        Ok(())
    }
    pub(super) fn log_inspector(&mut self, ui: &mut Ui) {
        let Some(loc) = &self.console.location else {
            return;
        };
        let mut close = false;
        ui.group(|ui| {
            ui.horizontal(|ui| {
                ui.strong(tr(self.locale, "Log source", "日誌來源"));
                close = ui.button(tr(self.locale, "Dismiss", "關閉")).clicked();
            });
            ui.label(format!("{}:{}", loc.file.display(), loc.line));
            ui.add(egui::Label::new(RichText::new(&loc.source).monospace()).truncate())
                .on_hover_text(&loc.source);
        });
        if close {
            self.console.location = None;
        }
    }
}

#[test]
fn studio_history_keeps_draft_and_completes_commands() {
    let mut prompt = Prompt {
        input: "ins".into(),
        history: ["tp 100".to_owned(), "status".to_owned()].into(),
        ..Default::default()
    };
    prompt.navigate(true);
    assert_eq!(prompt.input, "status");
    prompt.navigate(true);
    assert_eq!(prompt.input, "tp 100");
    prompt.navigate(false);
    prompt.navigate(false);
    assert_eq!(prompt.input, "ins");
    prompt.complete(&mut Lines::new());
    assert_eq!(prompt.input, "inspect-block ");
}

#[test]
fn studio_keyboard_events_toggle_complete_submit_and_recall() {
    let ctx = egui::Context::default();
    let mut terminal = StudioConsole::default();
    let mut frame = |events: Vec<egui::Event>, focus: bool| {
        let mut result = None;
        let _ = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                terminal.hotkeys(ui.ctx());
                if terminal.open {
                    result = terminal
                        .prompt
                        .show(ui, Locale::En, &mut terminal.output, focus);
                }
            },
        );
        (terminal.open, terminal.prompt.input.clone(), result)
    };
    let key = |key, modifiers| {
        [true, false]
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers,
            })
            .to_vec()
    };
    assert!(frame(key(Key::L, Modifiers::CTRL | Modifiers::SHIFT), true).0);
    assert_eq!(frame(vec![egui::Event::Text("ins".into())], false).1, "ins");
    assert_eq!(
        frame(key(Key::Tab, Modifiers::NONE), false).1,
        "inspect-block "
    );
    assert_eq!(
        frame(vec![egui::Event::Text("120".into())], false).1,
        "inspect-block 120"
    );
    assert_eq!(
        frame(key(Key::Enter, Modifiers::NONE), false).2.as_deref(),
        Some("inspect-block 120")
    );
    assert_eq!(
        frame(key(Key::ArrowUp, Modifiers::NONE), false).1,
        "inspect-block 120"
    );
    assert!(frame(key(Key::ArrowDown, Modifiers::NONE), false)
        .1
        .is_empty());
    assert!(!frame(key(Key::L, Modifiers::CTRL | Modifiers::SHIFT), false).0);
}

#[test]
fn stable_log_cache_clear_filter_and_rotation() {
    let mut term = StudioConsole::default();
    let item = |text: &str, level| {
        Arc::new(logging::Entry {
            level,
            target: "route",
            text: text.to_owned(),
            location: None,
        })
    };
    let snapshot = || vec![item("A", Level::Info), item("B", Level::Error)];
    term.refresh_log(2, false, false, snapshot);
    assert_eq!(term.filtered.len(), 2);
    term.refresh_log(2, false, false, || panic!("stable log re-filtered"));
    term.filter = 3;
    term.refresh_log(2, true, false, snapshot);
    assert_eq!(term.filtered.len(), 1);
    term.search = "b".to_owned();
    term.refresh_log(2, true, false, snapshot);
    assert_eq!(term.filtered[0].text, "B");
    term.refresh_log(2, false, true, snapshot);
    assert!(term.filtered.is_empty());
    term.filter = 0;
    term.search.clear();
    term.refresh_log(3, true, false, snapshot);
    assert_eq!(term.filtered.len(), 1);
    term.refresh_log(20, false, false, snapshot);
    assert_eq!(term.filtered.len(), 2);
}

#[test]
fn terminal_shortcuts_request_a_window_only_once() {
    let ctx = egui::Context::default();
    for (key, modifiers) in [
        (Key::F12, Modifiers::NONE),
        (Key::Backtick, Modifiers::CTRL),
    ] {
        for repeat in [false, true] {
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    modifiers,
                    pressed: true,
                    repeat,
                }],
                ..Default::default()
            };
            let mut request = false;
            let _ = ctx.run_ui(input, |ui| {
                request |= terminal_key(ui.ctx());
            });
            assert_eq!(request, !repeat);
        }
    }
}

#[test]
fn terminal_shortcut_handles_physical_layout_and_rejects_altgr() {
    let ctx = egui::Context::default();
    for (mods, expected) in [
        (Modifiers::CTRL | Modifiers::COMMAND, true),
        (Modifiers::NONE, false),
        (Modifiers::CTRL | Modifiers::ALT, false),
    ] {
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: Key::Backslash,
                physical_key: Some(Key::Backtick),
                modifiers: mods,
                pressed: true,
                repeat: false,
            }],
            ..Default::default()
        };
        let mut request = false;
        let _ = ctx.run_ui(input, |ui| {
            request |= terminal_key(ui.ctx());
            assert!(!terminal_key(ui.ctx()));
        });
        assert_eq!(request, expected);
    }
}
