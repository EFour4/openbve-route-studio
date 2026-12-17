//! Convert an on-disk legacy route without modifying the active document.
use super::*;
use serde_json::Value;

pub(super) struct Converter {
    source: PathBuf,
    report: Result<Value>,
}

fn pick_source() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("BVE RW", &["rw"])
        .pick_file()
}

impl Converter {
    fn preview(source: PathBuf) -> Self {
        let report = legacy::convert(&source, None);
        Self { source, report }
    }

    fn show(&mut self, ui: &mut egui::Ui, l: Locale) -> bool {
        let t = |en, zh| tr(l, en, zh);
        let mut close = false;
        ui.horizontal(|ui| {
            ui.heading(t("BVE route converter", "舊版路線轉換"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = ui.button(t("Close", "關閉")).clicked();
            });
        });
        ui.separator();
        ui.strong(t(
            "1   Review the RW file on disk",
            "1   檢視磁碟上的 RW 檔案",
        ));
        ui.label(t(
            "Unsaved changes are excluded. The original stays untouched.",
            "不包括未儲存的修改。原檔保持不變。",
        ));
        ui.horizontal_wrapped(|ui| {
            if ui.button(t("Choose RW…", "選取 RW…")).clicked() {
                if let Some(source) = pick_source() {
                    *self = Self::preview(source);
                }
            }
            if ui.button(t("Refresh preview", "重新預覽")).clicked() {
                *self = Self::preview(self.source.clone());
            }
        });
        ui.label(self.source.display().to_string());
        let report = match &self.report {
            Ok(value) => value,
            Err(e) => {
                ui.colored_label(egui::Color32::GOLD, format!("{e:#}"));
                return close;
            }
        };
        ui.separator();
        ui.strong(t(
            "2   Export an openBVE CSV copy",
            "2   匯出 openBVE CSV 副本",
        ));
        ui.label(format!(
            "{} → {}   ·   {:.3} km",
            report["source_encoding"].as_str().unwrap_or_default(),
            report["output_encoding"].as_str().unwrap_or_default(),
            report["length_m"].as_f64().unwrap_or_default() / 1000.
        ));
        ui.label(local!(
            l,
            "{} stations · {} commands · {} assets",
            "{} 個車站 · {} 項指令 · {} 個物件檔",
            report["stations"],
            report["commands"],
            report["assets"]
        ));
        ui.label(t("Keep the same Railway/Object and Railway/Sound layout. Only the route text is converted.","只轉換路線文字。請保留相同的 Railway/Object 及 Railway/Sound 目錄結構。"));
        if let Some(out) = report["path"].as_str() {
            ui.colored_label(
                egui::Color32::LIGHT_GREEN,
                t("Saved CSV copy", "已儲存 CSV 副本"),
            );
            ui.label(out);
        }
        let save = ui.button(t("Save new CSV…", "另存新 CSV…")).clicked();
        ui.separator();
        ui.label(local!(
            l,
            "{} warnings · {} missing assets",
            "{} 項警告 · 缺少 {} 個物件檔",
            report["warning_count"],
            report["missing_assets"]
        ));
        ui.collapsing(t("Conversion details", "轉換詳情"), |ui| {
            for msg in report["warnings"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                ui.label(msg);
            }
        });
        ui.heading(t("CSV preview", "CSV 預覽"));
        ui.monospace(report["preview"].as_str().unwrap_or_default());
        if save {
            let name = self.source.with_extension("csv");
            if let Some(dest) = rfd::FileDialog::new()
                .add_filter("openBVE CSV", &["csv"])
                .set_file_name(name.file_name().unwrap_or_default().to_string_lossy())
                .save_file()
            {
                self.report = legacy::convert(&self.source, Some(&dest));
            }
        }
        close
    }
}

impl EditorApp {
    pub(super) fn open_converter(&mut self) {
        let current = self
            .route_path
            .clone()
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("rw")));
        if let Some(source) = current.or_else(pick_source) {
            self.studio.settings = false;
            self.companion.open = false;
            self.studio.converter = Some(Converter::preview(source));
        }
    }

    pub(super) fn right_dock(&mut self, ui: &mut egui::Ui, inspector: bool) {
        if self.studio.settings {
            let docked = self.studio.prefs.dock_preferences;
            self.preferences(ui);
            if docked {
                return;
            }
        }
        if self.companion.open {
            self.companion.show(ui, self.locale);
        } else if let Some(converter) = &mut self.studio.converter {
            let mut close = false;
            egui::Panel::right("legacy-converter")
                .resizable(true)
                .default_size(400.)
                .size_range(300.0..=560.0)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            close = converter.show(ui, self.locale);
                        });
                });
            if close {
                self.studio.converter = None;
            }
        } else if let Some(mut track) = self.command_tab.filter(|_| self.route.is_some()) {
            let l = self.locale;
            let mut open = true;
            egui::Panel::right("command-editor")
                .resizable(true)
                .default_size(430.)
                .size_range(330.0..=640.0)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.selectable_value(&mut track, true, tr(l, "Track commands", "軌道指令"));
                        ui.selectable_value(&mut track, false, tr(l, "Route commands", "路線指令"));
                        if ui.button(tr(l, "Close", "關閉")).clicked() {
                            open = false;
                        }
                    });
                    ui.separator();
                    if track {
                        self.track_commands(ui);
                    } else {
                        self.route_fields_ui(ui);
                    }
                });
            self.command_tab = open.then_some(track);
        } else if inspector {
            self.draw_inspector(ui);
        }
    }
}
