//! Non-recursive route chooser. Directory reads only occur on navigation.
use crate::locale::Locale;
use eframe::egui;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

pub(crate) fn route_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("csv") || s.eq_ignore_ascii_case("rw"))
}

fn input_path(text: &str) -> PathBuf {
    let s = text.trim();
    let unquote = |quote| s.strip_prefix(quote).and_then(|p| p.strip_suffix(quote));
    PathBuf::from(unquote('"').or_else(|| unquote('\'')).unwrap_or(s))
}

fn entries(dir: &Path) -> std::io::Result<Vec<(bool, PathBuf)>> {
    let mut entries = Vec::new();
    for item in fs::read_dir(dir)?.flatten() {
        let path = item.path();
        let folder = path.is_dir();
        if folder || (route_file(&path) && path.is_file()) {
            entries.push((folder, path));
        }
    }
    entries.sort_by_cached_key(|(dir, p)| {
        (
            !dir,
            p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase(),
        )
    });
    Ok(entries)
}

fn history_file() -> Option<PathBuf> {
    let base = env::var_os("LOCALAPPDATA")
        .or_else(|| env::var_os("XDG_STATE_HOME"))
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/state")))?;
    Some(base.join("openBVE-RouteStudio/recent.txt"))
}

fn drives() -> Vec<PathBuf> {
    if cfg!(windows) {
        ('A'..='Z')
            .map(|d| PathBuf::from(format!("{d}:\\")))
            .filter(|p| p.is_dir())
            .collect()
    } else {
        vec![PathBuf::from("/")]
    }
}

// Probe known layouts only. Opening a dialog must not crawl a content library.
fn shortcuts(cwd: &Path, roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut bases = vec![
        cwd.to_owned(),
        cwd.with_file_name(format!(
            "{} UserData",
            cwd.file_name().unwrap_or_default().to_string_lossy()
        )),
    ];
    bases.extend_from_slice(roots);
    if let Some(home) = env::var_os("USERPROFILE").or_else(|| env::var_os("HOME")) {
        bases.push(PathBuf::from(home).join("Documents/openBVE"));
    }
    for base in bases {
        for suffix in [
            "Railway/Route",
            "LegacyContent/Railway/Route",
            "UserData/LegacyContent/Railway/Route",
            "openBVE UserData/LegacyContent/Railway/Route",
        ] {
            let candidate = base.join(suffix);
            if !paths.contains(&candidate) && candidate.is_dir() {
                paths.push(candidate);
            }
        }
    }
    paths
}

pub(crate) enum BrowserAction {
    Load(PathBuf),
    Tutorial,
}

pub(crate) struct Browser {
    pub open: bool,
    pub input: String,
    dir: PathBuf,
    items: Vec<(bool, PathBuf)>,
    drives: Vec<PathBuf>,
    shortcuts: Vec<PathBuf>,
    recent: Vec<PathBuf>,
    error: Option<String>,
    focus: bool,
}

