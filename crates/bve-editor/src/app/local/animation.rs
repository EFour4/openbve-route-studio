//! Local left-handed assembly preview. Authored paths and source bytes stay in the document.
use crate::{
    app::tr,
    assembly::{local_motion, sampled_time, ANIMATED_EXTENSIONS, MESH_EXTENSIONS},
    locale::Locale,
    paths::LoadContext,
};
use anyhow::{ensure, Context, Result};
use bve_formats::{
    parse_function, read_animated, AnimatedBlock, AnimatedDocument, AnimatedSectionKind as Kind,
    FunctionContext, FunctionError, FunctionExpr, FunctionKey as Key, ObjectBlock,
};
use eframe::egui;
use glam::{DMat4, DVec2, DVec3};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
};

const HISTORY_LIMIT: usize = 64;
type Part = (PathBuf, DMat4, [f64; 2]);

// Sample consistently across play and manual seeking. Other bench variables
// remain interactive between clock ticks.
fn sampled(ctx: &FunctionContext, interval: f64) -> std::borrow::Cow<'_, FunctionContext> {
    if interval > 0. {
        let time = ctx.get_variable("time");
        let sampled = sampled_time(time, interval);
        if sampled != time {
            return std::borrow::Cow::Owned(ctx.clone().with_variable("time", sampled));
        }
    }
    std::borrow::Cow::Borrowed(ctx)
}

struct Snapshot {
    doc: AnimatedDocument,
    selected: usize,
}

struct Node {
    block: AnimatedBlock,
    // Index within sections of this kind. Unknown sections remain opaque.
    ordinal: usize,
    sources: Vec<Source>,
}
enum Source {
    Mesh(PathBuf),
    Assembly(Vec<Node>),
    Missing(String),
}
impl Node {
    fn load(
        doc: &AnimatedDocument,
        stack: &mut Vec<PathBuf>,
        budget: &mut usize,
    ) -> Result<Vec<Self>> {
        let root = doc.source_path().parent().unwrap_or(Path::new("."));
        let ctx = LoadContext::default();
        let mut ordinals = [0usize; 4];
        let mut nodes = Vec::new();
        for block in doc.blocks()? {
            let (kind, files, extensions) = match &block {
                AnimatedBlock::Object(o) => (0, &o.states, MESH_EXTENSIONS),
                AnimatedBlock::Include(i) => (1, &i.files, ANIMATED_EXTENSIONS),
                AnimatedBlock::Preserved(b) => {
                    let slot = match b.kind {
                        Kind::Sound => 2,
                        Kind::StateChangeSound => 3,
                        _ => continue,
                    };
                    let ordinal = ordinals[slot];
                    ordinals[slot] += 1;
                    nodes.push(Node {
                        block,
                        ordinal,
                        sources: Vec::new(),
                    });
                    continue;
                }
            };
            let ordinal = ordinals[kind];
            ordinals[kind] += 1;
            let mut sources = Vec::new();
            for file in files {
                let Some(path) = ctx.resolve_reference(root, file, extensions) else {
                    sources.push(Source::Missing(root.join(file).display().to_string()));
                    continue;
                };
                if !path
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("animated"))
                {
                    sources.push(Source::Mesh(path));
                    continue;
                }
                if stack.contains(&path) || stack.len() >= 12 || *budget == 0 {
                    sources.push(Source::Missing(format!(
                        "Recursive include or depth limit · {}",
                        path.display()
                    )));
                    continue;
                }
                *budget -= 1;
                stack.push(path.clone());
                let nested = read_animated(&path)
                    .map_err(anyhow::Error::from)
                    .and_then(|child| Self::load(&child, stack, budget));
                stack.pop();
                sources.push(match nested {
                    Ok(nodes) => Source::Assembly(nodes),
                    Err(err) => Source::Missing(err.to_string()),
                });
            }
            nodes.push(Node {
                block,
                ordinal,
                sources,
            });
        }
        Ok(nodes)
    }

    fn load_root(doc: &AnimatedDocument) -> Result<Vec<Self>> {
        let path = doc.source_path();
        let root = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        Self::load(doc, &mut vec![root], &mut 512)
    }

    fn position(&self) -> DVec3 {
        match &self.block {
            AnimatedBlock::Object(o) => o.position.into(),
            AnimatedBlock::Include(i) => i.position.into(),
            AnimatedBlock::Preserved(_) => DVec3::ZERO,
        }
    }

    fn collect(
        &self,
        parent: DMat4,
        uv: DVec2,
        ctx: &FunctionContext,
        override_: Option<&Draft>,
        out: &mut Vec<Part>,
        names: &mut BTreeSet<String>,
    ) {
        let mut place = parent * DMat4::from_translation(self.position());
        let mut shift = uv;
        let mut sources = &self.sources[..];
        if let Some(object) = self.block.as_object() {
            let mut sampled_ctx = sampled(ctx, override_.map_or(object.refresh_rate, |d| d.rate));
            sampled_ctx
                .to_mut()
                .set_variable("totalstates", object.states.len() as f64);
            let ctx = &sampled_ctx;
            let function = |key| {
                override_
                    .and_then(|draft| draft.replacement(key))
                    .or_else(|| object.function(key))
            };
            // Resolve indexed controls with the same sampled clock and draft
            // as the preview. Keep controls for objects hidden by StateFunction.
            for f in Key::ALL.into_iter().filter_map(function) {
                names.extend(f.referenced_variables_at(ctx));
            }
            let state = override_.and_then(|draft| draft.forced).or_else(|| {
                function(Key::State).map_or(Some(0), |f| f.evaluate_state(ctx, sources.len()))
            });
            let Some(source) = state.and_then(|s| sources.get(s)) else {
                return;
            };
            sources = std::slice::from_ref(source);
            let value = |key| function(key).map_or(key.neutral(), |f| f.evaluate(ctx));
            let (motion, offset) = local_motion(object, value);
            place *= motion;
            shift += offset;
        }
        if !place.is_finite() || !shift.is_finite() {
            return;
        }
        for source in sources {
            match source {
                Source::Mesh(path) => out.push((
                    path.clone(),
                    place,
                    [shift.x.rem_euclid(1.), shift.y.rem_euclid(1.)],
                )),
                Source::Assembly(nodes) => {
                    for node in nodes {
                        node.collect(place, shift, ctx, None, out, names);
                    }
                }
                Source::Missing(_) => {}
            }
        }
    }
}

