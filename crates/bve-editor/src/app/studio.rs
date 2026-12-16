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
    pub protect: bool,
    switch_copy: bool,
    pub blender: String,
    pub home: String,
    english: bool,
    exposure: f32,
    sky: bool,
    fly: f64,
    speed: f64,
    pub backup: bool,
    pub compass: bool,
    keys: bool,
    pub snap: bool,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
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
            compass: true,
            keys: true,
            snap: false,
        }
    }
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
    pub page: usize,
    filter: String,
    category: usize,
    shelf: bool,
    pub copy_root: Option<(PathBuf, PathBuf)>,
    pub switch_copy: bool,
    pub play: bool,
    pub time: f64,
    pub rate: f64,
    pub speed: f64,
    pub distance: f64,
    pub doors: f64,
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
        self.table = Default::default();
        self.align = Default::default();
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
            ..Default::default()
        };
        self.fly_speed = prefs.fly;
    }
    pub(super) fn restore_prefs(&mut self, ctx: &egui::Context) {
        let p: Prefs = fs::read(config())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        self.locale = if p.english {
            Locale::En
        } else {
            Locale::ZhHantHk
        };
        self.locale.select(ctx);
        self.settings.exposure = p.exposure;
        self.settings.sky = p.sky;
        self.fly_speed = p.fly;
        self.studio.rate = p.speed;
        self.studio.switch_copy = p.switch_copy;
        self.studio.prefs = p;
        self.studio.shelf = true;
        self.studio.distance = 5.;
        self.studio.time = 66428.;
    }
    fn preferences(&mut self, ctx: &egui::Context) {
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
        ];
        let st = &mut self.studio;
        let p = &mut st.prefs;
        egui::Window::new(t("Preferences", "偏好設定"))
            .id("preferences".into())
            .default_pos([390., 200.])
            .open(&mut st.settings)
            .default_width(650.)
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(168.);
                        ui.add(
                            egui::TextEdit::singleline(&mut st.filter)
                                .hint_text(t("Search…", "搜尋…")),
                        );
                        for (i, label) in categories.iter().enumerate() {
                            if label.to_lowercase().contains(&st.filter.to_lowercase())
                                && ui
                                    .add_sized(
                                        [168., 29.],
                                        egui::Button::selectable(st.category == i, *label),
                                    )
                                    .clicked()
                            {
                                st.category = i
                            }
                        }
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        ui.set_min_size(egui::vec2(430., 274.));
                        ui.heading(categories[st.category]);
                        ui.separator();
                        match st.category {
                            0 => {
                                ui.checkbox(&mut p.english, "English / 繁體中文");
                                ui.checkbox(&mut p.compass, t("Navigation compass", "視角指南針"));
                            }
                            1 => {
                                ui.add(
                                    egui::Slider::new(&mut p.exposure, 0.5..=2.5)
                                        .text(t("Exposure", "曝光")),
                                );
                                ui.checkbox(&mut p.sky, t("Sky background", "天空背景"));
                            }
                            2 => {
                                ui.add(
                                    egui::Slider::new(&mut p.fly, 1.0..=160.)
                                        .text(t("Fly speed (m/s)", "飛行速度（米／秒）")),
                                );
                                ui.checkbox(&mut p.snap, t("Snap on load", "載入時啟用吸附"));
                            }
                            3 => {
                                ui.add(
                                    egui::Slider::new(&mut p.speed, 0.25..=30.)
                                        .text(t("Clock rate", "播放倍速")),
                                );
                            }
                            4 => {
                                ui.checkbox(
                                    &mut p.keys,
                                    t("Space plays or pauses", "空白鍵播放或暫停"),
                                );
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
                                self.locale.select(ctx);
                                self.settings.exposure = p.exposure;
                                self.settings.sky = p.sky;
                                self.fly_speed = p.fly;
                                st.rate = p.speed;
                                self.work.no_backup = !p.backup;
                                self.work.gizmo.snap = p.snap;
                            }
                        }
                    });
                });
            });
    }
    fn workspace(&mut self, i: usize) {
        self.studio.page = i;
        self.work.gizmo.handles = i == 1;
        self.work.colors = i == 2;
        self.work.palette = i == 5;
        self.studio.table.open = i == 3;
        self.studio.objects.spline = i == 4;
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
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(egui::Color32::from_rgb(105, 198, 246), "openBVE   4.1");
                for (menu, items) in [
                    (
                        t("File", "檔案"),
                        vec![
                            (0, t("Open route…", "開啟路線…")),
                            (1, t("Review and save…", "檢視變更並儲存…")),
                            (2, t("Import / Convert 3D Object…", "匯入／轉換 3D 物件…")),
                        ],
                    ),
                    (
                        t("Edit", "編輯"),
                        vec![
                            (3, t("Undo", "復原")),
                            (4, t("Redo", "重做")),
                            (5, t("Preferences…", "偏好設定…")),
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
                            (10, t("Alignment", "線形與換軌")),
                            (11, t("Timetable", "時間表與列車運行圖")),
                        ],
                    ),
                    (
                        t("Window", "視窗"),
                        vec![
                            (12, t("Asset palette", "物件庫面板")),
                            (5, t("Preferences", "偏好設定")),
                        ],
                    ),
                    (t("Help", "說明"), vec![(13, t("Shortcuts", "快捷鍵"))]),
                ] {
                    ui.menu_button(menu, |ui| {
                        for (id, label) in items {
                            if ui.button(label).clicked() {
                                ui.close();
                                match id {
                                    0 => self.browser.show(),
                                    1 => {
                                        self.work.diff =
                                            self.route.as_ref().map(|r| r.history.diff())
                                    }
                                    2 => self.studio.objects.import = true,
                                    3 | 4 => {
                                        if let Err(e) = self.history_step(id == 4) {
                                            self.last_error = Some(e.to_string())
                                        }
                                    }
                                    5 | 13 => {
                                        self.studio.settings = true;
                                        if id == 13 {
                                            self.studio.category = 4
                                        }
                                    }
                                    6 => self.studio.shelf ^= true,
                                    7 => self.settings.visibility.show_grid ^= true,
                                    8 | 12 => self.work.palette = true,
                                    9 => self.work.placing = Some(-1),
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
        egui::Panel::bottom("animation").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(if s.play {
                        t("⏸ Pause", "⏸ 暫停")
                    } else {
                        t("▶ Play", "▶ 播放")
                    })
                    .clicked()
                {
                    s.play ^= true
                }
                clock_ui(ui, &mut s.time);
                egui::ComboBox::from_id_salt("rate")
                    .width(55.)
                    .selected_text(format!("{}×", s.rate))
                    .show_ui(ui, |ui| {
                        for n in [0.25, 1., 2., 5., 10., 30.] {
                            ui.selectable_value(&mut s.rate, n, format!("{n}×"));
                        }
                    });
                let day = (s.time / 86400.).floor() * 86400.;
                ui.spacing_mut().slider_width = 214.;
                ui.add(egui::Slider::new(&mut s.time, day..=day + 86399.).show_value(false));
                ui.spacing_mut().slider_width = 74.;
                ui.add(
                    egui::Slider::new(&mut s.distance, -500.0..=500.).text(t("Distance", "距離")),
                );
                ui.add(egui::Slider::new(&mut s.speed, 0.0..=160.).text(t("Speed", "車速")));
                ui.add(egui::Slider::new(&mut s.doors, 0.0..=1.).text(t("Doors", "車門")));
                ui.add(egui::Slider::new(&mut s.section, 0..=10).text(t("Section", "閉塞燈號")));
                ui.add(
                    egui::Slider::new(&mut s.cruise, 0.0..=140.)
                        .text(t("Cruise km/h", "巡航 km/h")),
                );
            });
        });
    }
    pub(super) fn shelf(&mut self, ui: &mut egui::Ui) {
        if !self.studio.shelf {
            return;
        }
        let l = self.locale;
        egui::Panel::left("tool-shelf")
            .exact_size(44.)
            .show(ui, |ui| {
                for (mode, icon, name) in [
                    (Mode::Translate, "W", "W Move"),
                    (Mode::Rotate, "E", "E Rotate"),
                    (Mode::Slide, "G", "G Slide"),
                ] {
                    if ui
                        .add_sized(
                            [32., 32.],
                            egui::Button::selectable(
                                self.work.gizmo.mode == mode,
                                egui::RichText::new(icon).size(21.),
                            ),
                        )
                        .on_hover_text(l.tr(name))
                        .clicked()
                    {
                        self.work.gizmo.mode = mode
                    }
                }
                ui.separator();
                for (i, icon, name) in [
                    (1, "R", tr(l, "Track", "軌道")),
                    (2, "S", tr(l, "Signals", "信號機")),
                    (3, "AI", tr(l, "Timetable", "時間表")),
                    (4, "L", tr(l, "Spline", "樣條")),
                    (5, "A", tr(l, "Objects", "物件庫")),
                ] {
                    if ui
                        .add_sized(
                            [32., 32.],
                            egui::Button::new(egui::RichText::new(icon).size(19.)),
                        )
                        .on_hover_text(name)
                        .clicked()
                    {
                        self.workspace(i)
                    }
                }
            });
    }
    pub(super) fn studio_windows(&mut self, ctx: &egui::Context) {
        self.preferences(ctx);
        self.timetable(ctx);
        self.object_windows(ctx);
    }
    pub(super) fn apply(&mut self, ops: Vec<Patch>) {
        if !ops.is_empty() {
            if let Err(e) = (|| -> Result<()> {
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
                doc.batch(&ops)?;
                let scene = RouteScene::build(&doc)?;
                r.history.transaction(doc, None, &moved)?;
                self.present(scene, None);
                Ok(())
            })() {
                self.last_error = Some(e.to_string())
            }
        }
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
