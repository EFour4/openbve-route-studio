//! Copy-only companion editing. Field changes operate on source ranges, never XML reserialization.
use super::*;
use anyhow::{bail, ensure};
use bve_core::encoding::{decode_bytes_auto, encode_text, TextEncoding};
use serde_json::{json, Value};
use std::{io::Write, ops::Range};

const TYPES: &[&str] = &["xml", "cfg", "dat", "ai", "animated", "b3d", "csv"];
#[derive(Clone, Copy)]
enum Codec {
    Legacy(TextEncoding),
    Utf16(bool),
}
impl Codec {
    fn encode(self, text: &str) -> Result<Vec<u8>> {
        match self {
            Self::Legacy(c) => Ok(encode_text(text, c)?),
            Self::Utf16(le) => Ok(std::iter::once(0xfeff)
                .chain(text.encode_utf16())
                .flat_map(|u| if le { u.to_le_bytes() } else { u.to_be_bytes() })
                .collect()),
        }
    }
    fn read(b: &[u8]) -> Result<(Self, String)> {
        let little = b.starts_with(&[255, 254]);
        let (c, t) = if little || b.starts_with(&[254, 255]) {
            let words = b[2..]
                .chunks_exact(2)
                .map(|p| {
                    if little {
                        u16::from_le_bytes([p[0], p[1]])
                    } else {
                        u16::from_be_bytes([p[0], p[1]])
                    }
                })
                .collect::<Vec<_>>();
            (Self::Utf16(little), String::from_utf16(&words)?)
        } else {
            let d = decode_bytes_auto(b);
            ensure!(!d.had_errors, "Decoding failed / 解碼失敗");
            (Self::Legacy(d.encoding), d.without_bom().to_owned())
        };
        ensure!(
            c.encode(&t)? == b,
            "Cannot retain encoding / 無法保留原有編碼"
        );
        Ok((c, t))
    }
}

struct Field {
    label: String,
    range: Range<usize>,
    value: String,
    xml: bool,
}
impl Field {
    fn patch(&self, s: &str, value: &str) -> Result<String> {
        let mut out = s.to_owned();
        let escaped = if self.xml {
            value
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
                .replace('\'', "&apos;")
        } else {
            ensure!(
                !value.contains(['\r', '\n', ';']),
                "Use Source for multiple lines or comments / 請在原文編輯多行或註解"
            );
            value.to_owned()
        };
        out.replace_range(self.range.clone(), &escaped);
        Ok(out)
    }
}

fn fields(ext: &str, text: &str) -> Result<Vec<Field>> {
    ensure!(
        TYPES.contains(&ext) && !text.contains('\0'),
        "Unsupported file / 不支援此檔案"
    );
    let mut entries = Vec::new();
    if ext == "xml" {
        let xml = roxmltree::Document::parse(text)?;
        for node in xml.descendants().filter(|n| n.is_element()) {
            let path = node
                .ancestors()
                .filter(|n| n.is_element())
                .take(4)
                .map(|n| n.tag_name().name())
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join(" / ");
            let line = xml.text_pos_at(node.range().start).row;
            for a in node.attributes() {
                entries.push(Field {
                    label: format!("{line} · {path} / @{}", a.name()),
                    range: a.range_value(),
                    value: a.value().to_owned(),
                    xml: true,
                });
            }
            for t in node.children().filter(|n| n.is_text()) {
                let raw = &text[t.range()];
                if raw.trim().is_empty() || raw.contains("<![CDATA[") {
                    continue;
                }
                let start = t.range().start + raw.len() - raw.trim_start().len();
                entries.push(Field {
                    label: format!("{line} · {path}"),
                    range: start..start + raw.trim().len(),
                    value: t.text().unwrap_or_default().trim().to_owned(),
                    xml: true,
                });
            }
        }
    } else {
        let mut offset = 0;
        let mut section = "";
        let mut row = 0;
        for (i, raw) in text.split_inclusive('\n').enumerate() {
            let start = offset;
            offset += raw.len();
            let line = raw.split(';').next().unwrap_or_default().trim();
            if line.is_empty() {
                continue;
            }
            if line.starts_with(['[', '#']) {
                section = line;
                row = 0;
                continue;
            }
            let (key, val) = if let Some((key, v)) = line.split_once('=') {
                (key.trim().to_string(), v.trim())
            } else if matches!(ext, "csv" | "b3d") {
                let Some((key, v)) = line.split_once([',', ' ', '\t']) else {
                    continue;
                };
                (key.to_owned(), v.trim())
            } else {
                row += 1;
                (format!("#{row}"), line)
            };
            let at = start + raw.len() - raw.trim_start().len() + line.len() - val.len();
            entries.push(Field {
                label: format!("{} · {section} {key}", i + 1),
                range: at..at + val.len(),
                value: val.to_owned(),
                xml: false,
            });
        }
    }
    Ok(entries)
}

