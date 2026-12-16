//! Edit track announcements independently from station arrival/departure sounds.
use super::*;
use bve_core::{
    traffic::{announcement_patches, announcement_position, Directive},
    Meters, SpeedKph,
};

#[derive(Clone, PartialEq)]
struct Draft {
    node: Option<CstNodeId>,
    sound: String,
    speed: SpeedKph,
    all: bool,
    // None means an absolute trigger. A station is identified by its CST node
    // and position because one included node can appear more than once.
    station: Option<(CstNodeId, TrackPos)>,
    before: Meters,
    absolute: TrackPos,
}
impl Draft {
    fn new(idx: &RouteIndex, at: TrackPos) -> Self {
        let next = idx.stations.iter().find(|s| s.track_pos > at);
        let lead = next.map_or(0., |s| (s.track_pos.0 - at.0).min(300.));
        Self {
            node: None,
            sound: String::new(),
            speed: SpeedKph(0.),
            all: false,
            station: next.map(|s| (s.origin.node, s.track_pos)),
            before: Meters(lead),
            absolute: at,
        }
    }
    fn read(doc: &RouteDocument, d: &Directive) -> Self {
        let next = doc
            .index()
            .stations
            .iter()
            .find(|s| s.track_pos >= d.position);
        Self {
            node: Some(d.origin.node),
            sound: d.values.first().cloned().unwrap_or_default(),
            speed: d.announcement_speed(doc).unwrap_or(SpeedKph(0.)),
            all: d.name == "track.announceall",
            station: next.map(|s| (s.origin.node, s.track_pos)),
            before: Meters(next.map_or(0., |s| s.track_pos.0 - d.position.0)),
            absolute: d.position,
        }
    }
    fn position(&self, idx: &RouteIndex) -> Result<TrackPos, String> {
        let Some((id, p)) = self.station else {
            return Ok(self.absolute);
        };
        if !idx
            .stations
            .iter()
            .any(|s| s.origin.node == id && s.track_pos == p)
        {
            return Err("Select the station again / 請重新選擇車站".into());
        }
        announcement_position(p, self.before)
    }
    fn placement_ui(&mut self, ui: &mut egui::Ui, l: Locale, idx: &RouteIndex, at: TrackPos) {
        let t = |a, b| tr(l, a, b);

        ui.horizontal_wrapped(|ui| {
            ui.label(t("Next station", "下一站"));
            let absolute = t("Absolute mileage", "指定里程");
            let selected = idx
                .stations
                .iter()
                .find(|s| Some((s.origin.node, s.track_pos)) == self.station)
                .map_or_else(
                    || absolute.to_owned(),
                    |s| format!("{}   {:.3} km", s.name, s.track_pos.0 / 1000.),
                );
            egui::ComboBox::from_id_salt("announcement-station")
                .width(235.)
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.station.is_none(), absolute)
                        .clicked()
                    {
                        if let Ok(p) = self.position(idx) {
                            self.absolute = p;
                        }
                        self.station = None;
                    }
                    for s in &idx.stations {
                        let key = Some((s.origin.node, s.track_pos));
                        if ui
                            .selectable_value(
                                &mut self.station,
                                key,
                                format!("{}   {:.3} km", s.name, s.track_pos.0 / 1000.),
                            )
                            .changed()
                        {
                            self.before = Meters(
                                if self.before.0 > 0. {
                                    self.before.0
                                } else {
                                    300.
                                }
                                .min(s.track_pos.0.max(0.)),
                            );
                        }
                    }
                });
            if self.station.is_some() {
                ui.label(t("Distance before station", "提前距離"));
                ui.add(
                    egui::DragValue::new(&mut self.before.0)
                        .speed(1.)
                        .suffix(" m")
                        .range(0.0..=f64::MAX),
                );
            } else {
                ui.label(t("Trigger", "播放里程"));
                ui.add(
                    egui::DragValue::new(&mut self.absolute.0)
                        .speed(1.)
                        .suffix(" m")
                        .range(0.0..=f64::MAX),
                );
            }
            if ui
                .button(t("Use camera position", "使用鏡頭里程"))
                .clicked()
            {
                self.absolute = at;
                self.station = None;
            }
            if let Ok(p) = self.position(idx) {
                ui.colored_label(
                    Color32::from_rgb(105, 204, 242),
                    local!(l, "Trigger at {:.3} m", "播放里程 {:.3} m", p.0),
                );
            }
        });
    }
    fn sound_ui(
        &mut self,
        ui: &mut egui::Ui,
        l: Locale,
        doc: &RouteDocument,
        notice: &mut Option<(Color32, String)>,
    ) {
        let t = |a, b| tr(l, a, b);
        ui.horizontal_wrapped(|ui| {
            ui.label(t("Sound file", "廣播音檔"));
            ui.add(
                egui::TextEdit::singleline(&mut self.sound)
                    .desired_width(365.)
                    .hint_text(t(
                        "Path relative to Railway/Sound",
                        "相對於 Railway/Sound 的路徑",
                    )),
            );
            if ui.button(t("Browse sounds…", "選取廣播音檔…")).clicked() {
                let mut picker = rfd::FileDialog::new()
                    .add_filter(t("Sound", "聲音"), &["wav", "ogg", "flac", "mp3"]);
                if let Some(dir) = doc.asset_roots().sound_root() {
                    picker = picker.set_directory(dir);
                }
                if let Some(file) = picker.pick_file() {
                    if let Some(name) = relative_sound(doc, &file) {
                        self.sound = name;
                        *notice = None;
                    } else {
                        let message = t(
                            "Choose a file under Railway/Sound or enter a relative path.",
                            "請選取 Railway/Sound 內的音檔，或輸入相對路徑。",
                        );
                        *notice = Some((Color32::GOLD, message.into()));
                    }
                }
            }
            ui.label(t("Reference speed", "基準速度"));
            ui.add(
                egui::DragValue::new(&mut self.speed.0)
                    .speed(0.5)
                    .suffix(" km/h")
                    .range(0.0..=f64::MAX),
            )
            .on_hover_text(t(
                "Leave at 0 for normal playback.",
                "設為 0 以正常速度播放。",
            ));
            ui.add_enabled(
                self.node.is_none(),
                egui::Checkbox::new(&mut self.all, t("All cars", "全列車廂")),
            );
        });
    }
    fn action_ui(
        &self,
        ui: &mut egui::Ui,
        l: Locale,
        doc: &RouteDocument,
        pending: bool,
    ) -> Option<Action> {
        let t = |a, b| tr(l, a, b);
        let idx = doc.index();
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            let patches = self.patches(doc);
            let label = if self.node.is_some() {
                t("Apply changes", "套用變更")
            } else {
                t("Insert announcement", "插入廣播")
            };
            let ready = patches.as_ref().is_ok_and(|p| !p.is_empty()) && pending;
            if ui.add_enabled(ready, egui::Button::new(label)).clicked() {
                if let Ok(ops) = patches {
                    action = Some(Action::Change(ops));
                }
            } else if let Err(message) = patches {
                if self.sound.is_empty() {
                    ui.label(t("Select a sound to continue.", "請選擇廣播音檔。"));
                } else {
                    ui.label(tr(l, &message, "請檢查廣播音檔、位置及速度。"))
                        .on_hover_text(&message);
                }
            }
            if let Some(node) = self.node {
                let single = idx.traffic.iter().filter(|d| d.origin.node == node).count() == 1;
                if ui
                    .add_enabled(
                        single && !pending,
                        egui::Button::new(t("Delete announcement", "刪除廣播")),
                    )
                    .clicked()
                {
                    action = Some(Action::Change(vec![Patch::Delete(node)]));
                }
            }
            if let Ok(p) = self.position(idx) {
                if ui.button(t("View in 3D", "在 3D 視口定位")).clicked() {
                    action = Some(Action::Locate(p));
                }
            }
        });
        action
    }
    fn patches(&self, doc: &RouteDocument) -> Result<Vec<Patch>, String> {
        announcement_patches(
            doc,
            self.node,
            self.position(doc.index())?,
            self.sound.trim(),
            self.speed,
            self.all,
        )
    }
}

