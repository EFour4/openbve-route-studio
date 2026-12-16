//! Bit 31 is data, including when the route spells the payload as a negative integer.
use crate::locale::Locale;
use anyhow::{ensure, Result};
use bve_core::BeaconPayload;
use eframe::egui;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    name: String,
    lsb: u8,
    msb: u8,
    #[serde(default = "one")]
    scale: f64,
    #[serde(default)]
    offset: f64,
    #[serde(default)]
    labels: BTreeMap<u32, String>,
}
fn one() -> f64 {
    1.
}
impl Field {
    fn max(&self) -> u32 {
        u32::MAX >> (31 - (self.msb - self.lsb))
    }
    fn raw(&self, p: BeaconPayload) -> u32 {
        (p.0 as u32 >> self.lsb) & self.max()
    }
    fn value(&self, p: BeaconPayload) -> f64 {
        f64::from(self.raw(p)) * self.scale + self.offset
    }
    fn pack(&self, p: &mut BeaconPayload, value: f64) {
        let raw = ((value - self.offset) / self.scale)
            .round()
            .clamp(0., f64::from(self.max())) as u32;
        p.0 = ((p.0 as u32 & !(self.max() << self.lsb)) | (raw << self.lsb)) as i32;
    }
}

fn fields(json: &str) -> Result<Vec<Field>> {
    let list: Vec<Field> = serde_json::from_str(json)?;
    let mut used = 0;
    for f in &list {
        ensure!(
            f.lsb <= f.msb
                && f.msb < 32
                && f.scale != 0.
                && f.scale.is_finite()
                && f.offset.is_finite()
                && (f.offset + f.scale * f64::from(f.max())).is_finite(),
            "Invalid range or scale / 位元範圍或比例無效"
        );
        let mask = f.max() << f.lsb;
        ensure!(
            used & mask == 0 && f.labels.keys().all(|k| *k <= f.max()),
            "Overlap or invalid label / 位元重疊或標籤無效"
        );
        used |= mask;
    }
    Ok(list)
}

pub(crate) fn transform(input: &serde_json::Value) -> Result<serde_json::Value> {
    use serde_json::json;
    let value = input
        .get("payload")
        .map(|v| {
            v.as_i64()
                .ok_or_else(|| anyhow::anyhow!("integer payload required"))
        })
        .transpose()?
        .unwrap_or_default();
    ensure!(
        (i64::from(i32::MIN)..=i64::from(u32::MAX)).contains(&value),
        "32-bit payload required"
    );
    let mut payload = BeaconPayload(value as i32);
    let schema = fields(
        &input
            .get("schema")
            .cloned()
            .unwrap_or(json!([]))
            .to_string(),
    )?;
    let mut values = input
        .get("values")
        .map(|v| {
            v.as_object()
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("values must be an object"))
        })
        .transpose()?
        .unwrap_or_default();
    let mut decoded = serde_json::Map::new();
    for field in schema {
        ensure!(!field.name.trim().is_empty(), "field name required");
        if let Some(new) = values.remove(&field.name) {
            let number = new
                .as_f64()
                .ok_or_else(|| anyhow::anyhow!("expected numeric field"))?;
            let raw = (number - field.offset) / field.scale;
            // Refuse a request that would silently round to a different setting.
            let tolerance = 8. * f64::EPSILON * raw.abs().max(1.);
            ensure!(
                (0.0..=f64::from(field.max())).contains(&raw.round())
                    && (raw.round() - raw).abs() <= tolerance,
                "field out of range or off step"
            );
            field.pack(&mut payload, number);
        }
        let raw = field.raw(payload);
        ensure!(
            decoded
                .insert(
                    field.name.clone(),
                    json!({"raw":raw,"value":field.value(payload),"label":field.labels.get(&raw)})
                )
                .is_none(),
            "duplicate field name"
        );
    }
    ensure!(values.is_empty(), "unknown field");
    Ok(
        json!({"payload":payload.0,"unsigned":payload.0 as u32,"hex":format!("0x{:08X}",payload.0),"fields":decoded}),
    )
}