#[derive(Default)]
struct Draft {
    key: Option<Key>,
    text: String,
    validation: Option<std::result::Result<FunctionExpr, FunctionError>>,
    states: Vec<String>,
    rate: f64,
    forced: Option<usize>,
    fields: Vec<(&'static str, String, String)>,
}
impl Draft {
    fn new(o: &ObjectBlock, preferred: Option<Key>) -> Self {
        let key = preferred
            .or_else(|| Key::ALL.into_iter().find(|k| o.function(*k).is_some()))
            .unwrap_or(Key::State);
        Self {
            key: Some(key),
            text: o.function_source(key).unwrap_or_default().to_owned(),
            states: o.states.clone(),
            rate: o.refresh_rate,
            ..Default::default()
        }
    }
    fn key(&self) -> Key {
        self.key.unwrap_or(Key::State)
    }
    fn changed(&self, o: &ObjectBlock) -> bool {
        self.text != o.function_source(self.key()).unwrap_or_default()
    }
    fn validate(&mut self, o: &ObjectBlock) {
        self.validation = self.changed(o).then(|| {
            if let Some(at) = self.text.find(['\r', '\n']) {
                return Err(FunctionError::new(
                    "Use a single line / 函式必須寫在同一行",
                    at,
                ));
            }
            parse_function(&self.text)
        });
        if self.key() == Key::State {
            self.forced = None;
        }
    }
    fn replacement(&self, key: Key) -> Option<&FunctionExpr> {
        if key == self.key() {
            self.validation.as_ref()?.as_ref().ok()
        } else {
            None
        }
    }
}

#[derive(Default)]
struct Bench {
    time: f64,
    playing: bool,
    values: BTreeMap<String, f64>,
    names: BTreeSet<String>,
}
impl Bench {
    fn context(&self) -> FunctionContext {
        let mut ctx = FunctionContext::new().with_variable("time", self.time);
        for (key, value) in &self.values {
            ctx.set_variable(key, *value);
        }
        ctx
    }
}

pub(crate) struct AnimationEditor {
    pub revision: u64,
    current: Snapshot,
    nodes: Vec<Node>,
    saved: Vec<u8>,
    modified: bool,
    past: VecDeque<Snapshot>,
    future: Vec<Snapshot>,
    draft: Draft,
    bench: Bench,
    message: String,
    sound_path: String,
    parts: Vec<Part>,
    selection: std::ops::Range<usize>,
}

impl AnimationEditor {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let doc = read_animated(path)?;
        let nodes = Node::load_root(&doc)?;
        let selected = nodes
            .iter()
            .position(|n| n.block.as_object().is_some())
            .unwrap_or(0);
        let mut editor = Self {
            revision: 0,
            saved: doc.render_bytes()?,
            current: Snapshot { doc, selected },
            nodes,
            modified: false,
            past: VecDeque::new(),
            future: Vec::new(),
            draft: Default::default(),
            bench: Default::default(),
            message: String::new(),
            sound_path: String::new(),
            parts: Vec::new(),
            selection: 0..0,
        };
        editor.bind(None);
        Ok(editor)
    }

    fn selected(&self) -> Option<&Node> {
        self.nodes.get(self.current.selected)
    }
    fn object(&self) -> Option<&ObjectBlock> {
        self.selected()?.block.as_object()
    }

    fn bind(&mut self, key: Option<Key>) {
        self.bind_preview(key, None);
    }
    fn bind_preview(&mut self, key: Option<Key>, forced: Option<usize>) {
        self.draft = self
            .object()
            .map(|o| Draft::new(o, key))
            .unwrap_or_default();
        if let Some(n) = self.selected() {
            self.draft.fields = self
                .current
                .doc
                .section_fields(n.block.kind(), n.ordinal)
                .unwrap_or_default()
                .into_iter()
                .map(|(k, v)| (k, v.clone(), v))
                .collect();
        }
        self.draft.forced = forced;
        self.message.clear();
        self.revision = self.revision.wrapping_add(1);
        self.evaluate();
    }
    fn evaluate(&mut self) {
        self.parts.clear();
        self.selection = 0..0;
        let ctx = self.bench.context();
        self.bench.names.clear();
        for (i, node) in self.nodes.iter().enumerate() {
            let start = self.parts.len();
            let selected = i == self.current.selected;
            node.collect(
                DMat4::IDENTITY,
                DVec2::ZERO,
                &ctx,
                selected.then_some(&self.draft),
                &mut self.parts,
                &mut self.bench.names,
            );
            if selected {
                self.selection = start..self.parts.len();
            }
        }
        self.bench.names.remove("totalstates");
        self.bench.names.remove("pi");
        self.bench.names.remove("time");
    }

    pub(crate) fn pending(&self) -> bool {
        self.draft.fields.iter().any(|(_, old, v)| old != v)
            || self.object().is_some_and(|o| {
                self.draft.changed(o)
                    || self.draft.rate != o.refresh_rate
                    || self.draft.states != o.states
            })
    }
    pub(crate) fn dirty(&self) -> bool {
        self.modified
    }
    pub(crate) fn mark_saved(&mut self) {
        if let Ok(bytes) = self.bytes() {
            self.saved = bytes;
            self.modified = false;
        }
    }
    pub(crate) fn bytes(&self) -> Result<Vec<u8>> {
        ensure!(
            !self.pending(),
            "Apply or discard the animation draft first / 請先套用或捨棄動畫草稿"
        );
        Ok(self.current.doc.render_bytes()?)
    }

