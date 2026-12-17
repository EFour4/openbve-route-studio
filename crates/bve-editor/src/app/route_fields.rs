//! Route command panel, sharing validation, preview and undo with MCP.
use super::commands::fields::{Spec, SPECS};
use super::*;
use serde_json::{json, Value};

#[derive(Default)]
pub(super) struct Panel {
    kind: usize,
    node: Option<u64>,
    source: String,
    indices: Vec<String>,
    args: Vec<String>,
    page: usize,
    rows: Vec<Value>,
    total: usize,
    pub(super) loaded: bool,
    remove: bool,
    status: String,
}

fn label(l: Locale, key: &str) -> &str {
    let (en, zh) = match key {
        "description" => ("Description", "說明"),
        "author" => ("Author ID", "作者編號"),
        "file" => ("Relative file path", "相對檔案路徑"),
        "folder" => ("Train folder", "列車資料夾"),
        "safety_mode" => ("Start mode (−1, 0, 1)", "啟動模式 (−1、0、1)"),
        "gauge_mm" => ("Gauge (mm)", "軌距 (毫米)"),
        "speed" => ("Speed (route units)", "速度 (路線單位)"),
        "gravity" => ("Gravity (m/s²)", "重力加速度 (米/秒²)"),
        "time" => ("Start time (HH.MMSS)", "開始時間 (HH.MMSS)"),
        "unit" => ("Speed unit", "速度單位"),
        "factor" => ("Conversion factor", "換算係數"),
        "height" => ("Elevation (route units)", "海拔 (路線單位)"),
        "temperature" => ("Temperature (°C)", "溫度 (°C)"),
        "pressure" => ("Pressure (kPa)", "氣壓 (kPa)"),
        "red" => ("Red (0–255)", "紅色 (0–255)"),
        "green" => ("Green (0–255)", "綠色 (0–255)"),
        "blue" => ("Blue (0–255)", "藍色 (0–255)"),
        "pitch" => ("Pitch (°)", "俯仰角 (°)"),
        "yaw" => ("Yaw (°)", "偏航角 (°)"),
        "xml" => ("XML path", "XML 路徑"),
        "camera" => ("Initial view (0–4)", "初始視角 (0–4)"),
        "length" => ("Block length (route units)", "區塊長度 (路線單位)"),
        "parser_x" => ("X parser (0–3)", "X 解析器 (0–3)"),
        "parser_obj" => ("OBJ parser (0–2)", "OBJ 解析器 (0–2)"),
        "metres" => ("Length factor (m)", "長度係數 (米)"),
        "kmh" => ("Speed factor (km/h)", "速度係數 (公里/小時)"),
        "visibility" => ("Visibility mode (0–3)", "顯示模式 (0–3)"),
        "mode" => ("Mode (0 or 1)", "模式 (0 或 1)"),
        "x" => ("East (X)", "東向分量 (X)"),
        "z" => ("North (Z)", "北向分量 (Z)"),
        "seconds" => ("Interval (s)", "班距 (秒)"),
        "sound" => ("Sound index", "聲音編號"),
        "destination" => ("Destination ID", "目的地編號"),
        "url" => ("Download URL", "下載網址"),
        "object" => ("Object path", "物件路徑"),
        "repetitions" => ("Repetitions", "重複次數"),
        "glow" => ("Glow object (optional)", "光暈物件 (選填)"),
        "structure" => ("Structure ID", "結構編號"),
        "index" => ("Index", "編號"),
        "rail_type" => ("Rail type ID", "軌道類型編號"),
        "additional_rails" => ("Additional rails", "附加軌道數目"),
        "timetable" => ("Timetable ID", "時間表編號"),
        "aspect" => ("Signal aspect", "信號顯示編號"),
        "extra" => ("Extra argument (clear to remove)", "多餘參數 (清空以移除)"),
        _ => return key,
    };
    tr(l, en, zh)
}