impl Browser {
    pub fn new() -> Self {
        let dir = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let recent = history_file()
            .and_then(|p| fs::read_to_string(p).ok())
            .unwrap_or_default()
            .lines()
            .take(10)
            .map(PathBuf::from)
            .collect();
        Self {
            dir,
            input: String::new(),
            open: false,
            items: vec![],
            drives: vec![],
            shortcuts: vec![],
            recent,
            error: None,
            focus: false,
        }
    }
    #[cfg(not(test))]
    pub fn remember(&mut self, path: &Path) {
        self.open = false;
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        self.input = path.display().to_string();
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path);
        self.recent.truncate(10);
        if let Some(file) = history_file() {
            if let Some(dir) = file.parent() {
                if fs::create_dir_all(dir).is_ok() {
                    let _ = fs::write(
                        file,
                        self.recent
                            .iter()
                            .map(|p| p.display().to_string())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                }
            }
        }
    }
    fn visit(&mut self, dir: PathBuf) {
        match entries(&dir) {
            Ok(items) => {
                self.dir = dir;
                self.items = items;
                self.error = None;
            }
            Err(error) => self.error = Some(format!("{} — {error}", dir.display())),
        }
    }
    pub fn show(&mut self) {
        self.open = true;
        self.focus = true;
        self.drives = drives();
        self.shortcuts = shortcuts(&env::current_dir().unwrap_or_default(), &self.drives);
        let path = input_path(&self.input);
        let initial = path
            .parent()
            .filter(|p| p.is_dir())
            .map(Path::to_owned)
            .or_else(|| self.shortcuts.first().cloned())
            .unwrap_or_else(|| self.dir.clone());
        self.visit(initial);
    }
    pub fn draw(
        &mut self,
        ctx: &egui::Context,
        lang: Locale,
        error: Option<&str>,
    ) -> Option<BrowserAction> {
        if !self.open {
            return None;
        }
        let mut tutorial = false;
        let mut navigate = None;
        let mut load = None;
        let modal = egui::Modal::new("route-browser".into()).show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 64.).clamp(320., 800.));
            ui.horizontal(|ui| {
                ui.heading(lang.tr("Open Route…"));
                ui.separator();
                if ui.button(lang.tr("Browse…")).clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title(lang.tr("Open Route…"))
                        .set_directory(&self.dir)
                        .add_filter(lang.tr("Route"), &["csv", "rw"])
                        .pick_file()
                    {
                        self.input = path.display().to_string();
                        load = Some(path);
                    }
                }
                ui.weak("CSV / RW   ·   UTF-8, Big5-HKSCS, Shift-JIS");
            });
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.input)
                    .desired_width(f32::INFINITY)
                    .hint_text(lang.tr("Paste a route or directory path")),
            );
            if self.focus {
                response.request_focus();
                self.focus = false;
            }
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let path = input_path(&self.input);
            let valid = route_file(&path) && path.is_file();
            let folder = path.is_dir();
            ui.horizontal_wrapped(|ui| {
                let status = if valid {
                    "File found"
                } else if folder {
                    "Folder"
                } else {
                    "Choose a CSV or RW file"
                };
                ui.colored_label(
                    if valid {
                        egui::Color32::LIGHT_GREEN
                    } else {
                        egui::Color32::LIGHT_GRAY
                    },
                    lang.tr(status),
                );
                if ui
                    .add_enabled(
                        folder || valid,
                        egui::Button::new(lang.tr(if folder { "Go" } else { "Load" })),
                    )
                    .clicked()
                    || enter
                {
                    if valid {
                        load = Some(path);
                    } else if folder {
                        navigate = Some(path);
                    }
                }
                tutorial = ui
                    .button(if lang == Locale::En {
                        "Tutorial    F1"
                    } else {
                        "使用教學    F1"
                    })
                    .clicked();
                if ui.button(lang.tr("Cancel")).clicked() {
                    self.open = false;
                }
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if ui.button("..").clicked() {
                    navigate = self.dir.parent().map(Path::to_owned);
                }
                for drive in &self.drives {
                    if ui.small_button(drive.display().to_string()).clicked() {
                        navigate = Some(drive.clone());
                    }
                }
                if ui.small_button(lang.tr("Refresh")).clicked() {
                    navigate = Some(self.dir.clone());
                }
            });
            ui.monospace(self.dir.display().to_string());
            let height = (ctx.content_rect().height() * 0.46).min(400.);
            ui.columns(2, |cols| {
                egui::ScrollArea::vertical()
                    .id_salt("places")
                    .max_height(height)
                    .show(&mut cols[0], |ui| {
                        ui.strong(lang.tr("Route folders"));
                        for p in &self.shortcuts {
                            if ui.link(p.display().to_string()).clicked() {
                                navigate = Some(p.clone());
                            }
                        }
                        ui.separator();
                        ui.strong(lang.tr("Recent routes"));
                        for p in &self.recent {
                            let label = p.file_name().unwrap_or_default().to_string_lossy();
                            if ui
                                .selectable_label(false, label.as_ref())
                                .on_hover_text(p.display().to_string())
                                .clicked()
                            {
                                self.input = p.display().to_string();
                                if p.is_file() {
                                    load = Some(p.clone());
                                }
                            }
                        }
                    });
                egui::ScrollArea::vertical()
                    .id_salt("files")
                    .max_height(height)
                    .auto_shrink([false, false])
                    .show(&mut cols[1], |ui| {
                        if self.items.is_empty() {
                            ui.weak(lang.tr("No routes here"));
                        }
                        for (dir, p) in &self.items {
                            let name = p.file_name().unwrap_or_default().to_string_lossy();
                            let response = ui.selectable_label(
                                self.input == p.to_string_lossy(),
                                if *dir {
                                    format!("📁 {name}")
                                } else {
                                    name.into_owned()
                                },
                            );
                            if response.clicked() {
                                if *dir {
                                    navigate = Some(p.clone());
                                } else {
                                    self.input = p.display().to_string();
                                    if response.double_clicked() {
                                        load = Some(p.clone());
                                    }
                                }
                            }
                        }
                    });
            });
            if let Some(msg) = self.error.as_deref().or(error) {
                ui.colored_label(egui::Color32::LIGHT_RED, msg);
            }
        });
        if tutorial {
            self.open = false;
            return Some(BrowserAction::Tutorial);
        }
        if modal.should_close() {
            self.open = false;
        }
        if let Some(dir) = navigate {
            self.visit(dir);
            self.input.clear();
        }
        load.map(BrowserAction::Load)
    }
}

#[test]
fn quoted_paths_and_browsable_entries() -> std::io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let routes = root.join("Railway/Route");
    fs::create_dir_all(&routes)?;
    for name in ["東鐵線.CSV", "old.rw", "notes.txt"] {
        fs::write(root.join(name), [])?;
    }
    assert!(shortcuts(root, &[]).contains(&routes));
    let list = entries(root)?;
    assert_eq!(list.len(), 3);
    assert!(list[0].0);
    assert_eq!(
        input_path(&format!("  \"{}\" ", list[1].1.display())),
        list[1].1
    );
    assert_eq!(input_path(" '東鐵線.CSV' "), PathBuf::from("東鐵線.CSV"));
    Ok(())
}
