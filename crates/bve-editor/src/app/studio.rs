//! Workspace UI and user-scoped settings.
use super::*;
use crate::gizmo::Mode;
use serde::{Deserialize, Serialize};
use std::fs;
pub(super) fn tr<'a>(l: Locale, en: &'a str, zh: &'a str) -> &'a str {
    if l == Locale::En {
        en
    } else {
        zh
    }
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub(super) struct Prefs {
    pub ui_scale: f32,
    pub icon_only: bool,
    pub graphics: graphics::Options,
    pub distance_m: f64,
    pub dock_preferences: bool,
    pub protect: bool,
    switch_copy: bool,
    pub blender: String,
    pub home: String,
    pub(super) english: bool,
    exposure: f32,
    sky: bool,
    fly: f64,
    speed: f64,
    pub backup: bool,
    pub mcp_port: u16,
    pub compass: bool,
    keys: bool,
    pub snap: bool,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            ui_scale: 1.,
            icon_only: false,
            graphics: Default::default(),
            distance_m: DEFAULT_DRAW_DISTANCE_M,
            dock_preferences: false,
            protect: true,
            switch_copy: true,
            blender: String::new(),
            home: String::new(),
            english: false,
            exposure: 1.,
            sky: true,
            fly: 30.,
            speed: 1.,
            backup: true,
            mcp_port: 19527,
            compass: true,
            keys: true,
            snap: false,
        }
    }
}
pub(super) fn prefs() -> Prefs {
    fs::read(config())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}
fn config() -> PathBuf {
    let home = ["APPDATA", "XDG_CONFIG_HOME", "HOME"]
        .into_iter()
        .find_map(std::env::var_os)
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    home.join("openBVE Studio/preferences.json")
}
#[derive(Default)]
pub(super) struct Studio {
    pub prefs: Prefs,
    pub settings: bool,
    pub tutorial: tutorial::Tutorial,
    pub converter: Option<conversion::Converter>,
    pub select: bool,
    pub cursor: Option<(f64, u32)>,
    pub page: usize,
    filter: String,
    pub(super) category: usize,
    pub(super) shelf: bool,
    pub copy_root: Option<(PathBuf, PathBuf)>,
    pub switch_copy: bool,
    pub play: bool,
    pub time: f64,
    pub rate: f64,
    pub speed: f64,
    pub distance: f64,
    pub doors: f64,
    pub manual: bool,
    pub bench: playback::Bench,
    pub turn: playback::Bench,
    pub section: u32,
    pub cruise: f64,
    pub align: alignment::Panel,
    pub table: timetable::Table,
    pub objects: objects::BrowserState,
    pub preview: Option<AssetKey>,
    pub pick_stop: bool,
    pub live: playback::Playback,
}
impl Studio {
    pub(super) fn open_system(&mut self) {
        self.settings = true;
        self.filter.clear();
        self.category = 7;
    }

