//! Route-native Track arguments, backed by the same transactions as MCP.
use super::*;
use bve_core::{parse_invocation, CstNodeId};
use commands::route::{rows, specs, Row};
use serde_json::{json, Value};

#[derive(Default)]
pub(super) struct Panel {
    kind: &'static str,
    names: &'static str,
    at: f64,
    original: Option<(CstNodeId, String, f64)>,
    fields: Vec<String>,
    saved: Vec<String>,
    message: String,
    error: bool,
    deleting: bool,
}

fn value(field: &str, text: &str) -> Result<Value> {
    let s = text.trim();
    if s.is_empty() {
        return Ok(Value::Null);
    }
    Ok(match field {
        "aspects" | "types" => json!(s
            .split([';', ','])
            .map(|v| v.trim().parse::<u32>())
            .collect::<std::result::Result<Vec<_>, _>>()?),
        "name" | "arrival" | "departure" | "arrival_sound" | "departure_sound" | "sound"
        | "time" | "marker_file" | "station_xml" | "text" | "switch_name" | "track_name"
        | "track2_name" => json!(s),
        "spring_return" => json!(s.to_ascii_lowercase().parse::<bool>()?),
        "doors" | "system" | "rail2" | "direction" | "current" | "supply" | "color"
            if s.parse::<i32>().is_err() =>
        {
            json!(s)
        }
        _ => {
            let n = s.parse::<f64>()?;
            anyhow::ensure!(n.is_finite(), "invalid number");
            json!(n)
        }
    })
}

fn label(name: &str, l: Locale) -> String {
    if l == Locale::En {
        let mut s = name.replace('_', " ");
        if let Some(first) = s.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        return s;
    }
    match name {
        "rail" => "軌道編號",
        "rail2" => "第二軌道",
        "rail_type" => "軌道類型",
        "radius" => "半徑",
        "cant" => "超高 (mm)",
        "height" => "高度",
        "structure" => "物件編號",
        "pitch" => "俯仰角／坡度",
        "yaw" => "偏航角",
        "roll" => "滾轉角",
        "direction" => "方向",
        "speed" => "速度",
        "aspects" => "燈號列表",
        "beacon_type" => "應答器類型",
        "section" => "閉塞區間",
        "payload" => "附加資料",
        "signal" => "信號機",
        "aspect_code" => "燈號代碼",
        "unused" => "保留欄位",
        "additional_rails" => "額外軌道數",
        "location" => "位置",
        "interval" => "間距",
        "roof" => "上蓋",
        "post" => "標誌方向",
        "course" => "路徑",
        "backward" => "後方距離",
        "forward" => "前方距離",
        "cars" => "車廂數",
        "name" => "車站名稱",
        "arrival" => "到達時間",
        "departure" => "開出時間",
        "pass_alarm" => "通過警報",
        "doors" => "車門方向",
        "forced_red" => "強制紅燈",
        "system" => "保安系統",
        "arrival_sound" => "到站音效",
        "duration" => "停站時間 (s)",
        "passengers" => "載客率 (%)",
        "departure_sound" => "離站音效",
        "timetable" => "時間表",
        "reopen_door" => "重開車門機率",
        "reopen_limit" => "重開次數上限",
        "interference" => "車門受阻時間",
        "max_interference" => "最大阻礙比例",
        "accuracy" => "軌道精度",
        "ratio" => "轉向比率",
        "adhesion" => "黏着率 (%)",
        "brightness" => "亮度",
        "start" => "開始距離",
        "end" => "結束距離",
        "red" => "紅",
        "green" => "綠",
        "blue" => "藍",
        "type" => "類型",
        "next_destination" => "下一目的地",
        "previous_destination" => "上一目的地",
        "trigger_once" => "只觸發一次",
        "station_xml" => "車站 XML",
        "marker_file" => "標記檔案",
        "distance" => "距離",
        "text" => "文字",
        "color" => "顏色",
        "background" => "背景編號",
        "sound" => "音效檔案",
        "time" => "時間",
        "intensity" => "強度",
        "light_set" => "光照設定編號",
        "theta" => "仰角",
        "phi" => "方位角",
        "pattern" => "樣式編號",
        "spacing" => "放置間距",
        "span" => "區段長度",
        "types" => "物件編號列表",
        "initial_setting" => "初始軌道",
        "spring_return" => "彈簧回位",
        "switch_name" => "道岔名稱",
        "track_name" => "軌道名稱",
        "track2_name" => "第二軌道名稱",
        "affects_ai" => "影響 AI 列車",
        "supply" => "供電方式",
        "current" => "電流類型",
        "voltage" => "電壓 (V)",
        "amps" => "電流 (A)",
        "contact_height" => "接觸高度",
        "sound_index" => "音效編號",
        "x" => "橫向 X",
        "y" => "垂直 Y",
        _ => name,
    }
    .into()
}