    fn replace(&mut self, new: Snapshot) -> Result<Snapshot> {
        let bytes = new.doc.render_bytes()?;
        let nodes = Node::load_root(&new.doc)?;
        // Moving or undoing a move must keep the visible state pinned. Drop
        // the override if the selection or the referenced state changed.
        let forced = self.draft.forced.and_then(|i| {
            let before = self.object()?.states.get(i)?;
            let after = nodes.get(new.selected)?.block.as_object()?.states.get(i)?;
            (new.selected == self.current.selected && before == after).then_some(i)
        });
        self.modified = bytes != self.saved;
        self.nodes = nodes;
        let old = std::mem::replace(&mut self.current, new);
        self.bind_preview(self.draft.key, forced);
        Ok(old)
    }
    fn commit(&mut self, doc: AnimatedDocument) -> Result<()> {
        if doc.render_bytes()? == self.current.doc.render_bytes()? {
            self.bind(self.draft.key);
            return Ok(());
        }
        let old = self.replace(Snapshot {
            doc,
            selected: self.current.selected,
        })?;
        if self.past.len() >= HISTORY_LIMIT {
            self.past.pop_front();
        }
        self.past.push_back(old);
        self.future.clear();
        Ok(())
    }
    pub(crate) fn undo(&mut self) {
        if self.pending() {
            self.bind(self.draft.key);
            return;
        }
        if let Some(prev) = self.past.back() {
            match self.replace(Snapshot {
                doc: prev.doc.clone(),
                selected: prev.selected,
            }) {
                Ok(old) => {
                    self.past.pop_back();
                    self.future.push(old);
                }
                Err(e) => self.message = e.to_string(),
            }
        }
    }
    pub(crate) fn redo(&mut self) {
        if self.pending() {
            return;
        }
        if let Some(next) = self.future.last() {
            match self.replace(Snapshot {
                doc: next.doc.clone(),
                selected: next.selected,
            }) {
                Ok(old) => {
                    self.future.pop();
                    self.past.push_back(old);
                }
                Err(e) => self.message = e.to_string(),
            }
        }
    }
    pub(crate) fn position(&self) -> Option<DVec3> {
        self.selected()
            .filter(|n| n.block.as_preserved().is_none())
            .map(Node::position)
    }
    pub(crate) fn set_position(&mut self, p: DVec3) -> Result<()> {
        ensure!(p.is_finite(), "non-finite position");
        ensure!(
            !self.pending(),
            "Apply or discard the draft before dragging / 請先套用或捨棄草稿"
        );
        let n = self.selected().context("Select a block")?;
        if p == n.position() {
            return Ok(());
        }
        let mut doc = self.current.doc.clone();
        match &n.block {
            AnimatedBlock::Object(_) => doc.set_object_position(n.ordinal, p.into())?,
            AnimatedBlock::Include(_) => doc.set_include_position(n.ordinal, p.into())?,
            _ => return Ok(()),
        }
        self.commit(doc)
    }
    fn add_sound(&mut self, state_change: bool) -> Result<()> {
        ensure!(
            !self.pending(),
            "Apply or discard the draft first / 請先套用或捨棄草稿"
        );
        let mut doc = self.current.doc.clone();
        let owner = if state_change {
            Some(
                self.selected()
                    .filter(|n| n.block.as_object().is_some())
                    .context("Select [Object] / 請先選擇 [Object]")?
                    .ordinal,
            )
        } else {
            None
        };
        doc.add_sound(owner, &self.sound_path)?;
        let index = if state_change {
            self.current.selected + 1
        } else {
            self.nodes.len()
        };
        self.commit(doc)?;
        self.current.selected = index;
        self.sound_path.clear();
        self.bind(None);
        Ok(())
    }
    fn apply(&mut self) -> Result<()> {
        let node = self.selected().context("Select an object")?;
        let mut doc = self.current.doc.clone();
        let d = &self.draft;
        for (k, old, value) in &d.fields {
            if old != value {
                doc.set_section_field(node.block.kind(), node.ordinal, k, value)?;
            }
        }
        let Some(o) = node.block.as_object() else {
            return self.commit(doc);
        };
        if d.changed(o) {
            doc.set_object_function(node.ordinal, d.key(), &d.text)?;
        }
        if d.states != o.states {
            doc.set_object_states(node.ordinal, &d.states)?;
        }
        if d.rate != o.refresh_rate {
            doc.set_object_refresh_rate(node.ordinal, d.rate)?;
        }
        self.commit(doc)
    }

    pub(crate) fn preview(&self) -> Vec<Part> {
        self.parts.clone()
    }
    pub(crate) fn preview_selected(&self) -> Vec<bool> {
        (0..self.parts.len())
            .map(|i| self.selection.contains(&i))
            .collect()
    }
    pub(crate) fn summary(&self) -> Value {
        let ctx = self.bench.context();
        let blocks = self.nodes.iter().enumerate().map(|(index,node)| {
            let mut info = json!({"index": index,"kind":node.block.kind().name(),"line":node.block.line(),
                "position":node.position().to_array(),"ordinal":node.ordinal});
            if let Some(o) = node.block.as_object() {
                info["states"] = json!(o.states);
                info["refresh_rate"] = json!(o.refresh_rate);
                let mut ctx = sampled(&ctx,o.refresh_rate);ctx.to_mut().set_variable("totalstates",o.states.len() as f64);
                let mut functions = serde_json::Map::new();
                for key in Key::ALL {
                    if let Some(formula) = o.function(key) {
                        functions.insert(key.to_string(), json!({"source":o.function_source(key),
                            "value":formula.evaluate(&ctx),"variables":formula.referenced_variables_at(&ctx)}));
                    }
                }
                info["functions"] = Value::Object(functions);
            } else if let Some(inc) = node.block.as_include() {
                info["files"] = json!(inc.files);
            }
            info["missing"] = json!(node.sources.iter().filter_map(|s| match s {
                Source::Missing(reason) => Some(reason), _ => None,
            }).collect::<Vec<_>>());
            info
        }).collect::<Vec<_>>();
        let fields: BTreeMap<_, _> = self
            .draft
            .fields
            .iter()
            .map(|(key, _, v)| (*key, v))
            .collect();
        json!({"blocks":blocks,"selected_fields":fields,"selected":self.current.selected,"revision":self.revision,
        "dirty":self.dirty(),"pending":self.pending(),"time":self.bench.time,
        "variables":self.bench.values,"preview_state":self.draft.forced,"visible_meshes":self.parts.len()})
    }