    pub fn open_route(&mut self, d: &RouteDocument, scene: &RouteScene) {
        self.time = d
            .index()
            .stations
            .first()
            .and_then(|s| {
                timetable::token(&s.arrival_time).or_else(|| timetable::token(&s.departure_time))
            })
            .unwrap_or(Clock(66428))
            .0 as f64;
        self.page = 0;
        self.objects.spline = false;
        self.play = false;
        self.cruise = 0.;
        self.preview = None;
        self.pick_stop = false;
        self.live = Default::default();
        self.bench = Default::default();
        self.turn = Default::default();
        self.table = Default::default();
        self.align = Default::default();
        self.select = true;
        self.manual = false;
        self.doors = 0.;
        self.objects.reset(scene);
        self.table.refresh(d, &Default::default());
    }
    pub fn refresh_traffic(&mut self, h: &crate::edits::History) {
        if self.table.refresh(&h.doc, &h.companions) {
            self.live.reset_traffic();
        }
    }
}
impl EditorApp {
    pub(super) fn viewport_defaults(&mut self) {
        let prefs = &self.studio.prefs;
        self.settings = RenderSettings {
            sky: prefs.sky,
            exposure: prefs.exposure,
            draw_distance_m: prefs
                .distance_m
                .clamp(MIN_DRAW_DISTANCE_M, MAX_DRAW_DISTANCE_M),
            ..Default::default()
        };
        self.fly_speed = prefs.fly;
    }
    pub(super) fn restore_prefs(&mut self, ctx: &egui::Context) {
        let p = prefs();
        self.locale = if p.english {
            Locale::En
        } else {
            Locale::ZhHantHk
        };
        self.locale.select(ctx);
        self.settings.draw_distance_m =
            p.distance_m.clamp(MIN_DRAW_DISTANCE_M, MAX_DRAW_DISTANCE_M);
        self.settings.exposure = p.exposure;
        self.settings.sky = p.sky;
        self.fly_speed = p.fly;
        self.studio.rate = p.speed;
        self.studio.switch_copy = p.switch_copy;
        typography(ctx, p.ui_scale);
        self.studio.prefs = p;
        self.studio.shelf = true;
        self.studio.select = true;
        self.studio.distance = 5.;
        self.studio.time = 66428.;
    }
    pub(super) fn preferences(&mut self, ui: &mut egui::Ui) {
        let l = self.locale;
        let title = tr(l, "Preferences", "偏好設定");
        if self.studio.prefs.dock_preferences {
            egui::Panel::right("prefs-dock")
                .resizable(true)
                .default_size(394.)
                .size_range(310.0..=540.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.heading(title);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(tr(l, "Close", "關閉")).clicked() {
                                self.studio.settings = false;
                            }
                            if ui.button(tr(l, "Float", "浮動視窗")).clicked() {
                                self.studio.prefs.dock_preferences = false;
                            }
                        });
                    });
                    self.preference_fields(ui);
                });
        } else {
            let mut open = true;
            egui::Window::new(title)
                .id(egui::Id::new("floating-preferences"))
                .fade_in(false)
                .open(&mut open)
                .default_size([644., 468.])
                .min_size([310., 200.])
                .default_pos(ui.ctx().content_rect().center() - egui::vec2(322., 234.))
                .resizable(true)
                .collapsible(false)
                .show(ui.ctx(), |ui| self.preference_fields(ui));
            self.studio.settings &= open;
        }
    }

    fn preference_fields(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let locale = self.locale;
        let t = |a, b| tr(locale, a, b);
        let categories = [
            t("Interface", "介面"),
            t("Viewport & Lighting", "視口與燈光"),
            t("Editing & Navigation", "編輯與導航"),
            t("Animation & Traffic", "動畫與行車"),
            t("Keymap", "快捷鍵"),
            t("Save & Load", "儲存與載入"),
            t("File Paths", "檔案路徑"),
            t("System & MCP", "系統與 MCP"),
            t("Graphics", "圖形設定"),
        ];
        let st = &mut self.studio;
        let p = &mut st.prefs;
        ui.visuals_mut().override_text_color = Some(egui::Color32::from_gray(217));
        let wide = ui.available_width() >= 550.;
        let choose_page = |ui: &mut egui::Ui, category: &mut usize, filter: &mut String| {
            ui.add(
                egui::TextEdit::singleline(filter)
                    .hint_text(t("Search…", "搜尋…"))
                    .desired_width(ui.available_width()),
            );
            let query = filter.to_lowercase();
            if !categories.iter().any(|s| s.to_lowercase().contains(&query)) {
                ui.weak(t("No matching category", "找不到相符的分類"));
            }
            for (i, label) in categories.iter().enumerate() {
                if label.to_lowercase().contains(&query)
                    && ui.selectable_value(category, i, *label).clicked()
                {
                    filter.clear();
                    if !wide {
                        ui.close();
                    }
                }
            }
        };
        if wide {
            egui::Panel::left("preferences-categories")
                .exact_size(182.)
                .frame(egui::Frame::new().inner_margin(egui::Margin {
                    right: 14,
                    ..Default::default()
                }))
                .show_separator_line(false)
                .resizable(false)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("pages")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            choose_page(ui, &mut st.category, &mut st.filter);
                        });
                });
        }
        ui.horizontal_wrapped(|ui| {
            if wide {
                ui.heading(egui::RichText::new(categories[st.category]).strong());
            } else {
                egui::ComboBox::from_id_salt("settings-page")
                    .width(175.)
                    .selected_text(categories[st.category])
                    .show_ui(ui, |ui| choose_page(ui, &mut st.category, &mut st.filter));
            }
            if !p.dock_preferences {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(t("Dock right", "停靠右側")).clicked() {
                        p.dock_preferences = true;
                    }
                });
            }
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt(("prefs", st.category))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().text_edit_width = (ui.available_width() - 104.).max(100.);
                match st.category {
                    8 => p.graphics.panel(
                        ui,
                        locale,
                        &mut self.settings.draw_distance_m,
                        &self.graphics,
                        &self.wgpu_state,
                    ),
                    0 => {
                        ui.horizontal(|ui| {
                            ui.label(t("Language", "介面語言"));
                            egui::ComboBox::from_id_salt("locale")
                                .selected_text(if p.english { "English" } else { "繁體中文" })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut p.english, false, "繁體中文");
                                    ui.selectable_value(&mut p.english, true, "English");
                                });
                        });
                        ui.checkbox(
                            &mut p.icon_only,
                            t("Icons only on tool shelf", "工具列只顯示圖示"),
                        );
                        ui.group(|ui| {
                            ui.label(t(
                                "Interface scale · relative to system DPI",
                                "介面比例 · 以系統 DPI 為基準",
                            ));
                            let mut percent = p.ui_scale * 100.;
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::Slider::new(&mut percent, 75.0..=200.)
                                        .suffix("%")
                                        .integer(),
                                );
                                if ui.button(t("Reset", "重設")).clicked() {
                                    percent = 100.
                                }
                            });
                            ui.horizontal(|ui| {
                                for n in [100, 125, 150] {
                                    if ui
                                        .selectable_label(percent == n as f32, format!("{n}%"))
                                        .clicked()
                                    {
                                        percent = n as f32;
                                    }
                                }
                            });
                            if percent != p.ui_scale * 100. {
                                p.ui_scale = percent / 100.;
                                typography(&ctx, p.ui_scale);
                            }
                        });
                        ui.checkbox(&mut p.compass, t("Navigation compass", "視角指南針"));
                    }
                    1 => {
                        ui.group(|ui| {
                            ui.label(t("Exposure", "曝光"));
                            ui.horizontal(|ui| {
                                ui.add(egui::Slider::new(&mut p.exposure, 0.5..=2.5).suffix("×"));
                                if ui.small_button(t("Reset", "重設")).clicked() {
                                    p.exposure = 1.
                                }
                            });
                        });
                        ui.checkbox(&mut p.sky, t("Sky background", "天空背景"));
                    }
                    2 => {
                        ui.group(|ui| {
                            ui.label(t("Fly speed", "飛行速度"));
                            ui.horizontal(|ui| {
                                ui.add(egui::Slider::new(&mut p.fly, 1.0..=160.).suffix(" m/s"));
                                if ui.small_button(t("Reset", "重設")).clicked() {
                                    p.fly = 30.
                                }
                            });
                        });
                        ui.checkbox(&mut p.snap, t("Snap on load", "載入時啟用吸附"));
                    }
                    3 => {
                        ui.group(|ui| {
                            ui.label(t("Clock rate", "播放倍速"));
                            ui.horizontal(|ui| {
                                ui.add(egui::Slider::new(&mut p.speed, 0.25..=30.).suffix("×"));
                                if ui.small_button(t("Reset", "重設")).clicked() {
                                    p.speed = 1.
                                }
                            });
                        });
                    }
                    4 => {
                        ui.label(t(
                            "Ctrl+Shift+L Studio Console",
                            "Ctrl+Shift+L Studio 主控台",
                        ));
                        ui.label(t("F1 Tutorial", "F1 使用教學"));
                        ui.label(t("Ctrl+` / F12 Terminal", "Ctrl+` / F12 終端機"));
                        ui.checkbox(&mut p.keys, t("Space plays or pauses", "空白鍵播放或暫停"));
                        ui.label(t(
                            "W Move    E Rotate    G Slide    T Shelf",
                            "W 移動    E 旋轉    G 沿軌滑動    T 工具列",
                        ));
                        ui.label(t(
                            "Ctrl+, Preferences    Ctrl+S Review",
                            "Ctrl+, 偏好設定    Ctrl+S 檢視變更",
                        ));
                        ui.label(t(
                            "Ctrl+Z Undo    Ctrl+Shift+Z Redo",
                            "Ctrl+Z 復原    Ctrl+Shift+Z 重做",
                        ));
                    }
                    5 => {
                        ui.checkbox(
                            &mut p.protect,
                            t(
                                "Protect UserData In-Place Save",
                                "保護 UserData 原地覆寫（唯讀安全鎖）",
                            ),
                        );
                        ui.checkbox(
                            &mut p.backup,
                            t("Keep the first .bak", "保留首次儲存的 .bak 備份"),
                        );
                        ui.checkbox(
                            &mut st.switch_copy,
                            t(
                                "Switch active route to saved copy",
                                "儲存後立即切換至此副本繼續編輯",
                            ),
                        );
                    }
                    7 => console::system_preferences(
                        ui,
                        locale,
                        &mut p.mcp_port,
                        &mut self.bridge,
                        &mut self.last_error,
                    ),
                    _ => {
                        for (name, val, exe) in [
                            ("Blender", &mut p.blender, true),
                            (t("Object library", "物件庫"), &mut p.home, false),
                        ] {
                            ui.label(name);
                            ui.horizontal(|ui| {
                                ui.text_edit_singleline(val);
                                if ui.button(t("Browse…", "瀏覽…")).clicked() {
                                    let picker = rfd::FileDialog::new();
                                    if let Some(path) = if exe {
                                        picker.pick_file()
                                    } else {
                                        picker.pick_folder()
                                    } {
                                        *val = path.display().to_string()
                                    }
                                }
                            });
                        }
                    }
                }
                ui.separator();
                if ui
                    .button(t("Apply & save preferences", "套用並儲存偏好設定"))
                    .clicked()
                {
                    p.switch_copy = st.switch_copy;
                    p.distance_m = self.settings.draw_distance_m;
                    let result = (|| -> Result<()> {
                        let path = config();
                        fs::create_dir_all(path.parent().context("preferences")?)?;
                        fs::write(path, serde_json::to_vec_pretty(p)?)?;
                        Ok(())
                    })();
                    if let Err(e) = result {
                        self.last_error = Some(e.to_string())
                    } else {
                        self.locale = if p.english {
                            Locale::En
                        } else {
                            Locale::ZhHantHk
                        };
                        self.locale.select(&ctx);
                        self.settings.exposure = p.exposure;
                        self.settings.sky = p.sky;
                        self.fly_speed = p.fly;
                        st.rate = p.speed;
                        self.work.no_backup = !p.backup;
                        self.work.gizmo.snap = p.snap;
                    }
                }
            });
    }
    pub(super) fn start_crossover(&mut self) {
        self.workspace(1);
        let p = &mut self.studio.align;
        let step = self.route.as_ref().map_or(25., |r| r.scene.block_length);
        p.phase = alignment::Step::Start;
        p.at = (self.track_pos / step).floor() * step;
        p.end = p.at + 4. * step;
        p.target = self
            .route
            .as_ref()
            .and_then(|r| r.scene.rail_ids().into_iter().find(|i| *i != 0))
            .unwrap_or(0);
    }
    pub(super) fn workspace(&mut self, i: usize) {
        self.studio.align.phase = alignment::Step::Off;
        self.studio.select = i == 0;
        self.studio.page = i;
        self.command_tab = None;
        self.work.gizmo.handles = i == 1;
        self.work.colors = i == 2;
        self.work.palette = i == 5;
        self.studio.objects.import = false;
        self.studio.preview = None;
        self.studio.table.open = i == 3;
        self.studio.table.floating = false;
        self.studio.objects.spline = i == 4 && self.route.is_some();
        self.studio.objects.pick_end = false;
        self.studio.objects.ready = false;
        self.studio.objects.commit = false;
        self.work.placing = None;
        self.studio.pick_stop = false;
        if i == 2 {
            self.outliner_tab = OutlinerTab::Signals
        }
    }
    pub(super) fn shell(&mut self, ui: &mut egui::Ui) {
        let l = self.locale;
        let t = |a, b| tr(l, a, b);
        if !ui.ctx().egui_wants_keyboard_input() && self.work.diff.is_none() {
            if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Comma)) {
                self.studio.settings = true
            }
            if ui.input(|i| i.key_pressed(egui::Key::T)) {
                self.studio.shelf ^= true
            }
            if self.studio.prefs.keys && ui.input(|i| i.key_pressed(egui::Key::Space)) {
                self.studio.play ^= true
            }
        }
        egui::Panel::top("shell").show(ui, |ui| {
            egui::ScrollArea::horizontal()
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (menu, items) in [
                            (
                                t("File", "檔案"),
                                vec![
                                    (0, t("Open route…", "開啟路線…")),
                                    (14, l.tr("Reload")),
                                    (24, t("Train & route files…", "列車及路線設定檔…")),
                                    (20, t("Convert legacy BVE route…", "轉換舊版 BVE 路線…")),
                                    (1, t("Review and save…", "檢視變更並儲存…")),
                                    (2, t("Import / Convert 3D Object…", "匯入／轉換 3D 物件…")),
                                ],
                            ),
                            (
                                t("Edit", "編輯"),
                                vec![
                                    (3, t("Undo", "復原")),
                                    (4, t("Redo", "重做")),
                                    (16, t("Duplicate object    Ctrl+D", "複製物件    Ctrl+D")),
                                    (17, t("Delete selection    Del", "刪除所選項目    Del")),
                                    (5, t("Preferences…    Ctrl+,", "偏好設定…    Ctrl+,")),
                                ],
                            ),
                            (
                                t("View", "檢視"),
                                vec![(6, t("Tool shelf", "工具列")), (7, t("Grid", "格線"))],
                            ),
                            (
                                t("Add", "新增"),
                                vec![
                                    (8, t("Free object", "自由物件")),
                                    (9, t("Beacon", "應答器")),
                                ],
                            ),
                            (
                                t("Track & Traffic", "軌道與行車"),
                                vec![
                                    (22, t("Track commands…", "軌道指令…")),
                                    (23, t("Route commands…", "路線指令…")),
                                    (15, t("Track crossover", "道岔換軌")),
                                    (10, t("Alignment", "線形與換軌")),
                                    (11, t("Timetable", "時間表與列車運行圖")),
                                ],
                            ),
                            (
                                t("Window", "視窗"),
                                vec![
                                    (12, t("Asset palette", "物件庫面板")),
                                    (
                                        19,
                                        t(
                                            "Studio Console    Ctrl+Shift+L",
                                            "Studio 主控台    Ctrl+Shift+L",
                                        ),
                                    ),
                                    (18, t("Terminal    Ctrl+` / F12", "終端機    Ctrl+` / F12")),
                                ],
                            ),
                            (
                                t("Help", "說明"),
                                vec![
                                    (21, t("Tutorial    F1", "使用教學    F1")),
                                    (13, t("Shortcuts", "快捷鍵")),
                                ],
                            ),
                        ] {
                            ui.menu_button(menu, |ui| {
                                if menu == t("Help", "說明") {
                                    console::log_actions(ui, l);
                                    ui.separator();
                                }
                                for (id, label) in items {
                                    if ui.button(label).clicked() {
                                        ui.close();
                                        match id {
                                            0 => self.browser.show(),
                                            20 => self.open_converter(),
                                            21 => self.studio.tutorial.open = true,
                                            24 => {
                                                self.studio.settings = false;
                                                self.companion.open = true;
                                            }
                                            22 | 23 => {
                                                self.studio.settings = false;
                                                self.companion.open = false;
                                                if self.route.is_none() {
                                                    self.browser.show();
                                                }
                                                self.studio.converter = None;
                                                self.command_tab = Some(id == 22);
                                            }
                                            18 => self.open_terminal(),
                                            19 => self.console.open ^= true,
                                            14 => {
                                                if let Some(path) = self.route_path.clone() {
                                                    if let Err(e) = self.load_route(&path, true) {
                                                        self.last_error = Some(e.to_string());
                                                    }
                                                }
                                            }
                                            15 => self.start_crossover(),
                                            16 | 17 => {
                                                if let Err(e) = if id == 16 {
                                                    self.duplicate()
                                                } else {
                                                    self.remove_selection()
                                                } {
                                                    self.last_error = Some(e.to_string());
                                                }
                                            }
                                            1 => {
                                                self.work.diff =
                                                    self.route.as_ref().map(|r| r.history.diff())
                                            }
                                            2 => {
                                                self.workspace(5);
                                                self.studio.objects.import = true;
                                            }
                                            3 | 4 => {
                                                if let Err(e) = self.history_step(id == 4) {
                                                    self.last_error = Some(e.to_string())
                                                }
                                            }
                                            5 | 13 => {
                                                self.studio.settings = true;
                                                if id == 13 {
                                                    self.studio.filter.clear();
                                                    self.studio.category = 4
                                                }
                                            }
                                            6 => self.studio.shelf ^= true,
                                            7 => self.settings.visibility.show_grid ^= true,
                                            8 | 12 => self.workspace(5),
                                            9 => {
                                                self.workspace(2);
                                                self.work.placing = Some(-1)
                                            }
                                            10 => self.workspace(1),
                                            _ => self.workspace(3),
                                        }
                                    }
                                }
                            });
                        }
                        ui.separator();
                        for (i, label) in [
                            t("Layout", "路線佈局"),
                            t("Alignment", "線形與換軌"),
                            t("Signalling", "信號與應答器"),
                            t("Timetable & Traffic", "時間表與 AI 列車"),
                            t("Spline", "連續樣條"),
                            t("Assets", "物件與轉檔"),
                        ]
                        .iter()
                        .enumerate()
                        {
                            if ui
                                .add_sized(
                                    [64., 26.],
                                    egui::Button::selectable(self.studio.page == i, *label),
                                )
                                .clicked()
                            {
                                self.workspace(i)
                            }
                        }
                    })
                });
        });
        let s = &mut self.studio;
        if s.play {
            let dt = self.last_dt as f64 * s.rate;
            s.time += dt;
            if self.mode == CameraMode::TrackFollow {
                self.track_pos = (self.track_pos + s.cruise * dt / 3.6)
                    .min(self.route.as_ref().map_or(0., |r| r.scene.extent))
            }
        }
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(24.);
                let hint = if s.align.crossing() || s.objects.spline {
                    t("Click rail · Esc cancel", "左鍵點選軌道 · Esc 取消")
                } else if self.work.placing.is_some() {
                    t(
                        "Click to stamp · Wheel rotates · Esc cancel",
                        "左鍵放置 · 滾輪旋轉 · Esc 取消",
                    )
                } else if self.mode == CameraMode::FreeFly {
                    t(
                        "Right drag + WASD fly · F focus",
                        "按住右鍵 + WASD 飛行 · F 聚焦",
                    )
                } else {
                    t(
                        "Click select · Drag handles · F focus · T tools",
                        "左鍵選取 · 拖曳控制柄 · F 聚焦 · T 工具列",
                    )
                };
                ui.label(hint);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (x, id) = s.cursor.unwrap_or((self.track_pos, self.track_rail));
                    ui.monospace(format!(
                        "{}  {:.3} km    {}  {}     {:.0} FPS",
                        t("Mileage", "里程"),
                        x / 1000.,
                        t("Rail", "軌道"),
                        id,
                        self.fps
                    ));
                });
            });
        });
        egui::Panel::bottom("simulation").show(ui, |ui| {
            egui::CollapsingHeader::new(t(
                "▶  Animation & traffic simulation",
                "▶  動畫與行車模擬台",
            ))
            .default_open(true)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(t("Time", "時間"));
                    clock_ui(ui, &mut s.time);
                    if ui
                        .button(if s.play {
                            t("Ⅱ Pause", "Ⅱ 暫停")
                        } else {
                            t("▶ Play", "▶ 播放")
                        })
                        .clicked()
                    {
                        s.play ^= true
                    }
                    egui::ComboBox::from_id_salt("rate")
                        .width(62.)
                        .selected_text(format!("{}×", s.rate))
                        .show_ui(ui, |ui| {
                            for n in [0.25, 1., 2., 5., 10., 30.] {
                                ui.selectable_value(&mut s.rate, n, format!("{n}×"));
                            }
                        });
                    ui.separator();
                    ui.label(t("Doors / PSD", "車門／幕門"));
                    for (i, label) in [t("Auto", "自動"), t("Closed", "關閉"), t("Open", "開啟")]
                        .into_iter()
                        .enumerate()
                    {
                        if ui
                            .selectable_label(
                                if !s.manual {
                                    i == 0
                                } else {
                                    i == 1 + s.doors as usize
                                },
                                label,
                            )
                            .clicked()
                        {
                            s.manual = i != 0;
                            s.doors = f64::from(i == 2)
                        }
                    }
                    for (label, x, unit, range) in [
                        (
                            t("Train distance", "模擬列車距離"),
                            &mut s.distance,
                            " m",
                            -500.0..=500.,
                        ),
                        (t("Speed", "車速"), &mut s.speed, " km/h", 0.0..=160.),
                        (t("Cruise", "巡航"), &mut s.cruise, " km/h", 0.0..=140.),
                    ] {
                        ui.separator();
                        ui.label(label);
                        ui.add(egui::DragValue::new(x).suffix(unit).range(range));
                    }
                    ui.separator();
                    ui.label(t("Section aspect", "區間燈號"));
                    ui.add(egui::DragValue::new(&mut s.section).range(0..=10));
                    if ui.small_button(t("Reset", "重設")).clicked() {
                        s.manual = false;
                        s.doors = 0.;
                        s.distance = 5.;
                        s.speed = 0.;
                        s.cruise = 0.;
                        s.section = 0;
                        s.rate = 1.;
                    }
                });
            });
        });
    }
    pub(super) fn shelf(&mut self, ui: &mut egui::Ui) {
        if !self.studio.shelf {
            return;
        }
        let t = |a, b| tr(self.locale, a, b);
        let tools = [
            (
                t("Select (Q)", "選取 (Q)"),
                t(
                    "Q · Click a scene object to inspect",
                    "Q · 點選場景物件以檢視屬性",
                ),
            ),
            (
                t("Move (W)", "平移 (W)"),
                t(
                    "W · Drag a coloured axis to move",
                    "W · 拖曳彩色座標軸以平移",
                ),
            ),
            (
                t("Rotate (E)", "旋轉 (E)"),
                t("E · Drag a ring to rotate", "E · 拖曳圓環旋轉物件"),
            ),
            (
                t("Slide (G)", "沿軌滑動 (G)"),
                t("G · Drag along the running rail", "G · 拖曳物件以改變里程"),
            ),
            (
                t("Place asset", "擺放物件"),
                t(
                    "Choose an asset then click to stamp",
                    "選取物件後點按軌道放置",
                ),
            ),
            (
                t("Spline", "連續樣條"),
                t(
                    "Pick two blocks for arrays or lofts",
                    "選擇起訖區塊以排列物件或放樣",
                ),
            ),
            (
                t("Alignment", "線形坡彎"),
                t(
                    "Select a block to set curve, cant and grade",
                    "點選區塊以設定彎道、超高及坡度",
                ),
            ),
            (
                t("Crossover", "道岔換軌"),
                t(
                    "Pick start and target rail to create a turnout",
                    "點選起點及目標副軌以建立道岔",
                ),
            ),
        ];
        let compact = self.studio.prefs.icon_only;
        egui::Panel::left("tool-shelf")
            .exact_size(if compact { 52. } else { 142. })
            .show(ui, |ui| {
                shelf_toggle(ui, self.locale, &mut self.studio.prefs.icon_only);
                let active = if self.studio.align.crossing() {
                    7
                } else if self.studio.objects.spline {
                    5
                } else if self.work.palette || self.work.placing.is_some() {
                    4
                } else if self.studio.select {
                    0
                } else if self.studio.page == 1 {
                    6
                } else {
                    match self.work.gizmo.mode {
                        Mode::Translate => 1,
                        Mode::Rotate => 2,
                        Mode::Slide => 3,
                    }
                };
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for (i, (name, hint)) in tools.into_iter().enumerate() {
                            if i == 4 {
                                ui.separator();
                            }
                            let (rect, res) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 36.),
                                egui::Sense::click(),
                            );
                            let fg = egui::Color32::from_rgb(140, 218, 247);
                            let painter = ui.painter();
                            if i == active || res.hovered() {
                                painter.rect_filled(
                                    rect,
                                    4.,
                                    if i == active {
                                        egui::Color32::from_rgb(24, 92, 127)
                                    } else {
                                        egui::Color32::from_gray(63)
                                    },
                                );
                            }
                            let center = if compact {
                                rect.center()
                            } else {
                                rect.left_center() + egui::vec2(16., 0.)
                            };
                            let paths: &[&[(i8, i8)]] = match i {
                                0 => &[&[(-6, -8), (8, 1), (2, 2), (-1, 8), (-6, -8)]],
                                1 => &[&[(-8, 0), (8, 0), (5, -3)], &[(0, 8), (0, -8), (-3, -5)]],
                                2 => &[&[(5, -5), (5, 0), (9, -3)]],
                                3 => &[
                                    &[(-8, -4), (8, -4)],
                                    &[(-8, 4), (8, 4)],
                                    &[(2, -8), (8, -4), (2, 0)],
                                ],
                                4 => &[
                                    &[(0, -8), (8, -4), (8, 4), (0, 8), (-8, 4), (-8, -4), (0, -8)],
                                    &[(-8, -4), (0, 0), (8, -4)],
                                    &[(0, 0), (0, 8)],
                                ],
                                5 => &[&[(-8, 7), (-4, -4), (4, 4), (8, -7)]],
                                6 => &[&[(-8, 6), (8, -6), (8, 6), (-8, 6)]],
                                _ => &[
                                    &[(-6, 8), (-6, -8)],
                                    &[(6, 8), (6, -8)],
                                    &[(-6, 6), (6, -6)],
                                ],
                            };
                            if i == 2 {
                                painter.circle_stroke(center, 7., (1.6, fg));
                            }
                            for line in paths {
                                for w in line.windows(2) {
                                    let pt =
                                        |(x, y): (i8, i8)| center + egui::vec2(x.into(), y.into());
                                    painter.line_segment([pt(w[0]), pt(w[1])], (1.6, fg));
                                }
                            }
                            if !compact {
                                painter.text(
                                    center + egui::vec2(17., 0.),
                                    egui::Align2::LEFT_CENTER,
                                    name,
                                    egui::FontId::proportional(14.),
                                    egui::Color32::WHITE,
                                );
                            }
                            res.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::Button,
                                    true,
                                    i == active,
                                    name,
                                )
                            });
                            if res
                                .on_hover_ui(|ui| {
                                    ui.strong(name);
                                    ui.label(hint);
                                })
                                .clicked()
                            {
                                self.work.placing = None;
                                self.studio.pick_stop = false;
                                match i {
                                    0..=3 => {
                                        self.workspace(0);
                                        self.studio.select = i == 0;
                                        self.work.gizmo.mode = match i {
                                            2 => Mode::Rotate,
                                            3 => Mode::Slide,
                                            _ => Mode::Translate,
                                        };
                                    }
                                    4 => self.workspace(5),
                                    5 => self.workspace(4),
                                    6 => self.workspace(1),
                                    _ => self.start_crossover(),
                                }
                            }
                        }
                    });
            });
    }
    pub(super) fn navigation(&mut self, ui: &mut egui::Ui) {
        let l = self.locale;
        let t = |en, zh| tr(l, en, zh);
        let assets = self.work.palette || self.studio.objects.import;
        let spline = self.studio.objects.spline;
        let wide = assets || spline;
        egui::Panel::left(if wide { "bve-tools" } else { "bve-outliner" })
            .resizable(true)
            .default_size(if wide { 364. } else { 275. })
            .size_range(if wide { 300.0..=500.0 } else { 220.0..=420.0 })
            .show(ui, |ui| {
                let import = self.studio.objects.import;
                ui.horizontal_wrapped(|ui| {
                    if ui.selectable_label(!wide, t("Route", "路線")).clicked() && wide {
                        self.workspace(0);
                    }
                    if ui
                        .selectable_label(assets && !import, t("Assets", "物件庫"))
                        .clicked()
                        && (!assets || import)
                    {
                        self.workspace(5);
                    }
                    if ui.selectable_label(import, t("Import", "匯入")).clicked() && !import {
                        self.workspace(5);
                        self.studio.objects.import = true;
                    }
                    if spline {
                        ui.selectable_label(true, t("Spline", "樣條"))
                            .on_hover_text(t("Choose Route to finish", "選擇路線以結束"));
                    }
                });
                ui.separator();
                if self.work.palette || self.studio.objects.import || self.studio.objects.spline {
                    egui::ScrollArea::vertical()
                        .id_salt((
                            "asset-page",
                            self.studio.objects.import,
                            self.studio.objects.spline,
                        ))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            self.object_panel(ui);
                            if self.work.palette && !self.studio.objects.import {
                                self.asset_palette(ui);
                            }
                        });
                } else {
                    self.object_panel(ui);
                    self.draw_outliner(ui);
                }
            });
    }
    pub(super) fn apply(&mut self, ops: Vec<Patch>) {
        if let Err(e) = self.try_apply(&ops) {
            self.last_error = Some(e.to_string());
        }
    }
    pub(super) fn try_apply(&mut self, ops: &[Patch]) -> Result<()> {
        if !ops.is_empty() {
            let Some(r) = self.route.as_mut() else {
                return Ok(());
            };
            let moved = ops
                .iter()
                .filter_map(|op| {
                    if let Patch::Delete(n) = op {
                        Some(*n)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            let mut doc = r.history.doc.clone();
            doc.batch(ops)?;
            let scene = RouteScene::build(&doc)?;
            r.history.transaction(doc, None, &moved)?;
            self.present(scene, None);
        }
        Ok(())
    }
}
pub(super) fn clock_ui(ui: &mut egui::Ui, time: &mut f64) -> egui::Response {
    ui.add(
        egui::DragValue::new(time)
            .range(0.0..=3599999.)
            .speed(1.)
            .custom_formatter(|v, _| Clock(v as u32).display())
            .custom_parser(|v| Clock::parse(v).map(|c| c.0 as f64)),
    )
}
pub(super) fn compass(p: &egui::Painter, r: egui::Rect, camera: CameraPose) {
    let origin = r.right_top() + egui::vec2(-54., 56.);
    p.circle_filled(origin, 44., egui::Color32::from_black_alpha(110));
    for (axis, name, color) in [
        (DVec3::X, "X", egui::Color32::LIGHT_RED),
        (DVec3::Y, "Y", egui::Color32::LIGHT_GREEN),
        (DVec3::Z, "Z", egui::Color32::LIGHT_BLUE),
    ] {
        let end =
            origin + egui::vec2(axis.dot(camera.right) as f32, -axis.dot(camera.up) as f32) * 31.;
        p.line_segment([origin, end], (2., color));
        p.circle_filled(end, 9., color);
        p.text(
            end,
            egui::Align2::CENTER_CENTER,
            name,
            egui::FontId::monospace(13.),
            egui::Color32::BLACK,
        );
    }
}

fn effective_ppp(native: f32, scale: f32) -> f32 {
    native * scale.clamp(0.75, 2.)
}
pub(super) fn typography(ctx: &egui::Context, scale: f32) {
    let native = ctx.native_pixels_per_point().unwrap_or(1.);
    ctx.set_zoom_factor(effective_ppp(native, scale) / native);
    ctx.all_styles_mut(|s| {
        use egui::TextStyle::*;
        for (style, min) in [
            (Body, 14.5),
            (Button, 14.),
            (Heading, 17.5),
            (Small, 12.),
            (Monospace, 13.),
        ] {
            if let Some(font) = s.text_styles.get_mut(&style) {
                font.size = font.size.max(min)
            }
        }
        s.visuals.weak_text_color = Some(egui::Color32::from_gray(166));
        s.spacing.interact_size.y = 24.;
    });
}
#[test]
fn scale_native_dpi() {
    assert_eq!(effective_ppp(1.5, 1.25), 1.875);
    assert_eq!(effective_ppp(2., 3.), 4.);
}

/// Draw the chevrons directly so this works without an icon font.
pub(super) fn shelf_toggle(ui: &mut egui::Ui, l: Locale, compact: &mut bool) {
    let label = if *compact {
        tr(l, "Show tool labels", "顯示工具名稱")
    } else {
        tr(l, "Icons only", "只顯示圖示")
    };
    let (rect, r) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 29.), egui::Sense::click());
    let p = ui.painter();
    let color = ui.visuals().text_color();
    if r.hovered() {
        p.rect_filled(rect, 4., ui.visuals().widgets.hovered.bg_fill);
    }
    let c = if *compact {
        rect.center()
    } else {
        rect.left_center() + egui::vec2(16., 0.)
    };
    let dir = if *compact { 1. } else { -1. };
    for dx in [-3., 3.] {
        p.add(egui::Shape::line(
            vec![
                c + egui::vec2(dx - dir * 2., -5.),
                c + egui::vec2(dx + dir * 2., 0.),
                c + egui::vec2(dx - dir * 2., 5.),
            ],
            egui::Stroke::new(1.6, color),
        ));
    }
    if !*compact {
        p.text(
            c + egui::vec2(17., 0.),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(14.),
            color,
        );
    }
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    if r.on_hover_text(label).clicked() {
        *compact = !*compact;
    }
    ui.separator();
}