#[derive(Default)]
pub(super) struct Panel {
    original: Option<Draft>,
    draft: Option<Draft>,
    notice: Option<(Color32, String)>,
    checked: Option<(String, Option<PathBuf>)>,
}

pub(super) enum Action {
    Change(Vec<Patch>),
    History(bool),
    Locate(TrackPos),
}

fn relative_sound(doc: &RouteDocument, file: &Path) -> Option<String> {
    let file = file.canonicalize().ok()?;
    doc.asset_roots().sound_roots().iter().find_map(|root| {
        let relative = file.strip_prefix(root.canonicalize().ok()?).ok()?;
        Some(relative.to_str()?.replace('/', "\\"))
    })
}
fn resolve_sound(doc: &RouteDocument, path: &str) -> Option<PathBuf> {
    let relative = PathBuf::from(path.replace('\\', "/"));
    if !relative
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return None;
    }
    doc.asset_roots().sound_roots().iter().find_map(|root| {
        bve_core::resolve_case_insensitive_path(&root.join(&relative)).filter(|p| p.is_file())
    })
}
impl Panel {
    #[cfg(test)]
    pub(super) fn select_first(&mut self, doc: &RouteDocument) {
        if let Some(d) = doc.index().traffic.iter().find(|d| d.is_announcement()) {
            self.select(Draft::read(doc, d));
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.original != self.draft
    }
    pub(super) fn refresh(&mut self) {
        if !self.pending() {
            *self = Self::default();
        }
    }
    fn select(&mut self, draft: Draft) {
        self.original = Some(draft.clone());
        self.draft = Some(draft);
        self.checked = None;
        self.notice = None;
    }
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        l: Locale,
        doc: &RouteDocument,
        at: TrackPos,
    ) -> Option<Action> {
        let t = |a, b| tr(l, a, b);
        let idx = doc.index();
        let pending = self.pending();
        let mut action = None;
        if self.draft.is_none() {
            let draft = Draft::new(idx, at);
            self.original = Some(draft.clone());
            self.draft = Some(draft);
        }
        ui.horizontal_wrapped(|ui| {
            ui.heading(t("Next station announcements", "下一站廣播"));
            ui.separator();
            if ui
                .add_enabled(
                    !pending,
                    egui::Button::new(t("+ New announcement", "＋新增廣播")),
                )
                .clicked()
            {
                self.select(Draft::new(idx, at));
            }
            if ui.button(t("Reset draft", "重設草稿")).clicked() {
                self.draft = self.original.clone();
                self.notice = None;
            }
            for (redo, label) in [(false, t("Undo", "復原")), (true, t("Redo", "重做"))] {
                if ui.add_enabled(!pending, egui::Button::new(label)).clicked() {
                    action = Some(Action::History(redo));
                }
            }
            if pending {
                ui.colored_label(
                    Color32::GOLD,
                    t(
                        "Apply or reset the draft to switch announcements.",
                        "請先套用或重設草稿，再切換廣播。",
                    ),
                );
            }
        });
        let draft = self.draft.as_mut()?;
        ui.group(|ui| {
            draft.placement_ui(ui, l, idx, at);
            draft.sound_ui(ui, l, doc, &mut self.notice);
            if !draft.sound.trim().is_empty() {
                if self.checked.as_ref().is_none_or(|(s, _)| s != &draft.sound) {
                    self.checked =
                        Some((draft.sound.clone(), resolve_sound(doc, draft.sound.trim())));
                }
                if let Some((_, Some(path))) = &self.checked {
                    let label = egui::RichText::new(path.display().to_string()).monospace();
                    ui.add(egui::Label::new(label).truncate())
                        .on_hover_text(path.display().to_string());
                } else {
                    let missing = t(
                        "File missing from Railway/Sound. Check the sound pack.",
                        "在 Railway/Sound 找不到音檔，請檢查聲音套件。",
                    );
                    ui.colored_label(Color32::GOLD, missing);
                }
            }
            let dirty = self.original.as_ref() != Some(&*draft);
            if let Some(result) = draft.action_ui(ui, l, doc, dirty) {
                action = Some(result);
            }
        });
        if let Some((color, message)) = &self.notice {
            ui.colored_label(*color, message);
        }
        ui.separator();
        let mut selected = None;
        let can_switch = self.original.as_ref() == Some(&*draft);
        let announcements = idx.traffic.iter().filter(|d| d.is_announcement());
        ui.strong(local!(
            l,
            "Route announcements ({})",
            "沿線廣播（{}）",
            announcements.clone().count()
        ));
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .id_salt("announcements")
            .show(ui, |ui| {
                egui::Grid::new("announcement-rows")
                    .striped(true)
                    .spacing([18., 5.])
                    .show(ui, |ui| {
                        for label in [
                            t("Action", "操作"),
                            t("Trigger (m)", "播放里程 (m)"),
                            t("Next station", "下一站"),
                            t("Lead (m)", "提前距離 (m)"),
                            t("Sound", "廣播音檔"),
                            t("Speed (km/h)", "基準速度 (km/h)"),
                            t("Command", "指令"),
                            t("Source", "來源"),
                        ] {
                            ui.strong(label);
                        }
                        ui.end_row();
                        for d in announcements {
                            let editing = draft.node == Some(d.origin.node);
                            if ui
                                .add_enabled(
                                    can_switch,
                                    egui::Button::selectable(editing, t("Edit", "編輯")),
                                )
                                .clicked()
                            {
                                selected = Some(Draft::read(doc, d));
                            }
                            ui.monospace(format!("{:.3}", d.position.0));
                            if let Some(s) = idx.stations.iter().find(|s| s.track_pos >= d.position)
                            {
                                ui.label(&s.name);
                                ui.monospace(format!("{:.3}", s.track_pos.0 - d.position.0));
                            } else {
                                ui.label("—");
                                ui.label("—");
                            }
                            ui.monospace(d.values.first().map_or("—", String::as_str));
                            ui.monospace(
                                d.announcement_speed(doc)
                                    .map_or_else(|| "?".into(), |v| v.0.to_string()),
                            );
                            ui.label(if d.name == "track.announceall" {
                                "Track.AnnounceAll"
                            } else {
                                "Track.Announce"
                            });
                            if let Some(f) = doc.file(d.origin.span.file) {
                                ui.label(
                                    f.path().file_name().unwrap_or_default().to_string_lossy(),
                                )
                                .on_hover_text(f.path().display().to_string());
                            }
                            ui.end_row();
                        }
                    });
            });
        if let Some(d) = selected {
            self.select(d);
        }
        action
    }
}
impl EditorApp {
    pub(super) fn announcement_action(&mut self, action: Action) {
        let result = match action {
            Action::History(redo) => self.history_step(redo),
            Action::Locate(p) => {
                self.studio.table.floating = true;
                self.teleport(p, RailIndex(0))
            }
            Action::Change(ops) => self.try_apply(&ops).map(|()| {
                self.studio.table.announcements = Panel::default();
                self.studio.table.announcements.notice = Some((
                    Color32::LIGHT_GREEN,
                    tr(
                        self.locale,
                        "Applied. Review and save a route copy from File.",
                        "已套用。請從「檔案」檢視及儲存路線副本。",
                    )
                    .to_owned(),
                ));
            }),
        };
        if let Err(e) = result {
            self.studio.table.announcements.notice = Some((Color32::GOLD, format!("{e:#}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn next_station_sound_editor_preserves_neighboring_commands_and_history() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let route = temp.path().join("Railway/Route/demo.csv");
        let sound = temp.path().join("Railway/Sound/TML");
        std::fs::create_dir_all(route.parent().context("route dir")?)?;
        std::fs::create_dir_all(&sound)?;
        let src="With Track\r\n0,.Sta First;08.0000;08.0020;0;L;0;0;;20;100\r\n100,.Pitch 3\r\n;.Announce hidden.wav\r\n950,.Sta Last;08.0400;08.0440;0;R;0;0;;20;100\r\n1000,.Pitch 0\r\n";
        std::fs::write(&route, src)?;
        std::fs::write(sound.join("last.wav"), [])?;
        let mut h = crate::edits::History::new(RouteDocument::load(&route)?);
        let mut draft = Draft::new(h.doc.index(), TrackPos(120.));
        draft.sound = relative_sound(&h.doc, &sound.join("last.wav")).context("sound")?;
        assert_eq!(draft.sound, r"TML\last.wav");
        assert!(relative_sound(&h.doc, &route).is_none());
        assert!(resolve_sound(&h.doc, r"TML\LaSt.wav").is_some());
        assert!(resolve_sound(&h.doc, r"..\Route\demo.csv").is_none());
        let mut table = Table::default();
        table.refresh(&h.doc, &h.companions);
        let insert = draft.patches(&h.doc).map_err(anyhow::Error::msg)?;
        let mut next = h.doc.clone();
        next.batch(&insert)?;
        h.commit(next, None)?;
        assert!(!table.refresh(&h.doc, &h.companions));
        let cue = h
            .doc
            .index()
            .traffic
            .iter()
            .find(|d| d.is_announcement())
            .context("cue")?;
        assert_eq!(cue.position, TrackPos(650.));
        let id = cue.origin.node;
        let mut edited = Draft::read(&h.doc, cue);
        table.select_first_announcement(&h.doc);
        assert!(!table.pending_announcement());
        edited.speed = SpeedKph(65.);
        edited.before = Meters(100.);
        edited.sound = r"TML\last2.wav".into();
        table.announcements.draft = Some(edited.clone());
        assert!(table.pending_announcement());
        let mut next = h.doc.clone();
        next.batch(&edited.patches(&h.doc).map_err(anyhow::Error::msg)?)?;
        h.transaction(next, None, &[id])?;
        let cue = h
            .doc
            .index()
            .traffic
            .iter()
            .find(|d| d.is_announcement())
            .context("moved cue")?;
        assert_eq!(cue.position, TrackPos(850.));
        assert_eq!(cue.announcement_speed(&h.doc), Some(SpeedKph(65.)));
        let mut next = h.doc.clone();
        let node = cue.origin.node;
        next.batch(&[Patch::Delete(node)])?;
        h.transaction(next, None, &[node])?;
        assert!(h.doc.index().traffic.iter().all(|d| !d.is_announcement()));
        for _ in 0..3 {
            assert!(h.step(false, None)?.is_some());
        }
        assert_eq!(h.doc.render_root(), src);
        assert_eq!(std::fs::read_to_string(route)?, src);
        Ok(())
    }
}