    pub(crate) fn panel(&mut self, ui: &mut egui::Ui, l: Locale) {
        egui::ScrollArea::vertical()
            .id_salt("local-animation-inspector")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 5.;
                self.inspector(ui, l);
            });
    }

    fn inspector(&mut self, ui: &mut egui::Ui, l: Locale) {
        let t = |en, zh| tr(l, en, zh);
        let pending = self.pending();
        let mut refresh = false;
        if self.bench.playing {
            self.bench.time += f64::from(ui.input(|i| i.stable_dt));
            ui.ctx().request_repaint();
            refresh = true;
        }
        ui.horizontal(|ui| {
            ui.heading(t("Assembly", "動畫組件"));
            ui.weak(format!("{} {}", self.nodes.len(), t("blocks", "個區塊")));
        });
        ui.collapsing(t("Add sound", "新增音效"), |ui| {
            ui.label(t(
                "Relative sound path or state list",
                "音效相對路徑或狀態檔案清單",
            ));
            ui.add(egui::TextEdit::singleline(&mut self.sound_path).hint_text("alarms/bell.wav"));
            let enabled = !pending && !self.sound_path.trim().is_empty();
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        enabled,
                        egui::Button::new(t("+ World sound", "＋ 環境音效")),
                    )
                    .clicked()
                {
                    if let Err(e) = self.add_sound(false) {
                        self.message = e.to_string();
                    }
                }
                if ui
                    .add_enabled(
                        enabled && self.object().is_some(),
                        egui::Button::new(t("+ State sound", "＋ 狀態音效")),
                    )
                    .on_hover_text(t(
                        "Attach to the selected Object. Separate state files with commas.",
                        "附加至選取的物件。各狀態檔案以逗號分隔。",
                    ))
                    .clicked()
                {
                    if let Err(e) = self.add_sound(true) {
                        self.message = e.to_string();
                    }
                }
            });
        });
        if self.nodes.is_empty() {
            ui.label(t(
                "No [Object] or [Include] blocks.",
                "找不到 [Object] 或 [Include] 區塊。",
            ));
            return;
        }
        let mut select = None;
        ui.add_enabled_ui(!pending, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("anim-hierarchy")
                .auto_shrink([false, true])
                .max_height(116.)
                .show(ui, |ui| {
                    for (i, n) in self.nodes.iter().enumerate() {
                        let files: &[String] = match &n.block {
                            AnimatedBlock::Object(o) => &o.states,
                            AnimatedBlock::Include(inc) => &inc.files,
                            _ => &[],
                        };
                        let name = files
                            .first()
                            .map(|s| s.rsplit(['/', '\\']).next().unwrap_or(s))
                            .unwrap_or_else(|| {
                                if n.block.as_preserved().is_some() {
                                    t("Audio", "聲音")
                                } else {
                                    t("Empty", "空白")
                                }
                            });
                        let title =
                            format!("[{}]  {}  ·  {name}", n.block.kind().name(), n.ordinal + 1);
                        let row = ui.add(
                            egui::Button::selectable(self.current.selected == i, title)
                                .truncate()
                                .min_size(egui::vec2(ui.available_width(), 24.)),
                        );
                        if row.clicked() {
                            select = Some(i);
                        }
                        row.on_hover_text(format!(
                            "{} {}\n{}",
                            t("Line", "行號"),
                            n.block.line(),
                            files.join("\n")
                        ));
                    }
                });
        });
        if let Some(i) = select {
            self.current.selected = i;
            self.bind(None);
        }
        if let Some(p) = self.position() {
            ui.horizontal_wrapped(|ui| {
                ui.strong(t("Position", "位置"));
                ui.monospace(format!("X {:.3}   Y {:.3}   Z {:.3} m", p.x, p.y, p.z));
            })
            .response
            .on_hover_text(t(
                "Drag a translation axis in the viewport",
                "在視口拖曳平移軸以改變位置",
            ));
        }
        ui.separator();
        if let Some(node) = self.nodes.get(self.current.selected) {
            if let Some(o) = node.block.as_object() {
                refresh |= self.draft.formula_panel(ui, l, o, &self.bench);
                refresh |= self.draft.state_panel(ui, l, o, node);
                ui.collapsing(
                    t("Axles, damping & timetable", "輪軸、阻尼及時間表"),
                    |ui| self.draft.extra_panel(ui, l),
                );
            } else if node.block.as_preserved().is_some() {
                ui.strong(t("Sound settings", "聲音設定"));
                ui.weak(t(
                    "File paths are relative to this .animated file. Preview audio in openBVE.",
                    "音效路徑以此 .animated 檔所在資料夾為準。請在 openBVE 試聽。",
                ));
                self.draft.extra_panel(ui, l);
            }
            if node.block.as_include().is_none() {
                ui.horizontal_wrapped(|ui| {
                    let valid = self.draft.validation.as_ref().is_none_or(|v| v.is_ok());
                    if ui
                        .add_enabled(
                            self.pending() && valid,
                            egui::Button::new(t("Apply edits", "套用修改")),
                        )
                        .clicked()
                    {
                        if let Err(err) = self.apply() {
                            self.message = err.to_string();
                        }
                    }
                    if ui
                        .add_enabled(
                            self.pending(),
                            egui::Button::new(t("Discard draft", "捨棄草稿")),
                        )
                        .clicked()
                    {
                        self.bind(self.draft.key);
                    }
                    if self.pending() {
                        ui.colored_label(egui::Color32::GOLD, t("Draft", "尚未套用"));
                    }
                });
            } else if let Some(inc) = node.block.as_include() {
                ui.strong(t("Included files", "引用檔案"));
                for name in &inc.files {
                    ui.monospace(name);
                }
            }
        }
        if !self.message.is_empty() {
            ui.colored_label(egui::Color32::LIGHT_RED, &self.message);
        }
        if let Some(node) = self.selected() {
            for source in &node.sources {
                if let Source::Missing(reason) = source {
                    ui.colored_label(
                        egui::Color32::GOLD,
                        format!("{} · {reason}", t("Cannot load", "無法載入")),
                    );
                }
            }
        }
        ui.separator();
        refresh |= self.bench.panel(ui, l);
        if refresh {
            self.evaluate();
        }
    }
}