fn hint(field: &str, l: Locale) -> &'static str {
    match field {
        "aspects" => "0;2;4",
        "types" => "1;2;3",
        "time" => "10:30:00",
        "supply" => "OHLE / ThirdRail / FourthRail",
        "current" => "AC / DC",
        "spring_return" => "true / false",
        "color" => "1–8",
        "brightness" | "red" | "green" | "blue" => "0–255",
        "accuracy" => "0–4",
        "trigger_once" | "affects_ai" => "0 / 1",
        "station_xml" => "station.xml",
        "sound" => "folder\\sound.wav",
        "marker_file" => "marker.png",
        _ => tr(l, "Default", "預設"),
    }
}

impl Panel {
    fn begin(&mut self, kind: &'static str, names: &'static str, at: f64) {
        *self = Self {
            kind,
            names,
            at,
            fields: vec![String::new(); names.split_whitespace().count()],
            ..Default::default()
        };
    }

    fn select(&mut self, r: &Row<'_>) {
        let Some(call) = parse_invocation(r.raw) else {
            return;
        };
        self.begin(self.kind, self.names, r.pos.0);
        self.original = Some((r.node, r.raw.to_owned(), r.pos.0));
        for (i, field) in self.names.split_whitespace().enumerate() {
            self.fields[i] = if matches!(field, "aspects" | "types") {
                (i..call.args.len())
                    .filter_map(|j| call.arg(r.raw, j))
                    .collect::<Vec<_>>()
                    .join(";")
            } else {
                call.arg(r.raw, i).unwrap_or_default().to_owned()
            };
        }
        self.saved = self.fields.clone();
    }

    fn request(&self, doc: &RouteDocument, action: &str, dry: bool) -> Result<Value> {
        let mut req = json!({"action":action,"dry_run":dry});
        if let Some((node, raw, pos)) = &self.original {
            let current = doc
                .index()
                .track_nodes()
                .find(|(_, o)| o.node == *node)
                .and_then(|(p, o)| doc.file(o.span.file)?.expr(*node).map(|e| (p.0, e.raw())));
            anyhow::ensure!(
                current == Some((*pos, raw.as_str())),
                "Source changed. Select it again. / 原始指令已改動，請重新選取。"
            );
            req["node_id"] = json!(node.0);
        } else {
            req["kind"] = json!(self.kind);
        }
        if action == "delete" {
            return Ok(req);
        }
        req["track_pos"] = json!(self.at);
        let mut fields = json!({});
        for (i, name) in self.names.split_whitespace().enumerate() {
            if self.saved.get(i) == Some(&self.fields[i])
                || (self.original.is_none() && self.fields[i].trim().is_empty())
            {
                continue;
            }
            // Numbered keys use native file units, including non-metre routes.
            let key = if matches!(name, "aspects" | "types") {
                name.to_owned()
            } else {
                i.to_string()
            };
            fields[key] = value(name, &self.fields[i])
                .with_context(|| format!("Track.{} · {name}", self.kind))?;
        }
        req["fields"] = fields;
        Ok(req)
    }