// Domain-only MCP transform. The client supplies content, never a file path.
pub(super) fn transform(args: &Value) -> Result<Value> {
    let ext = args["format"].as_str().context("format")?;
    let src = args["source"].as_str().context("source")?;
    let items = fields(ext, src)?;
    if let Some(id) = args.get("index") {
        let i = usize::try_from(id.as_u64().context("field index")?)?;
        let item = items.get(i).context("unknown field")?;
        let next = item.patch(src, args["value"].as_str().context("value")?)?;
        fields(ext, &next)?;
        Ok(json!({"source":next,"changed":src!=next,"field":item.label}))
    } else {
        let rows = items
            .iter()
            .enumerate()
            .take(2000)
            .map(|(i, f)| json!({"index":i,"name":f.label,"value":f.value}))
            .collect::<Vec<_>>();
        Ok(json!({"count":items.len(),"fields":rows}))
    }
}
fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
struct File {
    path: PathBuf,
    codec: Codec,
    original: String,
    text: String,
    fields: Vec<Field>,
    filter: String,
    selected: Option<usize>,
    value: String,
    source: Option<String>,
    undo: VecDeque<String>,
    redo: Vec<String>,
}
impl File {
    fn open(path: PathBuf) -> Result<Self> {
        let bytes = std::fs::read(&path)?;
        let (codec, text) = Codec::read(&bytes)?;
        Ok(Self {
            fields: fields(&extension(&path), &text)?,
            path,
            codec,
            original: text.clone(),
            text,
            filter: String::new(),
            selected: None,
            value: String::new(),
            source: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
        })
    }
    fn pending(&self) -> bool {
        self.source.as_ref().is_some_and(|s| *s != self.text)
            || self
                .selected
                .and_then(|i| self.fields.get(i))
                .is_some_and(|f| f.value != self.value)
    }
    fn dirty(&self) -> bool {
        self.original != self.text || self.pending()
    }
    fn apply(&mut self, next: String) -> Result<()> {
        let rows = fields(&extension(&self.path), &next)?;
        self.codec.encode(&next)?;
        if next != self.text {
            self.undo.push_back(std::mem::replace(&mut self.text, next));
            while self.undo.len() > 32
                || self.undo.len() > 1
                    && self.undo.iter().map(String::len).sum::<usize>() > 32 * 1024 * 1024
            {
                self.undo.pop_front();
            }
            self.redo.clear();
            self.fields = rows;
        }
        self.selected = None;
        self.source = None;
        Ok(())
    }
    fn history(&mut self, redo: bool) -> Result<()> {
        let next = if redo {
            self.redo.pop()
        } else {
            self.undo.pop_back()
        }
        .context("empty history")?;
        let prev = std::mem::replace(&mut self.text, next);
        if redo {
            self.undo.push_back(prev)
        } else {
            self.redo.push(prev)
        }
        self.fields = fields(&extension(&self.path), &self.text)?;
        self.selected = None;
        self.source = None;
        Ok(())
    }
    fn copy(&mut self, path: &Path) -> Result<()> {
        ensure!(!self.pending(), "Apply the draft first / 請先套用草稿");
        ensure!(
            extension(path) == extension(&self.path),
            "Keep the extension / 請保留副檔名"
        );
        crate::edits::check_destination(path)?;
        ensure!(!path.try_exists()?, "Choose a new file / 請選擇新檔名");
        let bytes = self.codec.encode(&self.text)?;
        let mut stage = tempfile::NamedTempFile::new_in(path.parent().context("parent")?)?;
        stage.write_all(&bytes)?;
        stage.as_file().sync_all()?;
        stage.persist_noclobber(path)?;
        self.path = path.to_owned();
        self.original.clone_from(&self.text);
        Ok(())
    }
    fn show(&mut self, ui: &mut egui::Ui, l: Locale) -> Result<()> {
        let t = |a, b| tr(l, a, b);
        ui.label(self.path.display().to_string());
        let pending = self.pending();
        ui.horizontal_wrapped(|ui| -> Result<()> {
            if ui
                .add_enabled(
                    !pending && !self.undo.is_empty(),
                    egui::Button::new(t("Undo", "復原")),
                )
                .clicked()
            {
                self.history(false)?;
            }
            if ui
                .add_enabled(
                    !pending && !self.redo.is_empty(),
                    egui::Button::new(t("Redo", "重做")),
                )
                .clicked()
            {
                self.history(true)?;
            }
            if ui
                .add_enabled(
                    !pending,
                    egui::Button::new(t("Save a new copy…", "另存新副本…")),
                )
                .clicked()
            {
                let name = format!(
                    "{}-edited.{}",
                    self.path.file_stem().unwrap_or_default().to_string_lossy(),
                    extension(&self.path)
                );
                if let Some(path) = rfd::FileDialog::new().set_file_name(name).save_file() {
                    self.copy(&path)?;
                }
            }
            Ok(())
        })
        .inner?;
        if self.dirty() {
            ui.colored_label(
                egui::Color32::GOLD,
                t(
                    "Unsaved · separate from the route",
                    "尚未儲存 · 與路線分開儲存",
                ),
            );
        }
        ui.separator();
        if let Some(s) = &mut self.source {
            ui.label(t(
                "Source · XML syntax checked on apply",
                "原文 · 套用時檢查 XML 語法",
            ));
            egui::ScrollArea::vertical()
                .max_height((ui.available_height() - 76.).max(100.))
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(s)
                            .code_editor()
                            .desired_width(ui.available_width())
                            .desired_rows(12),
                    );
                });
        } else if let Some(i) = self.selected {
            ui.label(&self.fields[i].label);
            ui.add(
                egui::TextEdit::multiline(&mut self.value)
                    .desired_width(ui.available_width())
                    .desired_rows(3),
            );
        } else {
            if ui.button(t("Edit source…", "編輯原文…")).clicked() {
                self.source = Some(self.text.clone());
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text(t("Find a field or value…", "搜尋欄位或數值…"))
                    .desired_width(ui.available_width()),
            );
            let q = self.filter.to_lowercase();
            let rows = self
                .fields
                .iter()
                .enumerate()
                .filter(|(_, r)| {
                    q.is_empty()
                        || r.label.to_lowercase().contains(&q)
                        || r.value.to_lowercase().contains(&q)
                })
                .collect::<Vec<_>>();
            ui.label(local!(
                l,
                "{} fields · click to edit",
                "{} 個欄位 · 按一下編輯",
                rows.len()
            ));
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show_rows(ui, 44., rows.len(), |ui, range| {
                    for &(i, r) in &rows[range] {
                        let (rect, response) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 44.),
                            egui::Sense::click(),
                        );
                        let visuals = ui.style().interact(&response);
                        ui.painter().rect_filled(rect, 3., visuals.weak_bg_fill);
                        let inner = rect.shrink2(egui::vec2(6., 2.));
                        let painter = ui.painter().with_clip_rect(inner.intersect(ui.clip_rect()));
                        painter.text(
                            inner.left_top(),
                            egui::Align2::LEFT_TOP,
                            &r.label,
                            egui::TextStyle::Body.resolve(ui.style()),
                            visuals.text_color(),
                        );
                        let value = r.value.replace(['\r', '\n'], " ");
                        painter.text(
                            inner.left_bottom(),
                            egui::Align2::LEFT_BOTTOM,
                            &value,
                            egui::TextStyle::Monospace.resolve(ui.style()),
                            egui::Color32::LIGHT_BLUE,
                        );
                        if response
                            .on_hover_text(format!("{}\n{}", r.label, value))
                            .clicked()
                        {
                            self.value.clone_from(&r.value);
                            self.selected = Some(i);
                        }
                    }
                });
            return Ok(());
        }
        ui.horizontal(|ui| -> Result<()> {
            if ui.button(t("Apply changes", "套用變更")).clicked() {
                let next = if let Some(s) = &self.source {
                    s.clone()
                } else if let Some(i) = self.selected {
                    self.fields[i].patch(&self.text, &self.value)?
                } else {
                    bail!("no selection")
                };
                self.apply(next)?;
            }
            if ui.button(t("Cancel", "取消")).clicked() {
                self.source = None;
                self.selected = None;
            }
            Ok(())
        })
        .inner
    }
}
#[derive(Default)]
pub(super) struct Panel {
    pub open: bool,
    file: Option<File>,
    error: String,
}
impl Panel {
    #[cfg(test)]
    pub(super) fn load_test(&mut self, path: PathBuf) -> Result<()> {
        self.file = Some(File::open(path)?);
        self.open = true;
        Ok(())
    }
    pub(super) fn guard_close(&mut self, ctx: &egui::Context) -> bool {
        if ctx.input(|i| i.viewport().close_requested())
            && self.file.as_ref().is_some_and(File::dirty)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.open = true;
            self.error =
                "Save a copy or discard the draft before exiting. 請先另存副本或捨棄草稿。".into();
            return true;
        }
        false
    }
    pub(super) fn show(&mut self, ui: &mut egui::Ui, l: Locale) {
        egui::Panel::right("companion")
            .default_size(430.)
            .size_range(330.0..=660.0)
            .resizable(true)
            .show(ui, |ui| self.contents(ui, l));
    }
    fn contents(&mut self, ui: &mut egui::Ui, l: Locale) {
        let t = |a, b| tr(l, a, b);
        let dirty = self.file.as_ref().is_some_and(File::dirty);
        ui.heading(t("Train & route files", "列車及路線設定檔"));
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!dirty, egui::Button::new(t("Open file…", "開啟檔案…")))
                .clicked()
            {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("openBVE", TYPES)
                    .pick_file()
                {
                    match File::open(path) {
                        Ok(f) => {
                            self.file = Some(f);
                            self.error.clear();
                        }
                        Err(e) => self.error = e.to_string(),
                    }
                }
            }
            if dirty && ui.button(t("Discard draft", "捨棄草稿")).clicked() {
                let answer = rfd::MessageDialog::new()
                    .set_title(t("Discard draft?", "捨棄草稿？"))
                    .set_description(t(
                        "All changes to this file will be lost.",
                        "此檔案的所有變更將會遺失。",
                    ))
                    .set_buttons(rfd::MessageButtons::YesNo)
                    .show();
                if answer == rfd::MessageDialogResult::Yes {
                    self.file = None;
                    self.error.clear();
                }
            }
            if ui.button(t("Hide", "隱藏")).clicked() {
                self.open = false;
            }
        });
        if !self.error.is_empty() {
            ui.colored_label(egui::Color32::YELLOW, &self.error);
            if ui.button(t("Dismiss", "關閉提示")).clicked() {
                self.error.clear();
            }
        }
        if let Some(f) = &mut self.file {
            if let Err(e) = f.show(ui, l) {
                self.error = e.to_string();
            }
        } else {
            ui.label(t("Open a station, background, lighting, cab, sound or train XML, train.dat, train.ai, extensions.cfg, an animated object or a CSV/B3D model.","開啟車站、背景、燈光、駕駛室、音效或列車 XML，亦可編輯 train.dat、train.ai、extensions.cfg、動畫物件或 CSV／B3D 模型。"));
            ui.label(t(
                "Edit a field, apply it and save a new copy. Check behaviour in openBVE.",
                "選擇欄位，套用變更後另存新檔，再於 openBVE 檢查效果。",
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn xml_attribute_and_duplicate_nodes_are_local() -> Result<()> {
        let s="<openBVE>\r\n<!--語音--><Car a='on'><Horn>A &amp; B</Horn><Horn>B</Horn></Car></openBVE>";
        let a = fields("xml", s)?;
        assert_eq!(a.len(), 3);
        assert_eq!(a[0].patch(s, "it's")?, s.replace("'on'", "'it&apos;s'"));
        assert_eq!(a[1].value, "A & B");
        assert_eq!(a[2].patch(s, "X < Y")?, s.replace(">B<", ">X &lt; Y<"));
        Ok(())
    }
    #[test]
    fn config_copy_never_clobbers_and_retains_encoding() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let original = "[Door]\r\n Open Left = door.wav ; 保留\r\n";
        for (i, c) in [
            Codec::Legacy(TextEncoding::Utf8Bom),
            Codec::Utf16(true),
            Codec::Utf16(false),
        ]
        .into_iter()
        .enumerate()
        {
            let src = tmp.path().join(format!("sound{i}.cfg"));
            let dest = tmp.path().join(format!("copy{i}.cfg"));
            std::fs::write(&src, c.encode(original)?)?;
            let mut f = File::open(src.clone())?;
            let next = f.fields[0].patch(&f.text, "new.wav")?;
            f.apply(next)?;
            f.history(false)?;
            assert!(!f.dirty());
            f.history(true)?;
            assert!(f.copy(&src).is_err());
            assert!(f.copy(&tmp.path().join("UserData/sound.cfg")).is_err());
            f.copy(&dest)?;
            assert_eq!(std::fs::read(&src)?, c.encode(original)?);
            assert_eq!(
                std::fs::read(&dest)?,
                c.encode(&original.replace("door.wav", "new.wav"))?
            );
        }
        Ok(())
    }
    #[test]
    fn train_table_and_xml_rejection() -> Result<()> {
        let s = "#MOTOR_P1\n 2,12,48 ; keep\n";
        let next = transform(&json!({"format":"ai","source":s,"index":0,"value":"3,10,40"}))?;
        assert_eq!(next["source"], s.replace("2,12,48", "3,10,40"));
        assert!(fields("xml", "<Train></Cab>").is_err());
        assert!(fields("exe", "bad").is_err());
        Ok(())
    }
}