fn error_location(source: &str, err: &FunctionError) -> (usize, String) {
    let offset = err.position().min(source.len());
    let prefix = source.get(..offset).unwrap_or_default();
    let column = prefix.chars().count() + 1;
    let skip = column.saturating_sub(23);
    let excerpt: String = source.chars().skip(skip).take(38).collect();
    (
        column,
        format!("{excerpt}\n{}^", " ".repeat(column - 1 - skip)),
    )
}

impl Draft {
    fn extra_panel(&mut self, ui: &mut egui::Ui, l: Locale) {
        let t = |en, zh| tr(l, en, zh);
        let single = self
            .fields
            .iter()
            .any(|(key, _, v)| *key == "FileName" && !v.is_empty());
        for (key, _, v) in &mut self.fields {
            let (label, hint) = match *key {
                "Axles" => (t("Front, rear (m)", "前軸、後軸 (m)"), "0.5, -0.5"),
                "TextureOverride" => (t("Texture override", "貼圖覆蓋"), "None"),
                "FileName" => (t("Sound file", "音效檔"), "sound.wav"),
                "FileNames" => (t("Files by state", "各狀態音效檔"), "off.wav, on.wav"),
                "Position" => (t("Position (m)", "位置 (m)"), "0, 0, 0"),
                "Radius" => (t("Radius (m)", "範圍半徑 (m)"), "30"),
                "Pitch" => (t("Pitch", "音調"), "1"),
                "Volume" => (t("Volume", "音量"), "1"),
                "PlayOnShow" => (t("Play on show", "顯示時播放"), "true"),
                "PlayOnHide" => (t("Play on hide", "隱藏時播放"), "true"),
                k if k.ends_with("Damping") => (t("Frequency, ratio", "頻率、阻尼比"), "4, 0.5"),
                _ => (t("Formula", "函式"), "time"),
            };
            ui.push_id(*key, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("{label} · {key}"));
                    if matches!(*key, "TextureOverride" | "PlayOnShow" | "PlayOnHide") {
                        let options = if *key == "TextureOverride" {
                            ["None", "Timetable"]
                        } else {
                            ["true", "false"]
                        };
                        egui::ComboBox::from_id_salt("choice")
                            .selected_text(if v.is_empty() { hint } else { v.as_str() })
                            .show_ui(ui, |ui| {
                                for option in options {
                                    ui.selectable_value(v, option.to_owned(), option);
                                }
                            });
                    } else {
                        ui.add(
                            egui::TextEdit::singleline(v)
                                .desired_width(f32::INFINITY)
                                .hint_text(hint),
                        );
                    }
                });
                if *key == "FileNames" && single && !v.is_empty() {
                    ui.colored_label(
                        egui::Color32::GOLD,
                        t(
                            "FileName takes priority over FileNames.",
                            "FileName 會優先於 FileNames。",
                        ),
                    );
                }
            });
        }
    }

    fn formula_panel(
        &mut self,
        ui: &mut egui::Ui,
        l: Locale,
        o: &ObjectBlock,
        bench: &Bench,
    ) -> bool {
        let t = |en, zh| tr(l, en, zh);
        ui.horizontal(|ui| {
            ui.strong(t("Formula", "函式"));
            ui.add_enabled_ui(!self.changed(o), |ui| {
                let mut key = self.key();
                egui::ComboBox::from_id_salt("animated-key")
                    .selected_text(key.key_name())
                    .width(228.)
                    .show_ui(ui, |ui| {
                        for k in Key::ALL {
                            let present = if o.function(k).is_some() { "● " } else { "" };
                            ui.selectable_value(&mut key, k, format!("{present}{k}"));
                        }
                    });
                if key != self.key() {
                    self.key = Some(key);
                    self.text = o.function_source(key).unwrap_or_default().to_owned();
                    self.validation = None;
                }
            });
        });
        let edit = ui.add(
            egui::TextEdit::multiline(&mut self.text)
                .font(egui::TextStyle::Monospace)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .hint_text("If[doors > 0.5, 1, 0]"),
        );
        if edit.changed() {
            self.validate(o);
        }
        if let Some(Err(err)) = &self.validation {
            let (column, excerpt) = error_location(&self.text, err);
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                format!(
                    "{} {} · {} {} · {}",
                    t("Byte", "位元組"),
                    err.position(),
                    t("Column", "欄"),
                    column,
                    err.message()
                ),
            );
            ui.label(
                egui::RichText::new(excerpt)
                    .monospace()
                    .color(egui::Color32::LIGHT_RED),
            );
        } else if let Some(f) = self
            .replacement(self.key())
            .or_else(|| o.function(self.key()))
        {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(t("Valid", "語法正確")).color(egui::Color32::LIGHT_GREEN),
                );
                ui.monospace(format!(
                    "= {:.5}",
                    f.evaluate(&sampled(
                        &bench
                            .context()
                            .with_variable("totalstates", o.states.len() as f64),
                        self.rate
                    ))
                ));
            });
        } else {
            ui.weak(t(
                "Enter an expression to preview it.",
                "輸入函式即可預覽效果。",
            ));
        }
        if self.key() == Key::TrackFollower {
            ui.weak(t(
                "Preview uses a straight track along +Z.",
                "預覽使用沿 +Z 軸延伸的直軌。",
            ));
        }
        edit.changed()
    }

    fn state_panel(&mut self, ui: &mut egui::Ui, l: Locale, o: &ObjectBlock, node: &Node) -> bool {
        let t = |en, zh| tr(l, en, zh);
        let was_forced = self.forced;
        let old_rate = self.rate;
        ui.horizontal_wrapped(|ui| {
            ui.strong(t("Preview", "預覽狀態"));
            let label = self
                .forced
                .map(|s| format!("#{s}"))
                .unwrap_or_else(|| t("Automatic", "自動").into());
            egui::ComboBox::from_id_salt("animated-state")
                .selected_text(label)
                .width(104.)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.forced, None, t("Automatic", "自動"));
                    for (i, name) in o.states.iter().enumerate() {
                        ui.selectable_value(&mut self.forced, Some(i), format!("#{i}  {name}"));
                    }
                });
            ui.label(t("Refresh", "更新間隔"))
                .on_hover_text("RefreshRate");
            ui.add(
                egui::DragValue::new(&mut self.rate)
                    .range(0.0..=f64::MAX)
                    .speed(0.01)
                    .suffix(" s"),
            );
        });
        ui.horizontal(|ui| {
            ui.strong(format!(
                "{} ({})",
                t("State meshes", "狀態網格"),
                self.states.len()
            ));
            if ui.button(t("+ Add state", "＋ 新增狀態")).clicked() {
                self.states.push(String::new());
            }
        });
        let mut remove = None;
        egui::ScrollArea::vertical()
            .id_salt("state-meshes")
            .auto_shrink([false, true])
            .max_height(4. * ui.spacing().interact_size.y + 3. * ui.spacing().item_spacing.y)
            .show(ui, |ui| {
                for (i, name) in self.states.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        let same = o.states.get(i) == Some(name);
                        let label = format!("#{i}");
                        let state = ui.add_enabled(
                            same,
                            egui::Button::selectable(self.forced == Some(i), label),
                        );
                        if state.clicked() {
                            self.forced = Some(i);
                        }
                        let mut hint = t("Preview this state", "預覽此狀態").to_owned();
                        if let Some(Source::Mesh(p)) = node.sources.get(i) {
                            hint.push('\n');
                            hint.push_str(&p.display().to_string());
                        }
                        state.on_hover_text(hint);
                        ui.add(
                            egui::TextEdit::singleline(name)
                                .hint_text("mesh.csv")
                                .desired_width((ui.available_width() - 82.).max(50.)),
                        );
                        if ui.button(t("Remove", "移除")).clicked() {
                            remove = Some(i);
                        }
                    });
                }
            });
        if let Some(i) = remove {
            self.states.remove(i);
        }
        was_forced != self.forced || old_rate != self.rate
    }
}
impl Bench {
    fn panel(&mut self, ui: &mut egui::Ui, l: Locale) -> bool {
        let t = |en, zh| tr(l, en, zh);
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.strong(t("Animation test bench", "動畫測試台"));
            ui.toggle_value(&mut self.playing, t("Play time", "播放時間"));
            if ui.button(t("Reset all", "全部重設")).clicked() {
                *self = Self::default();
                changed = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label(t("Time", "時間"));
            changed |= ui
                .add(
                    egui::DragValue::new(&mut self.time)
                        .speed(0.1)
                        .range(0.0..=f64::MAX)
                        .suffix(" s"),
                )
                .changed();
            if ui.button(t("Reset", "重設")).clicked() {
                self.time = 0.;
                changed = true;
            }
        });
        if self.names.is_empty() {
            ui.weak(t(
                "Variables appear here as you type.",
                "輸入函式後，相關變數會在此顯示。",
            ));
        }
        for name in &self.names {
            let (min, max, unit) = match name.as_str() {
                "leftdoors" | "rightdoors" | "doors" | "leftdoorstarget" | "rightdoorstarget" => {
                    (0., 1., "")
                }
                "section" => (0., 12., ""),
                "speed" | "speedometer" => (-70., 70., " m/s"),
                "distance" | "trackdistance" | "distancenextstation" => (-1000., 1000., " m"),
                _ if name.starts_with("pluginstate") => (0., 255., ""),
                _ => (-100., 100., ""),
            };
            // A subscript can change every frame. Only retain manual overrides.
            let previous = self.values.get(name).copied().unwrap_or_default();
            let mut value = previous;
            ui.horizontal_wrapped(|ui| {
                ui.monospace(name);
                ui.add(
                    egui::Slider::new(&mut value, min..=max)
                        .suffix(unit)
                        .clamping(egui::SliderClamping::Never),
                );
                if ui.button(t("Reset", "重設")).clicked() {
                    value = 0.;
                }
            });
            if value != previous {
                if value == 0. {
                    self.values.remove(name);
                } else {
                    self.values.insert(name.clone(), value);
                }
                changed = true;
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn set_formula(editor: &mut AnimationEditor, key: Key, text: &str) -> Result<()> {
        editor.bind(Some(key));
        editor.draft.text = text.into();
        let o = editor.nodes[editor.current.selected]
            .block
            .as_object()
            .context("object")?;
        editor.draft.validate(o);
        editor.evaluate();
        editor.apply()
    }

    #[test]
    fn assembly_lh_directions_uv_state_override_and_nested_include() -> Result<()> {
        let dir = tempfile::tempdir()?;
        for name in ["one.csv", "two.csv"] {
            fs::write(dir.path().join(name), "")?;
        }
        fs::write(
            dir.path().join("child.animated"),
            "[Include]\nparent.animated\n[Object]\nPosition=0,3,0\nStates=one.csv",
        )?;
        let path = dir.path().join("parent.animated");
        let src = concat!(
            "[Include]\nPosition = 1, 2, 3\nchild.animated\n",
            "[Object]\nStates = one.csv, two.csv\nPosition = 4, 5, 6\n",
            "StateFunction = If[doors > 0.5, 1, 0]\n",
            "TranslateXDirection = 0,0,1\nTranslateXFunction = doors * 2\n",
            "TranslateYFunction = 1\nTranslateZFunction = 3\n",
            "RotateXDirection = 0,1,0\nRotateXFunction = pi / 2\n",
            "RotateYFunction = 0\nRotateZFunction = 0\n",
            "TextureShiftXDirection = 0,1\nTextureShiftXFunction = -0.25\n",
            "TextureShiftYDirection = 1,0\nTextureShiftYFunction = 1.5\n",
            "TrackFollowerFunction = 10"
        );
        fs::write(&path, src)?;
        let mut editor = AnimationEditor::open(&path)?;
        assert_eq!(editor.preview_selected(), [false, true]);
        let parts = editor.preview();
        assert_eq!(parts[0].1.w_axis.truncate(), DVec3::new(1., 5., 3.));
        assert!(parts[1].0.ends_with("one.csv"));
        assert_eq!(parts[1].2, [0.5, 0.75]);
        assert!(parts[1].1.transform_vector3(DVec3::Z).distance(DVec3::X) < 1e-9);
        editor.bench.values.insert("doors".into(), 1.);
        editor.evaluate();
        assert!(editor.parts[1].0.ends_with("two.csv"));
        assert_eq!(editor.parts[1].1.w_axis.truncate(), DVec3::new(4., 6., 21.));
        editor.draft.forced = Some(0);
        editor.evaluate();
        assert!(editor.parts[1].0.ends_with("one.csv"));
        assert_eq!(
            editor.summary()["blocks"][1]["functions"]
                .as_object()
                .context("functions")?
                .len(),
            10
        );
        assert_eq!(editor.bytes()?, src.as_bytes());
        editor.current.selected = 0;
        editor.bind(None);
        editor.set_position(DVec3::ZERO)?;
        assert_eq!(editor.preview_selected(), [true, false]);
        assert_eq!(editor.parts[0].1.w_axis.truncate(), DVec3::Y * 3.);
        editor.undo();
        assert_eq!(editor.bytes()?, src.as_bytes());
        Ok(())
    }

    #[test]
    fn invalid_formula_has_an_exact_pointer_and_does_not_modify_source() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("sample.animated");
        let src = concat!(
            "; keep\r\n[Object]\r\nPosition = 1,2,3\r\nStates=one.csv ; states\n",
            "StateFunctionRPN = 10 20 +\nTranslateXScript = script.cs\r\n",
            "rOtAtEyFuNcTiOn = 1 ; keep me\r\n",
            "[Sound]\nFileName = 样本.wav\n[StateChangeSound]\nPitch = 1"
        );
        let utf16 = |s: &str| {
            [255, 254]
                .into_iter()
                .chain(s.encode_utf16().flat_map(u16::to_le_bytes))
                .collect::<Vec<_>>()
        };
        fs::write(&path, utf16(src))?;
        let mut editor = AnimationEditor::open(&path)?;
        assert!(set_formula(&mut editor, Key::RotateY, "doors\u{3000}+ )").is_err());
        let err = editor
            .draft
            .validation
            .as_ref()
            .and_then(|v| v.as_ref().err())
            .context("syntax")?;
        assert_eq!(err.position(), 10);
        assert_eq!(error_location(&editor.draft.text, err).0, 9);
        assert!(editor.pending() && !editor.dirty());
        assert!(editor.set_position(DVec3::ZERO).is_err());
        assert_eq!(editor.current.doc.render_bytes()?, utf16(src));
        set_formula(&mut editor, Key::RotateY, "time / 2")?;
        assert_eq!(
            editor.bytes()?,
            utf16(&src.replace(" = 1 ;", " = time / 2 ;"))
        );
        editor.draft.states = vec!["first.b3d".into(), "on.x".into()];
        editor.draft.rate = 0.25;
        editor.apply()?;
        assert!(editor
            .current
            .doc
            .render()
            .contains("States=first.b3d, on.x ; states"));
        assert_eq!(editor.object().context("object")?.refresh_rate, 0.25);
        editor.undo();
        editor.undo();
        assert_eq!(editor.bytes()?, utf16(src));
        assert!(!editor.dirty());
        editor.redo();
        assert!(editor.dirty());
        editor.mark_saved();
        assert!(!editor.dirty());
        assert_eq!(fs::read(&path)?, utf16(src));
        Ok(())
    }

    #[test]
    fn test_bench_tracks_indexed_inputs_live_drafts_and_refresh_rate() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("variables.animated");
        let source = "[Object]\nStates=one.csv\nRefreshRate=0.25\nTranslateXFunction=doors[-1] + pluginstate[car] + time";
        fs::write(&path, source)?;
        fs::write(dir.path().join("one.csv"), "")?;
        let mut editor = AnimationEditor::open(&path)?;
        editor.bench.time = 1.23;
        editor.bench.values.insert("car".into(), 2.);
        editor.bench.values.insert("pluginstate[2]".into(), 5.);
        editor.bench.values.insert("doors[-1]".into(), 0.5);
        editor.evaluate();
        assert!(editor.bench.names.contains("doors[-1]"));
        assert!(editor.bench.names.contains("pluginstate[2]"));
        assert_eq!(editor.parts[0].1.w_axis.x, 6.5);
        editor.draft.text = "time * 7".into();
        let o = editor.nodes[0].block.as_object().context("object")?;
        editor.draft.validate(o);
        editor.evaluate();
        assert_eq!(editor.parts[0].1.w_axis.x, 7.);
        assert!(editor.bench.names.is_empty());
        editor.draft.text = "pluginstate[time * 10]".into();
        let o = editor.nodes[0].block.as_object().context("object")?;
        editor.draft.validate(o);
        editor.bench.values.insert("pluginstate[10]".into(), 4.);
        editor.evaluate();
        assert_eq!(
            editor.bench.names,
            BTreeSet::from(["pluginstate[10]".into()])
        );
        assert_eq!(editor.parts[0].1.w_axis.x, 4.);
        assert!(editor.pending() && !editor.dirty());
        assert_eq!(editor.current.doc.render(), source);
        Ok(())
    }