    fn show(
        &mut self,
        ui: &mut egui::Ui,
        doc: &RouteDocument,
        l: Locale,
        at: f64,
    ) -> Option<(&'static str, bool)> {
        if self.kind.is_empty() {
            self.begin("Fog", "start end red green blue", at);
        }
        ui.label(tr(
            l,
            "Choose a command, then select a source line or add one at the camera.",
            "選擇指令後，可修改現有指令或在鏡頭位置新增。",
        ));
        let mut command = None;
        egui::ComboBox::from_id_salt("track-kind")
            .selected_text(format!("Track.{}", self.kind))
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                let mut kinds = specs().collect::<Vec<_>>();
                kinds.sort_unstable();
                for (kind, names) in kinds {
                    if ui
                        .selectable_label(self.kind == kind, format!("Track.{kind}"))
                        .clicked()
                    {
                        command = Some((kind, names));
                    }
                }
            });
        if let Some((kind, names)) = command {
            self.begin(kind, names, at);
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(tr(l, "New at camera", "在鏡頭位置新增"))
                .clicked()
            {
                self.begin(self.kind, self.names, at);
            }
            egui::ComboBox::from_id_salt("track-source")
                .selected_text(tr(l, "Edit existing…", "編輯現有指令…"))
                .width(145.)
                .show_ui(ui, |ui| {
                    let list = rows(doc, self.kind);
                    if list.is_empty() {
                        ui.label(tr(l, "No matches", "沒有相符的指令"));
                    }
                    ui.set_min_width(260.);
                    egui::ScrollArea::vertical().max_height(255.).show_rows(
                        ui,
                        ui.spacing().interact_size.y,
                        list.len(),
                        |ui, range| {
                            for r in &list[range] {
                                let selected = self
                                    .original
                                    .as_ref()
                                    .is_some_and(|(id, _, _)| *id == r.node);
                                let line =
                                    format!("{:.1} m  ·  #{}  {}", r.pos.0, r.line, r.raw.trim());
                                if ui
                                    .add(egui::Button::selectable(selected, line).truncate())
                                    .on_hover_text(format!(
                                        "{}:{}\n{}",
                                        r.file.display(),
                                        r.line,
                                        r.raw
                                    ))
                                    .clicked()
                                {
                                    self.select(r);
                                    ui.close();
                                }
                            }
                        },
                    );
                });
        });
        if let Some((_, raw, _)) = &self.original {
            ui.monospace(raw);
        }
        ui.separator();
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(tr(l, "Mileage", "里程"));
            changed |= ui
                .add(egui::DragValue::new(&mut self.at).speed(0.5).suffix(" m"))
                .changed();
            if ui.button(tr(l, "Use camera", "使用鏡頭位置")).clicked() {
                self.at = at;
                changed = true;
            }
        });
        if doc.is_rw() && self.kind == "Form" {
            ui.label(tr(
                l,
                "RW platform side −9 left, 9 right, 9X for rail 9.",
                "RW 月台側別 −9 左側、9 右側、9X 表示第 9 軌道。",
            ));
        }
        if doc.is_rw() && self.kind == "Height" {
            ui.label(tr(
                l,
                "RW height is measured from the ballast bed.",
                "RW 高度以道碴面為基準。",
            ));
        }
        if !self.fields.is_empty() {
            ui.weak(tr(
                l,
                "Use native route units. Leave optional fields empty for defaults.",
                "請使用路線原有單位，選填欄位留空即使用預設值。",
            ));
        }
        let width = ui.available_width();
        for (i, field) in self.names.split_whitespace().enumerate() {
            let title = if self.kind == "Pitch" {
                tr(l, "Gradient (‰)", "坡度 (‰)").to_owned()
            } else {
                label(field, l)
            };
            ui.horizontal(|ui| {
                ui.add_sized(
                    [width * 0.45, 25.],
                    egui::Label::new(title).halign(egui::Align::LEFT).wrap(),
                )
                .on_hover_text(field);
                changed |= ui
                    .add(
                        egui::TextEdit::singleline(&mut self.fields[i])
                            .hint_text(hint(field, l))
                            .desired_width(ui.available_width()),
                    )
                    .changed();
            });
        }
        if changed {
            self.deleting = false;
            self.message.clear();
        }
        ui.separator();
        let mut result = None;
        let existing = self.original.is_some();
        let action = if existing { "update" } else { "insert" };
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr(l, "Review changes", "預覽變更")).clicked() {
                result = Some((action, true));
            }
            let apply = if existing {
                tr(l, "Apply edit", "套用修改")
            } else {
                tr(l, "Insert", "新增指令")
            };
            if ui
                .button(apply)
                .on_hover_text(tr(
                    l,
                    "One undo step. Save separately.",
                    "可按 Ctrl+Z 復原，請另行儲存。",
                ))
                .clicked()
            {
                result = Some((action, false));
            }
            if existing && ui.button(tr(l, "Duplicate", "複製指令")).clicked() {
                result = Some(("duplicate", false));
            }
            if existing && !self.deleting && ui.button(tr(l, "Delete…", "刪除…")).clicked() {
                self.deleting = true;
            }
        });
        if self.deleting {
            ui.horizontal_wrapped(|ui| {
                if ui.button(tr(l, "Confirm deletion", "確認刪除")).clicked() {
                    result = Some(("delete", false));
                }
                if ui.button(tr(l, "Cancel", "取消")).clicked() {
                    self.deleting = false;
                }
            });
        }
        if !self.message.is_empty() {
            if self.error {
                ui.colored_label(egui::Color32::LIGHT_RED, &self.message);
            } else {
                ui.monospace(&self.message);
            }
        }
        ui.weak(tr(
            l,
            "Source edits are undoable. Check simulator-only effects in openBVE.",
            "可復原原始指令的修改。部分效果只會在 openBVE 顯示。",
        ));
        result
    }
}