const PAGE: usize = 50;
impl Panel {
    fn request(&self, spec: &Spec, preview: bool) -> Value {
        let mut args = self.args.clone();
        while args.last().is_some_and(String::is_empty) {
            args.pop();
        }
        let mut request = match self.node {
            Some(id) if self.remove => json!({"action":"delete","node_id":id}),
            Some(id) => {
                json!({"action":"update","node_id":id,"indices":self.indices,"arguments":args})
            }
            None => {
                json!({"action":"insert","kind":spec.kind,"indices":self.indices,"arguments":args})
            }
        };

        request["dry_run"] = json!(preview);
        request
    }

    fn draft(&mut self, spec: &Spec, row: Option<&Value>) {
        let strings = |key: &str| {
            row.and_then(|r| r[key].as_array())
                .into_iter()
                .flatten()
                .map(|v| v.as_str().unwrap_or_default().to_owned())
                .collect::<Vec<_>>()
        };
        self.node = row.and_then(|r| r["node_id"].as_u64());
        self.source = row
            .and_then(|r| r["raw"].as_str())
            .unwrap_or_default()
            .to_owned();
        self.indices = strings("indices");
        self.indices.resize(spec.indices.len(), "0".into());
        self.args = strings("arguments");
        if self.args.len() < spec.args.len() {
            self.args.resize(spec.args.len(), String::new());
        }
        self.status.clear();
        self.remove = false;
    }
}