    #[test]
    fn inspecting_indexed_inputs_does_not_create_overrides() {
        let mut bench = Bench::default();
        bench.names.insert("pluginstate[45]".into());
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            bench.panel(ui, Locale::En);
        });
        assert!(bench.values.is_empty());
    }

    #[test]
    fn forced_preview_follows_position_history_until_the_state_changes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("hidden.animated");
        fs::write(&path, "[Object]\nStates=one.csv\nStateFunction=-1")?;
        fs::write(dir.path().join("one.csv"), "")?;
        let mut editor = AnimationEditor::open(&path)?;
        assert!(editor.parts.is_empty());
        editor.draft.forced = Some(0);
        editor.evaluate();
        editor.set_position(DVec3::Y)?;
        assert_eq!(editor.parts[0].1.w_axis.truncate(), DVec3::Y);
        editor.undo();
        assert_eq!(editor.parts[0].1.w_axis.truncate(), DVec3::ZERO);
        editor.redo();
        assert_eq!(editor.parts[0].1.w_axis.truncate(), DVec3::Y);
        editor.draft.states.clear();
        editor.apply()?;
        assert_eq!(editor.draft.forced, None);
        assert!(editor.parts.is_empty());
        Ok(())
    }

    #[test]
    fn add_sounds_at_the_correct_object_and_restore_source() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("signal.animated");
        let source = "[Object]\r\nStates = red.csv, green.csv\r\n[Object]\r\nStates = post.csv";
        fs::write(&path, source)?;
        let mut e = AnimationEditor::open(&path)?;
        e.sound_path = "stop.wav, go.wav".into();
        e.add_sound(true)?;
        assert_eq!(e.current.selected, 1);
        assert!(e
            .current
            .doc
            .render()
            .contains("[StateChangeSound]\r\nFileNames = stop.wav, go.wav\r\n[Object]"));
        e.sound_path = "whistle.wav".into();
        e.add_sound(false)?;
        assert!(e
            .current
            .doc
            .render()
            .ends_with("[Sound]\r\nFileName = whistle.wav\r\n"));
        e.undo();
        e.undo();
        assert_eq!(e.bytes()?, source.as_bytes());
        Ok(())
    }
    #[test]
    fn scaling_sound_and_metadata_preserve_legacy_keys_and_undo() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("test.animated");
        fs::write(temp.path().join("panel.csv"), "")?;
        let text="[Object]\r\nStates=panel.csv\r\nScaleXScript=custom.cs\r\n[Sound]\r\nFileName = train.wav\r\nVolume = 1 ; leave\r\n[StateChangeSound]\r\nPlayOnShow=true";
        fs::write(&path, text)?;
        let mut editor = AnimationEditor::open(&path)?;
        set_formula(&mut editor, Key::ScaleZ, "totalstates + 1")?;
        assert_eq!(editor.parts[0].1.transform_vector3(DVec3::Z), DVec3::Z * 2.);
        let field = |e: &mut AnimationEditor, k: &str, v: &str| -> Result<()> {
            e.draft
                .fields
                .iter_mut()
                .find(|(key, _, _)| *key == k)
                .context("field")?
                .2 = v.into();
            e.apply()
        };
        assert!(field(&mut editor, "Axles", "-1, 1").is_err());
        field(&mut editor, "Axles", "1, -1")?;
        field(&mut editor, "TextureOverride", "Timetable")?;
        field(&mut editor, "RotateZDamping", "2,0.5")?;
        editor.current.selected = 1;
        editor.bind(None);
        assert!(field(&mut editor, "Volume", "-3").is_err());
        field(&mut editor, "Volume", "0.75")?;
        editor.current.selected = 2;
        editor.bind(None);
        field(&mut editor, "PlayOnShow", "false")?;
        let changed = editor.current.doc.render();
        assert!(
            changed.ends_with("Volume = 0.75 ; leave\r\n[StateChangeSound]\r\nPlayOnShow=false")
        );
        assert!(changed.contains("ScaleXScript=custom.cs"));
        for _ in 0..6 {
            editor.undo();
        }
        assert_eq!(editor.bytes()?, text.as_bytes());
        Ok(())
    }
    #[test]
    fn assembly_history_limits_one_gizmo_commit_to_one_step() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("history.animated");
        fs::write(&path, b"[Object]\r\nPosition = 0, 0, 0 ; keep")?;
        let mut editor = AnimationEditor::open(&path)?;
        for i in 1..=65 {
            editor.set_position(DVec3::Z * f64::from(i))?;
        }
        for _ in 0..=64 {
            editor.undo();
        }
        assert_eq!(editor.position(), Some(DVec3::Z));
        editor.redo();
        assert_eq!(editor.position(), Some(DVec3::Z * 2.));
        editor.set_position(DVec3::Y)?;
        editor.redo();
        assert_eq!(editor.position(), Some(DVec3::Y));
        assert!(editor.current.doc.render().ends_with("0, 1, 0 ; keep"));
        Ok(())
    }
}