pub struct Decoder {
    pub json: String,
    hex: String,
}
impl Default for Decoder {
    fn default() -> Self {
        Self {
            hex: String::new(),
            json: r#"[
  {"name":"Speed / 速度","lsb":0,"msb":7,"scale":0.5},
  {"name":"Distance / 距離","lsb":8,"msb":23,"offset":-100},
  {"name":"PSD / 月台幕門","lsb":31,"msb":31,"labels":{"0":"Off / 關","1":"On / 開"}}
]"#
            .into(),
        }
    }
}
fn toggle(p: &mut BeaconPayload, bit: u32) {
    p.0 ^= 1i32 << bit;
}
impl Decoder {
    /// Returns true on commit. Drag changes are kept in the shared inspector draft.
    pub fn show(&mut self, ui: &mut egui::Ui, p: &mut BeaconPayload) -> bool {
        let l = Locale::current(ui);
        let mut commit = false;
        ui.strong(l.tr("Beacon payload decoder"));
        ui.horizontal(|ui| {
            ui.label("i32");
            commit |= super::tools::committed(&ui.add(egui::DragValue::new(&mut p.0)));
            let mut u = p.0 as u32;
            ui.label("u32");
            commit |= super::tools::committed(&ui.add(egui::DragValue::new(&mut u)));
            p.0 = u as i32;
        });
        ui.horizontal(|ui| {
            let id = ui.make_persistent_id("payload-hex");
            if !ui.memory(|m| m.has_focus(id)) {
                self.hex = format!("0x{:08X}", p.0);
            }
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.hex)
                    .id(id)
                    .desired_width(120.),
            );
            match u32::from_str_radix(
                self.hex
                    .trim()
                    .trim_start_matches("0x")
                    .trim_start_matches("0X"),
                16,
            ) {
                Ok(v) if r.lost_focus() => {
                    p.0 = v as i32;
                    commit = true;
                }
                Err(_) => {
                    ui.colored_label(egui::Color32::LIGHT_RED, l.tr("Invalid hex"));
                }
                _ => {}
            }
            ui.label("31 → 0");
        });
        egui::Grid::new("bits").spacing([3., 2.]).show(ui, |ui| {
            for bit in (0..32).rev() {
                if ui
                    .selectable_label(p.0 & (1 << bit) != 0, format!("{bit:02}"))
                    .clicked()
                {
                    toggle(p, bit);
                    commit = true;
                }
                if bit % 8 == 0 {
                    ui.end_row();
                }
            }
        });
        ui.collapsing(l.tr("JSON schema · example"), |ui| {
            if ui.button(l.tr("Load schema…")).clicked() {
                if let Some(file) = rfd::FileDialog::new()
                    .add_filter("JSON", &["json"])
                    .pick_file()
                {
                    self.json = std::fs::read_to_string(file).unwrap_or_else(|e| e.to_string());
                }
            }
            ui.add(
                egui::TextEdit::multiline(&mut self.json)
                    .code_editor()
                    .desired_rows(6),
            );
        });
        match fields(&self.json) {
            Err(e) => {
                ui.colored_label(egui::Color32::LIGHT_RED, e.to_string());
            }
            Ok(fields) => {
                for f in fields {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!("{} [{}..{}]", f.name, f.lsb, f.msb));
                        let mut value = f.value(*p);
                        let response =
                            ui.add(egui::DragValue::new(&mut value).speed(f.scale.abs()));
                        if response.changed() {
                            f.pack(p, value);
                        }
                        commit |= super::tools::committed(&response);
                        if !f.labels.is_empty() {
                            let raw = f.raw(*p);
                            egui::ComboBox::from_id_salt(f.lsb)
                                .selected_text(
                                    f.labels
                                        .get(&raw)
                                        .cloned()
                                        .unwrap_or_else(|| raw.to_string()),
                                )
                                .show_ui(ui, |ui| {
                                    for (&key, label) in &f.labels {
                                        if ui.selectable_label(key == raw, label).clicked() {
                                            f.pack(p, f64::from(key) * f.scale + f.offset);
                                            commit = true;
                                        }
                                    }
                                });
                        }
                    });
                }
            }
        }
        commit
    }
}

#[test]
fn signed_bits_round_trip() -> Result<()> {
    let list = fields(&Decoder::default().json)?;
    let mut p = BeaconPayload(0);
    toggle(&mut p, 31);
    assert_eq!(p.0, i32::MIN);
    list[0].pack(&mut p, 42.5);
    list[1].pack(&mut p, 1400.);
    assert_eq!(list[0].value(p), 42.5);
    assert_eq!(list[1].value(p), 1400.);
    assert_eq!(list[2].raw(p), 1);
    list[2].pack(&mut p, 0.);
    assert_eq!(p.0, 1500 * 256 + 85);
    assert!(fields(r#"[{"name":"bad","lsb":0,"msb":32}]"#).is_err());
    Ok(())
}

#[test]
fn mcp_beacon_pack_preserves_other_bits_and_rejects_invalid_values() -> Result<()> {
    use serde_json::json;
    let schema = json!([
    {"name":"speed","lsb":0,"msb":7,"scale":0.1},
    {"name":"flag","lsb":31,"msb":31,"labels":{"1":"set"}}
    ]);
    let result =
        transform(&json!({"payload":0x80001000_u32,"schema":schema,"values":{"speed":0.3}}))?;
    assert_eq!(result["hex"], "0x80001003");
    assert_eq!(result["fields"]["flag"]["label"], "set");
    assert_eq!(transform(&json!({"payload":-1}))?["unsigned"], u32::MAX);
    for values in [
        json!({"speed":0.15}),
        json!({"speed":25.6}),
        json!({"unknown":2}),
        json!([]),
    ] {
        assert!(transform(&json!({"schema":schema,"values":values})).is_err());
    }
    assert!(transform(&json!({"payload":4294967296_u64})).is_err());
    Ok(())
}