impl EditorApp {
    pub(super) fn route_fields_ui(&mut self, ui: &mut egui::Ui) {
        let mut p = std::mem::take(&mut self.route_fields);
        egui::ScrollArea::vertical()
            .id_salt("route-fields")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.route_field_form(ui, &mut p);
            });
        self.route_fields = p;
    }

    fn route_field_form(&mut self, ui: &mut egui::Ui, p: &mut Panel) {
        let l = self.locale;
        ui.set_min_width(ui.available_width());
        ui.label(tr(
            l,
            "Choose a declaration to edit or add one to the CSV header.",
            "選取現有指令，或在 CSV 檔案開頭加入指令。",
        ));
        let mut kind = p.kind;
        egui::ComboBox::from_id_salt("route-kind")
            .selected_text(SPECS[kind].kind)
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for (i, s) in SPECS.iter().enumerate() {
                    ui.selectable_value(&mut kind, i, s.kind);
                }
            });
        let spec = &SPECS[kind];
        if kind != p.kind || p.args.is_empty() {
            p.kind = kind;
            p.page = 0;
            p.loaded = false;
            p.draft(spec, None);
        }
        if !p.loaded {
            let query = json!({"kind":spec.kind,"offset":p.page*PAGE,"limit":PAGE});
            match self.route_field_operation("list_route_commands", &query) {
                Ok(rows) => {
                    p.total = rows["total"].as_u64().unwrap_or_default() as usize;
                    p.rows = rows["items"].as_array().cloned().unwrap_or_default();
                    if p.total > 0 && p.rows.is_empty() && p.page > 0 {
                        p.page -= 1;
                        ui.ctx().request_repaint();
                        return;
                    }
                }
                Err(e) => p.status = e.to_string(),
            }
            p.loaded = true;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(local!(l, "{} active", "現有 {} 項", p.total));
            if ui.button(tr(l, "Refresh", "重新整理")).clicked() {
                p.loaded = false;
                p.draft(spec, None);
            }
            if p.total > PAGE {
                if ui
                    .add_enabled(p.page > 0, egui::Button::new(tr(l, "Previous", "上一頁")))
                    .clicked()
                {
                    p.page -= 1;
                    p.loaded = false;
                }
                ui.label(format!("{}/{}", p.page + 1, p.total.div_ceil(PAGE)));
                if ui
                    .add_enabled(
                        (p.page + 1) * PAGE < p.total,
                        egui::Button::new(tr(l, "Next", "下一頁")),
                    )
                    .clicked()
                {
                    p.page += 1;
                    p.loaded = false;
                }
            }
        });
        let mut selected = None;
        egui::ScrollArea::vertical()
            .id_salt(("route-sources", kind, p.page))
            .max_height(170.)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (i, row) in p.rows.iter().enumerate() {
                    let raw = row["raw"].as_str().unwrap_or_default();
                    let source = format!(
                        "{}:{}",
                        row["file"].as_str().unwrap_or_default(),
                        row["line"]
                    );
                    let button = egui::Button::selectable(
                        p.node == row["node_id"].as_u64(),
                        format!("{}  {}", row["line"], raw.trim()),
                    )
                    .truncate();
                    if ui
                        .add_enabled(row["computed"] != true, button)
                        .on_hover_text(format!("{source}\n{raw}"))
                        .on_disabled_hover_text(tr(
                            l,
                            "Computed declaration. Edit in source.",
                            "運算式指令，請直接編輯原始檔。",
                        ))
                        .clicked()
                    {
                        selected = Some(i);
                    }
                }
            });
        if let Some(i) = selected {
            let row = p.rows[i].clone();
            p.draft(spec, Some(&row));
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(p.node.is_none(), tr(l, "New declaration", "新增指令"))
                .clicked()
            {
                p.draft(spec, None);
            }
            if let Some(node) = p.node {
                ui.label(local!(l, "Editing #{}", "編輯 #{}", node));
                ui.checkbox(&mut p.remove, tr(l, "Delete", "刪除"));
            }
        });
        if p.node.is_some() {
            ui.monospace(&p.source);
        }
        if !p.remove {
            for (key, v) in spec.indices.iter().zip(&mut p.indices) {
                ui.label(label(l, key));
                ui.text_edit_singleline(v);
            }
            for (i, v) in p.args.iter_mut().enumerate() {
                let key = spec
                    .args
                    .get(if spec.repeated { 0 } else { i })
                    .copied()
                    .unwrap_or("extra");
                if spec.repeated {
                    ui.label(format!("{} {}", label(l, key), i + 1));
                } else {
                    ui.label(label(l, key));
                }
                ui.text_edit_singleline(v);
            }
            if spec.repeated {
                ui.horizontal_wrapped(|ui| {
                    if ui.button(tr(l, "Add value", "新增數值")).clicked() {
                        p.args.push(String::new());
                    }
                    if ui
                        .add_enabled(
                            p.args.len() > 1,
                            egui::Button::new(tr(l, "Remove last", "移除最後一項")),
                        )
                        .clicked()
                    {
                        p.args.pop();
                    }
                });
            }
        }
        if spec.kind == "Options.UnitOfLength" {
            ui.colored_label(
                egui::Color32::YELLOW,
                tr(
                    l,
                    "This rescales the entire route, including station positions.",
                    "這會改變整條路線的比例，包括車站位置。",
                ),
            );
        }
        ui.horizontal_wrapped(|ui| {
            let preview = ui.button(tr(l, "Preview changes", "預覽更改")).clicked();
            let apply = ui
                .button(tr(l, "Apply to route", "套用至路線"))
                .on_hover_text(tr(
                    l,
                    "Undo with Ctrl+Z. Save separately.",
                    "可用 Ctrl+Z 復原。請另行儲存路線。",
                ))
                .clicked();
            if preview || apply {
                if let Some(id) = p.node {
                    let source = self.route.as_ref().and_then(|r| {
                        r.history
                            .doc
                            .files()
                            .find_map(|f| f.expr(bve_core::CstNodeId(id)))
                    });
                    if source.is_none_or(|s| s.raw() != p.source) {
                        p.status = tr(
                            l,
                            "Source changed. Refresh before editing.",
                            "原始指令已變更，請重新整理。",
                        )
                        .to_owned();
                        return;
                    }
                }
                let request = p.request(spec, preview);
                match self.route_field_operation("edit_route_command", &request) {
                    Ok(v) if preview => {
                        p.status = v["diff"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|v| v.as_str())
                            .collect::<Vec<_>>()
                            .join("\n")
                    }
                    Ok(_) => {
                        p.loaded = false;
                        p.draft(spec, None);
                        p.status = tr(l, "Applied. Ctrl+Z to undo.", "已套用。按 Ctrl+Z 復原。")
                            .to_owned();
                    }
                    Err(e) => p.status = e.to_string(),
                }
            }
        });
        ui.label(&p.status);
    }
}