impl EditorApp {
    pub(super) fn track_commands(&mut self, ui: &mut egui::Ui) {
        let Some(route) = self.route.as_ref() else {
            return;
        };
        let l = self.locale;
        let panel = &mut self.track_editor;
        let at = self.track_pos;
        let doc = &route.history.doc;
        let Some((action, dry)) = egui::ScrollArea::vertical()
            .id_salt("track-cmd-fields")
            .auto_shrink([false, false])
            .show(ui, |ui| panel.show(ui, doc, l, at))
            .inner
        else {
            return;
        };
        let request = panel.request(doc, action, dry);
        let result = request.and_then(|args| self.route_operation("edit_track_command", &args));
        let panel = &mut self.track_editor;
        panel.error = result.is_err();
        panel.message = match result {
            Err(e) => format!("{e:#}"),
            Ok(v) if v["changed"] != true => tr(l, "No changes", "沒有變更").into(),
            Ok(v) if dry => v["diff"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n"),
            Ok(v) => {
                if let Some(route) = self.route.as_ref() {
                    if let Some(row) = rows(&route.history.doc, panel.kind)
                        .iter()
                        .find(|r| Some(r.node.0) == v["node_id"].as_u64())
                    {
                        panel.select(row);
                    } else {
                        panel.begin(panel.kind, panel.names, at);
                    }
                }
                tr(l, "Applied · Ctrl+Z to undo", "已套用 · 按 Ctrl+Z 復原").into()
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edits::History;
    use commands::route::track_change;

    // One native expression per implemented case in 1.14.1.4's
    // Route.CsvRw/Namespaces/Track/Track.cs, including aliases.
    const DISPATCH: &str = "RailStart 6;4;0;0;50
Rail 5;4;0;0;10
RailEnd 5;4;0
RailType 5;0
Accuracy 1.5
Pitch 5.5
Curve 300;105
Turn 0.02
Adhesion 90
Brightness 190
Fog 200;500;10;20;30
Section 0;2;4
SectionS 0;2;4
SectionP 0;2;4
SigF 0;0;2;0;1;2;3
Signal -2;0;2;1;1;2;3
Sig -2;0;2;1;1;2;3
Relay 3;1;2;3;4
Destination 0;-1;2;1;0;2;3;4;5;6
Beacon 50;-1;0;123;1;2;3;4;5
Transponder 1;0;1;2;3;4;5;6
Tr 1;0;1;2;3;4;5;6
ATSSn
ATSP
Pattern 1;40
PLimit 80
Limit 50;1;0
Stop 1;5;5;9
StopPos 1;5;5;9
Sta Station;10.3000;10.3100;0;1;0;0;a.wav;30;100;b.wav;0;30;2;3;4
Station Station;10.3000;10.3100;0;0;b.wav
StationXML station.xml
Buffer
Form 0;5;0;1
Pole 0;0;1;50;1
PoleEnd 0
Wall 0;1;0
WallEnd 0
Dike 0;1;0
DikeEnd 0
Marker station.png;100
TextMarker Slow;30;orange
Height 3
Ground 0
Crack 0;5;1
FreeObj 0;7;2;3;4;5;6
Back 1
Background 2
Announce a.wav;30
AnnounceAll a.wav;30
RailAnnounce 0;a.wav;30
RailAnnounceAll 0;a.wav;30
Doppler a.wav;1;2
DopplerAll a.wav;1;2
MicSound 1;2;3;4
PreTrain 10.3000
PointOfInterest 0;1;2;3;4;5;Name
POI 0;1;2;3;4;5;Name
HornBlow 1;-1;0;1;2;3;4;5
Rain 5;0
Snow 5;0
DynamicLight 1
DirectionalLight 255;100;100
AmbientLight 255;100;100
LightDirection 50;60
PatternObj 0;5;6;25;3;0;1;2;3
PatternEnd 0
Switch 0;5;0;true;S1;Main;Branch
SwitchT 0;5;5;false;S1;Main;Branch
PlayerPath 0;5;S1
RailLimit 0;50;1;0
RailBuffer 5;1
RailAccuracy 5;1
RailAdhesion 5;80
PowerSupply 0;OHLE;AC;25000;500;5.5
PowerSupplyEnd 0;OHLE
RailSound 1";

    #[test]
    fn every_11414_track_form_round_trips_through_the_shared_editor() -> Result<()> {
        let mut names = std::collections::HashSet::new();
        for sample in DISPATCH.lines() {
            let (kind, args) = sample.split_once(' ').unwrap_or((sample, ""));
            assert!(names.insert(kind));
            let (kind, fields) = specs()
                .find(|(k, _)| *k == kind)
                .with_context(|| format!("missing {sample}"))?;
            let mut panel = Panel::default();
            panel.begin(kind, fields, 25.);
            let mut values = args.split(';');
            for (i, f) in fields.split_whitespace().enumerate() {
                panel.fields[i] = if matches!(f, "aspects" | "types") {
                    values.by_ref().collect::<Vec<_>>().join(";")
                } else {
                    values.next().context("missing fixture argument")?.into()
                };
            }
            assert!(args.is_empty() || values.next().is_none(), "{sample}");
            let mut doc = RouteDocument::from_text(
                "test.csv",
                "With Track\n0, .RailStart 5;4;0;0, .Curve 0\n75, .Pitch 0, ; unchanged\n",
            )?;
            let req = panel.request(&doc, "insert", false)?;
            track_change(&mut doc, &req, 75.).with_context(|| format!("inserting {sample}"))?;
            let line = format!("25, Track.{sample}\n");
            assert!(
                doc.render_root().contains(&line),
                "{} expected {line}",
                doc.render_root()
            );
            let mut doc = RouteDocument::from_text("test.csv", &doc.render_root())?;
            let list = rows(&doc, kind);
            let row = list
                .iter()
                .find(|r| r.pos == TrackPos(25.))
                .context("no source")?;
            panel.select(row);
            assert_eq!(panel.fields, panel.saved);
            panel.at = 30.;
            let req = panel.request(&doc, "update", false)?;
            track_change(&mut doc, &req, 75.)?;
            assert!(doc.render_root().contains(&format!("30, Track.{sample}\n")));
            assert!(doc.render_root().contains("75, .Pitch 0, ; unchanged"));
        }
        assert_eq!(names.len(), 77);
        assert_eq!(specs().count(), names.len());
        Ok(())
    }

    #[test]
    fn rw_track_field_update_is_lossless_and_reversible() -> Result<()> {
        let original =
            "[Railway]\r\n0\t@Pitch(0)\r\n25\t@Fog(2, 10, 0, 10, 20)\r\n50\t@Buffer()\r\n";
        let doc = RouteDocument::from_text("a.rw", original)?;
        let mut h = History::new(doc);
        let mut d = h.doc.clone();
        let mut panel = Panel::default();
        panel.begin("Fog", "start end red green blue", 0.);
        panel.select(rows(&d, "Fog").first().context("RW fog")?);
        panel.fields[2] = "135".into();
        let req = panel.request(&d, "update", false)?;
        track_change(&mut d, &req, 50.)?;
        assert!(panel.request(&d, "update", false).is_err());
        assert_eq!(d.render_root(), original.replace("10, 0,", "10, 135,"));
        h.transaction(d, None, &[])?;
        h.step(false, None)?;
        assert_eq!(h.doc.render_root(), original);
        Ok(())
    }
}

#[test]
fn preview_uses_track_light_and_fog_in_mileage_order() -> Result<()> {
    let d=RouteDocument::from_text("sky.csv","With Track\n0,.AmbientLight 2;3;4\n10,.Fog 10;500;11;22;33,.DirectionalLight 1;2;3\n15,.LightDirection 90;0\n20,.Fog 0;0\n")?;
    let env = &d.index().environment;
    let (a, b, sun, fog) = env.at(TrackPos(15.));
    assert_eq!(a, [2, 3, 4]);
    assert_eq!(b, [1, 2, 3]);
    assert!((sun.y - 1.).abs() < 1e-8);
    assert_eq!(fog.range, [10., 500.]);
    assert_eq!(fog.color, [11, 22, 33]);
    assert_eq!(env.at(TrackPos(20.)).3.range, [0.; 2]);
    Ok(())
}
