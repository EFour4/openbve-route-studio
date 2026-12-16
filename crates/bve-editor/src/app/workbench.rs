//! Editing gestures and file actions share a single commit boundary.
use super::*;
use crate::{
    asset::{load_assets_blocking, AssetKey},
    edits,
    gizmo::{Gizmo, Interaction, Mode, Pointer},
    live,
    payload::Decoder,
    tools::Draft,
};
use bve_core::{
    AssetKind, CstNodeId, RouteCommandKind as K, SectionIndex, StructureKind, TrackPos,
};

#[derive(Default)]
pub(super) struct Workspace {
    pub current: Option<Draft>,
    pub discard: Option<(PathBuf, bool)>,
    handle_pressed: bool,
    transient: Vec<AssetKey>,
    closing: bool,
    allow_close: bool,
    pub(super) gizmo: Gizmo,
    decoder: Decoder,
    pub(super) preview: Option<(SectionIndex, u32)>,
    pub(super) colors: bool,
    pub(super) palette: bool,
    filter: String,
    pub(super) placing: Option<i64>,
    pub(super) diff: Option<Vec<String>>,
    pub(super) no_backup: bool,
    dirty_title: String,
}

impl LoadedRoute {
    pub(super) fn load_missing(&mut self, mut keys: Vec<AssetKey>) {
        keys.sort_unstable();
        keys.dedup();
        keys.retain(|k| {
            !self.library.assets.contains_key(k) && !self.library.failed.contains_key(k)
        });
        if keys.is_empty() {
            return;
        }
        for result in load_assets_blocking(&keys, &LoadContext::from_document(&self.history.doc)) {
            self.library.insert(result);
        }
    }
}
impl EditorApp {
    fn pending_timetable_draft(&self) -> bool {
        self.studio.table.pending_announcement() || self.studio.table.pending_service()
    }
    pub(super) fn is_dirty(&self) -> bool {
        self.route
            .as_ref()
            .is_some_and(|r| !r.history.dirty.is_empty() || self.pending_timetable_draft())
    }
    pub(super) fn dirty_label(&self, ui: &mut egui::Ui) {
        if let Some(r) = &self.route {
            if !r.history.dirty.is_empty() {
                ui.colored_label(egui::Color32::GOLD, r.history.names());
            }
        }
    }
    fn modal(&self) -> bool {
        self.browser.open
            || self.work.diff.is_some()
            || self.work.discard.is_some()
            || self.work.closing
    }
    pub(super) fn select_entity(&mut self) {
        self.work.current = self.route.as_ref().and_then(|r| {
            let e = r.scene.entity(self.selected?)?;
            if e.kind == EntityKind::Rail && !self.work.gizmo.handles {
                return None;
            }
            Draft::read(&r.history.doc, e.provenance.node?)
        });
    }
    fn node(&self) -> Option<CstNodeId> {
        self.work.current.as_ref().map(|v| v.node)
    }
    fn select_node(&mut self, node: Option<CstNodeId>) {
        let Some(r) = &self.route else { return };
        self.selected_hit = None;
        self.work.current = node.and_then(|n| Draft::read(&r.history.doc, n));
        self.selected = node.and_then(|n| {
            r.scene
                .entities
                .iter()
                .find(|e| e.provenance.node == Some(n))
                .map(|e| e.id)
        });
    }
    pub(super) fn present(&mut self, scene: RouteScene, node: Option<CstNodeId>) {
        let Some(r) = &mut self.route else { return };
        let keys = scene
            .asset_keys
            .iter()
            .filter(|k| !self.streaming || !r.scene.asset_keys.contains(k))
            .cloned()
            .collect();
        let expired = self
            .work
            .transient
            .drain(..)
            .chain(r.scene.asset_keys.iter().filter(|k| k.is_span()).cloned())
            .filter(|k| scene.asset_keys.binary_search(k).is_err())
            .collect::<Vec<_>>();
        self.renderer.retire(&expired);
        for k in expired {
            r.library.assets.remove(&k);
            r.library.failed.remove(&k);
        }
        self.renderer.invalidate_view();
        self.studio.live.invalidate();
        self.studio.refresh_traffic(&r.history);
        self.panels.rebuild(&scene);
        r.scene = scene;
        r.load_missing(keys);
        r.route_warnings = r.history.doc.index().warnings.clone();
        r.scene.refresh_bounds(&r.library);
        self.pick_stale = true;
        self.pick_index = None;
        self.work.preview = None;
        self.select_node(node);
    }
    pub(super) fn change(
        &mut self,
        edit: impl FnOnce(&mut RouteDocument) -> Result<Option<CstNodeId>>,
    ) -> Result<()> {
        let selection = self.node();
        let Some(r) = &mut self.route else {
            return Ok(());
        };
        let mut next = r.history.doc.clone();
        let node = edit(&mut next)?;
        let scene = RouteScene::build(&next)?;
        r.history.commit(next, selection)?;
        self.present(scene, node);
        Ok(())
    }
    pub(super) fn history_step(&mut self, redo: bool) -> Result<()> {
        let selection = self.node();
        if let Some(r) = &mut self.route {
            if let Some((scene, node)) = r.history.step(redo, selection)? {
                self.present(scene, node);
            }
        }
        Ok(())
    }
    fn reset_draft(&mut self) {
        self.work.gizmo.cancel();
        if let Some(r) = &self.route {
            if let Ok(scene) = RouteScene::build(&r.history.doc) {
                self.present(scene, self.node());
            }
        }
    }
    fn finish(&mut self) {
        let Some(d) = self.work.current.clone() else {
            return;
        };
        if self
            .route
            .as_ref()
            .and_then(|r| Draft::read(&r.history.doc, d.node))
            .as_ref()
            == Some(&d)
        {
            return;
        }
        if let Err(e) = self.change(|doc| d.apply(doc).map(Some)) {
            self.last_error = Some(format!("{e:#}"));
            self.reset_draft();
        }
    }
    fn update_draft(&mut self, old: Draft) {
        if let (Some(d), Some(r)) = (&self.work.current, &mut self.route) {
            if d == &old {
                return;
            }
            self.renderer.invalidate_view();
            self.studio.live.invalidate();
            self.panels.rows = None;
            if let Err(e) = live::preview(&mut r.scene, &r.history.doc, &old, d, &r.library) {
                self.last_error = Some(e.to_string());
                self.work.current = Some(old);
            }
            if self
                .work
                .current
                .as_ref()
                .is_some_and(|v| matches!(v.kind, K::Rail(_) | K::Curve(_) | K::Pitch(_)))
            {
                self.work.refresh_variants(r, &mut self.renderer);
            }
            if let Some(index) = &mut self.pick_index {
                self.panels.hover = None;
                index.refit(&r.scene, &r.library);
                self.pick_stale = false;
            } else {
                self.pick_stale = true;
            }
        }
    }
    pub(super) fn duplicate(&mut self) -> Result<()> {
        let Some(d) = self
            .work
            .current
            .clone()
            .filter(|d| matches!(d.kind, K::FreeObj(_)))
        else {
            return Ok(());
        };
        self.change(|doc| {
            let raw = doc
                .files()
                .find_map(|f| f.expr(d.node))
                .ok_or_else(|| anyhow!("CST"))?
                .raw();
            let call = bve_core::parse_invocation(raw).ok_or_else(|| anyhow!("FreeObj"))?;
            let copy = format!("Track.FreeObj{}", &raw[call.name_end..]);
            edits::insert(doc, d.pos, &copy).map(Some)
        })
    }
    pub(super) fn remove_selection(&mut self) -> Result<()> {
        let Some(d) = self
            .work
            .current
            .clone()
            .filter(|d| matches!(d.kind, K::FreeObj(_) | K::Beacon(_)))
        else {
            return Ok(());
        };
        self.change(|doc| {
            doc.delete_track_command(d.node)?;
            Ok(None)
        })
    }
    pub(super) fn place_at_hit(&mut self) {
        let Some(id) = self.work.placing else { return };
        if id >= 0 {
            if let Some(hit) = self.selected_hit.as_ref() {
                if let Some((p, raw, _)) = self.ghost_pose(hit, id) {
                    if let Err(e) = self.change(|d| edits::insert(d, p, &raw).map(Some)) {
                        self.last_error = Some(e.to_string());
                    }
                }
            }
            return;
        }
        let (Some(r), Some(hit)) = (&self.route, &self.selected_hit) else {
            return;
        };
        let Some(e) = r
            .scene
            .entity(hit.entity)
            .filter(|e| e.kind == EntityKind::Rail)
        else {
            return;
        };
        let rail = e.rail;
        let Some(frame) = r
            .scene
            .spline
            .attachment_frame(RailIndex(rail), TrackPos(e.track_pos))
        else {
            return;
        };
        let dz = frame
            .inverse()
            .transform_point3(hit.point)
            .z
            .clamp(0., r.scene.block_length - 1e-6);
        let pos = TrackPos((e.track_pos + dz).min(r.scene.extent));
        let raw = "Track.Beacon 0;-1;0;0".to_owned();
        self.work.placing = None;
        if let Err(e) = self.change(|doc| edits::insert(doc, pos, &raw).map(Some)) {
            self.last_error = Some(e.to_string());
        }
    }
    pub(super) fn edit_inspector(&mut self, ui: &mut egui::Ui) {
        let lang = Locale::current(ui);
        let Some(r) = &mut self.route else { return };
        let Some(d) = &mut self.work.current else {
            return;
        };
        let old = d.clone();
        let mut commit = false;
        let mut aspect = None;
        let height = ui.available_height() * 0.67;
        egui::ScrollArea::vertical()
            .id_salt("edit")
            .max_height(height)
            .show(ui, |ui| {
                ui.push_id(d.node.0, |ui| {
                    if matches!(d.kind, K::SigF(_) | K::Section(_)) {
                        if let Some(target) = d.target(&r.history.doc) {
                            if let Some(section) = r.history.doc.index().sections.get(target.0) {
                                let max = section
                                    .aspects
                                    .iter()
                                    .map(|v| v.0)
                                    .max()
                                    .unwrap_or(1)
                                    .max(1);
                                let mut value = self
                                    .work
                                    .preview
                                    .filter(|(i, _)| *i == target)
                                    .map_or(0, |(_, v)| v);
                                ui.strong(lang.tr("Live signal aspect"));
                                if ui.small_button(lang.tr("Reset")).clicked() {
                                    aspect = Some((target, 0));
                                }
                                if ui
                                    .add(
                                        egui::Slider::new(&mut value, 0..=max)
                                            .text(lang.tr("Aspect")),
                                    )
                                    .changed()
                                {
                                    aspect = Some((target, value));
                                }
                            }
                        } else {
                            ui.label(lang.tr("No governed section"));
                        }
                    }
                    commit = d.inspector(ui, &mut self.work.decoder);
                });
            });
        if let Some((i, v)) = aspect {
            self.renderer.invalidate_view();
            if let Some((prev, _)) = self.work.preview.filter(|(p, _)| *p != i) {
                live::aspect(&mut r.scene, r.history.doc.index(), prev, 0);
            }
            let keys = live::aspect(&mut r.scene, r.history.doc.index(), i, v);
            r.load_missing(keys);
            r.scene.refresh_bounds(&r.library);
            self.work.preview = Some((i, v));
            self.pick_stale = true;
        }
        if commit {
            self.finish();
        } else {
            self.update_draft(old);
        }
        ui.separator();
    }
    pub(super) fn edit_viewport(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        rect: egui::Rect,
        camera: CameraPose,
    ) -> bool {
        let disabled = self.modal();
        let Some(r) = &mut self.route else {
            return false;
        };
        let scene = &mut r.scene;
        scene.overlays.clear();
        live::links(
            scene,
            &r.history.doc,
            self.work.current.as_ref(),
            self.work.colors,
            self.settings.visibility.layers.signals_sections,
        );
        super::alignment::preview(scene, &self.studio.align);
        if self.studio.align.crossing() || self.studio.select || self.studio.objects.spline {
            return disabled;
        }
        if disabled {
            return true;
        }
        let (mouse, down, press) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.primary_down(),
                i.pointer.primary_pressed() && !i.modifiers.alt,
            )
        });
        if self.work.handle_pressed {
            self.work.handle_pressed = down;
            return true;
        }
        let p = mouse.unwrap_or(rect.min) - rect.min;
        let pointer = Pointer {
            camera,
            size: DVec2::new(rect.width().into(), rect.height().into()),
            mouse: DVec2::new(p.x.into(), p.y.into()),
            press: press && response.hovered() && self.work.placing.is_none(),
            down,
        };
        if self.block_drag(&pointer) {
            return true;
        }
        let Some(r) = &mut self.route else {
            return false;
        };
        let scene = &mut r.scene;
        match self
            .work
            .gizmo
            .interact(scene, &r.history.doc, self.work.current.as_ref(), pointer)
        {
            Interaction::None => false,
            Interaction::Begin => true,
            Interaction::Select(node) => {
                self.work.handle_pressed = down;
                self.select_node(Some(node));
                true
            }
            Interaction::Release(d) => {
                if let Some(old) = self.work.current.replace(*d) {
                    self.update_draft(old);
                }
                self.finish();
                true
            }
            Interaction::Update(d) => {
                if let Some(old) = self.work.current.replace(*d) {
                    self.update_draft(old);
                }
                true
            }
        }
    }

    pub(super) fn history_keys(&mut self, ui: &egui::Ui) {
        if self.modal()
            || self.work.gizmo.active()
            || self.route.is_none()
            || ui.ctx().egui_wants_keyboard_input()
        {
            return;
        }
        let step = ui.input(|i| {
            if !i.modifiers.command {
                None
            } else if i.key_pressed(egui::Key::Z) {
                Some(i.modifiers.shift)
            } else if i.key_pressed(egui::Key::Y) {
                Some(true)
            } else {
                None
            }
        });
        if let Some(redo) = step {
            if let Err(e) = self.history_step(redo) {
                self.last_error = Some(e.to_string());
            }
        }
    }
    pub(super) fn edit_toolbar(&mut self, ui: &mut egui::Ui) {
        if self.route.is_none() {
            return;
        }
        let keys = !self.modal() && !ui.ctx().egui_wants_keyboard_input();
        let shortcut = |k| keys && ui.input(|i| i.modifiers.command && i.key_pressed(k));
        use egui::Key;
        let duplicate = shortcut(Key::D);
        let delete = keys && ui.input(|i| i.key_pressed(Key::Delete));
        let save = shortcut(Key::S);
        if keys && ui.input(|i| i.key_pressed(Key::Escape)) {
            if self.work.gizmo.active() {
                self.reset_draft();
            } else {
                self.work.placing = None;
                self.select_node(None);
            }
        }
        let enabled = !self.modal() && !self.work.gizmo.active();
        let hot = keys && ui.input(|i| !i.modifiers.command && !i.pointer.secondary_down());
        if keys && ui.input(|i| !i.pointer.secondary_down() && i.key_pressed(Key::Q)) {
            self.workspace(0);
        }
        for (key, mode) in [
            (Key::W, Mode::Translate),
            (Key::E, Mode::Rotate),
            (Key::G, Mode::Slide),
        ] {
            if hot && ui.input(|i| i.key_pressed(key)) {
                if self.studio.align.crossing()
                    || self.studio.page == 1
                    || self.studio.objects.spline
                    || self.work.placing.is_some()
                {
                    self.workspace(0)
                }
                self.studio.select = false;
                self.work.gizmo.mode = mode
            }
        }
        if !enabled {
            return;
        }
        let result = if duplicate {
            self.duplicate()
        } else if delete {
            self.remove_selection()
        } else {
            Ok(())
        };
        if let Err(e) = result {
            self.last_error = Some(e.to_string());
        }
        if save {
            self.work.diff = self.route.as_ref().map(|r| r.history.diff());
        }
    }

    pub(super) fn edit_dialogs(&mut self, ctx: &egui::Context) {
        let lang = self.locale;
        let pending = self.pending_timetable_draft();
        let Some(r) = &mut self.route else { return };
        let name = r
            .scene
            .route_path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let title = format!(
            "{} — {name} {}",
            lang.tr("openBVE Route Studio"),
            r.history.names()
        );
        if title != self.work.dirty_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.work.dirty_title = title;
        }
        if (!r.history.dirty.is_empty() || pending)
            && !self.work.allow_close
            && ctx.input(|i| i.viewport().close_requested())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.work.closing = true;
        }
        if self.work.palette {
            let mut choice = None;
            let mut inspect = None;
            egui::Window::new(lang.tr("Asset palette"))
                .open(&mut self.work.palette)
                .default_width(360.)
                .show(ctx, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.work.filter)
                            .hint_text(lang.tr("Filter label, raw command, asset path…")),
                    );
                    let b = &mut self.studio.objects;
                    ui.horizontal(|ui| {
                        if ui.button(tr(lang, "Import…", "匯入…")).clicked() {
                            b.import = true;
                        }
                        if ui
                            .button(tr(lang, "Browse Object…", "瀏覽物件庫…"))
                            .clicked()
                        {
                            if let Some(p) = rfd::FileDialog::new()
                                .set_directory(&b.root)
                                .add_filter("openBVE", &["b3d", "csv", "x", "obj", "animated"])
                                .pick_file()
                            {
                                // Native pickers can omit the Windows verbatim prefix.
                                let chosen = p.canonicalize();
                                let root = b.root.canonicalize();
                                if let (Ok(file), Ok(folder)) = (&chosen, &root) {
                                    if let Ok(rel) = file.strip_prefix(folder) {
                                        b.register = Some(b.root.join(rel));
                                    }
                                }
                                if b.register.is_some() {
                                    self.last_error = None;
                                } else {
                                    self.last_error = Some(
                                        tr(
                                            lang,
                                            "Choose a file under Object",
                                            "請選擇物件庫內的檔案",
                                        )
                                        .into(),
                                    )
                                }
                            }
                        }
                    });
                    ui.collapsing(tr(lang, "Object folders", "物件庫資料夾"), |ui| {
                        if b.browse != b.root && ui.button("↑ ..").clicked() {
                            b.browse.pop();
                        }
                        ui.small(b.browse.display().to_string());
                        egui::ScrollArea::vertical()
                            .id_salt("folders")
                            .max_height(180.)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if let Ok(files) = b.browse.read_dir() {
                                    for item in files.flatten() {
                                        let path = item.path();
                                        if path.is_dir() {
                                            if ui
                                                .button(format!(
                                                    "▸ {}",
                                                    item.file_name().to_string_lossy()
                                                ))
                                                .clicked()
                                            {
                                                b.browse = path
                                            }
                                        } else if path.extension().is_some_and(|e| {
                                            ["csv", "x", "b3d", "animated", "obj"]
                                                .iter()
                                                .any(|s| e.eq_ignore_ascii_case(s))
                                        }) {
                                            ui.horizontal(|ui| {
                                                if ui
                                                    .button("+")
                                                    .on_hover_text(tr(
                                                        lang,
                                                        "Register and place",
                                                        "登記並放置",
                                                    ))
                                                    .clicked()
                                                {
                                                    b.register = Some(path.clone())
                                                }
                                                if ui
                                                    .selectable_label(
                                                        false,
                                                        item.file_name().to_string_lossy(),
                                                    )
                                                    .clicked()
                                                {
                                                    inspect = Some(AssetKey::new(&path))
                                                }
                                            });
                                        }
                                    }
                                }
                            });
                    });
                    let search = self.work.filter.to_lowercase();
                    let entries = r
                        .history
                        .doc
                        .index()
                        .assets
                        .entries()
                        .iter()
                        .filter(|e| {
                            e.kind == AssetKind::Structure(StructureKind::FreeObj)
                                && (search.is_empty()
                                    || e.declared_path.to_lowercase().contains(&search)
                                    || e.index.to_string().contains(&search))
                        })
                        .collect::<Vec<_>>();
                    let mut groups = std::collections::BTreeMap::<String, Vec<_>>::new();
                    for e in entries {
                        let path = e.declared_path.replace('\\', "/");
                        let (dir, name) = path.rsplit_once('/').unwrap_or((".", path.as_str()));
                        let ty = name.rsplit_once('.').map_or("", |p| p.1);
                        groups.entry(format!("{dir}  ·  {ty}")).or_default().push(e);
                    }
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .max_height(390.)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            for (title, items) in groups {
                                egui::CollapsingHeader::new(format!("{title}  ({})", items.len()))
                                    .default_open(!search.is_empty())
                                    .show(ui, |ui| {
                                        for e in items {
                                            let key = AssetKey::new(&e.resolved_path);
                                            if ui
                                                .small_button(tr(
                                                    lang,
                                                    "Enter mesh editing (Tab)",
                                                    "進入網格編輯 (Tab)",
                                                ))
                                                .on_hover_text(
                                                    e.resolved_path.display().to_string(),
                                                )
                                                .clicked()
                                            {
                                                self.edit_asset = Some(e.resolved_path.clone());
                                            }
                                            let stats = r.library.stats(&key).map_or_else(
                                                || lang.tr("Load on placement").to_string(),
                                                |s| format!("{} V  {} △", s.vertices, s.triangles),
                                            );
                                            if ui
                                                .add_sized(
                                                    [ui.available_width(), 39.],
                                                    egui::Button::selectable(
                                                        false,
                                                        format!(
                                                            "#{}  {}\n{stats}",
                                                            e.index,
                                                            e.resolved_path
                                                                .file_name()
                                                                .unwrap_or_default()
                                                                .to_string_lossy()
                                                        ),
                                                    ),
                                                )
                                                .clicked()
                                            {
                                                choice = Some(e.index)
                                            }
                                        }
                                    });
                            }
                        });
                });
            if let Some(key) = inspect {
                self.studio.preview = Some(key.clone());
                r.load_missing(vec![key]);
            }
            if let Some(id) = choice {
                self.studio.align.phase = alignment::Step::Off;
                self.studio.objects.spline = false;
                self.work.placing = Some(id);
                self.studio.preview = r
                    .history
                    .doc
                    .index()
                    .assets
                    .get(AssetKind::Structure(StructureKind::FreeObj), id)
                    .map(|e| AssetKey::new(&e.resolved_path));
                self.work.palette = false;
            }
        }
        if let Some(diff) = &self.work.diff {
            let mut done = false;
            let mut switch = None;
            egui::Modal::new("save-preview".into()).show(ctx, |ui| {
                ui.set_width(630.);
                ui.heading(lang.tr("Review changes"));
                ui.label(r.scene.route_path.to_string_lossy());
                if diff.is_empty() {
                    ui.label(lang.tr("No changes"));
                }
                egui::ScrollArea::both().max_height(360.).show_rows(
                    ui,
                    20.,
                    diff.len(),
                    |ui, rows| {
                        for line in &diff[rows] {
                            let color = if line.starts_with('+') {
                                egui::Color32::LIGHT_GREEN
                            } else if line.starts_with('−') {
                                egui::Color32::LIGHT_RED
                            } else {
                                egui::Color32::GOLD
                            };
                            ui.label(egui::RichText::new(line).monospace().color(color));
                        }
                    },
                );
                let mut backup = !self.work.no_backup;
                ui.checkbox(&mut backup, lang.tr("Keep first .bak"));
                self.work.no_backup = !backup;
                if pending{
                    ui.colored_label(egui::Color32::GOLD,tr(lang,
                    "Unapplied timetable or announcement drafts stay in the editor. This save excludes them and keeps the current route open.",
                    "尚未套用的時間表或廣播草稿會保留在編輯器中。本次儲存不含草稿，亦不會切換至副本。"));
                }else{
                    ui.checkbox(
                        &mut self.studio.switch_copy,
                        tr(
                            lang,
                            "Switch active route to saved copy",
                            "儲存後立即切換至此副本繼續編輯",
                        ),
                    );
                }
                let locked = self.studio.prefs.protect
                    && r.history
                        .doc
                        .files()
                        .any(|f| edits::check_destination(f.path()).is_err());
                let unlock = locked
                    && !diff.is_empty()
                    && ui
                        .button(tr(
                            lang,
                            "Unlock & Overwrite with .bak",
                            "解除唯讀保護並原地儲存（自動建立 .bak 備份）",
                        ))
                        .clicked();
                ui.horizontal(|ui| {
                    let overwrite = ui
                        .add_enabled(
                            !locked && !diff.is_empty(),
                            egui::Button::new(lang.tr("Save")),
                        )
                        .clicked();
                    let copy = if ui
                        .button(lang.tr("Save a copy…"))
                        .on_hover_text(lang.tr("New package folder"))
                        .clicked()
                    {
                        rfd::FileDialog::new()
                            .set_title(lang.tr("New package folder"))
                            .set_file_name("Route-copy")
                            .save_file()
                    } else {
                        None
                    };
                    if unlock || overwrite || copy.is_some() {
                        match r.history.save_reviewed(
                            copy.as_deref(),
                            backup || unlock,
                            self.studio.prefs.protect && !unlock,
                        ) {
                            Ok(()) => {
                                done = true;
                                if self.studio.switch_copy && !pending {
                                    switch = copy.as_ref().map(|p| {
                                        p.join(r.scene.route_path.file_name().unwrap_or_default())
                                    });
                                }
                                self.last_error = copy.map(|p| {
                                    format!("{} • {}", lang.tr("Exported copy"), p.display())
                                });
                            }
                            Err(e) => {
                                self.last_error = Some(format!("{e:#}"));
                                done = true;
                            }
                        }
                    }
                    done |= ui.button(lang.tr("Cancel")).clicked();
                });
            });
            if done {
                self.work.diff = None;
                if let Some(path) = switch {
                    self.studio.copy_root = r
                        .history
                        .doc
                        .asset_roots()
                        .object_roots()
                        .first()
                        .map(|p| (path.clone(), p.clone()));
                    let dirty = std::mem::take(&mut r.history.dirty);
                    if let Err(e) = self.load_route(&path, true) {
                        if let Some(r) = self.route.as_mut() {
                            r.history.dirty = dirty;
                        }
                        self.last_error = Some(e.to_string());
                    }
                }
            }
        } else if self.work.closing || self.work.discard.is_some() {
            let mut discard = false;
            egui::Modal::new("discard".into()).show(ctx, |ui| {
                ui.heading(lang.tr("Discard unsaved changes?"));
                if pending {
                    ui.colored_label(
                        egui::Color32::GOLD,
                        tr(
                            lang,
                            "This will also discard unapplied timetable or announcement drafts.",
                            "尚未套用的時間表或廣播草稿也會一併捨棄。",
                        ),
                    );
                }
                ui.label(r.history.names());
                ui.horizontal(|ui| {
                    if ui.button(lang.tr("Cancel")).clicked() {
                        self.work.closing = false;
                        self.work.discard = None;
                    }
                    discard = ui.button(lang.tr("Discard")).clicked();
                });
            });
            if discard {
                if self.work.closing {
                    self.work.allow_close = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else if let Some((path, preserve)) = self.work.discard.take() {
                    // The user confirmed discard. Keep the original history and
                    // drafts intact until the replacement route loads successfully.
                    if let Err(e) = self.read_route(&path, preserve) {
                        logging::record(
                            Level::Error,
                            "route",
                            format!("{}: {e:#}", path.display()),
                        );
                        self.last_error = Some(e.to_string());
                    }
                }
            }
        }
    }
}

impl Workspace {
    pub(super) fn refresh_variants(&mut self, r: &mut LoadedRoute, renderer: &mut RouteRenderer) {
        let mut transient = r
            .scene
            .placements
            .iter()
            .filter(|p| r.scene.asset_keys.binary_search(&p.asset).is_err())
            .map(|p| p.asset.clone())
            .collect::<Vec<_>>();
        transient.sort();
        transient.dedup();
        let expired = self
            .transient
            .drain(..)
            .filter(|k| transient.binary_search(k).is_err())
            .collect::<Vec<_>>();
        renderer.retire(&expired);
        for k in expired {
            r.library.assets.remove(&k);
            r.library.failed.remove(&k);
        }
        r.load_missing(transient.clone());
        if !transient.is_empty() {
            r.scene.refresh_bounds(&r.library);
        }
        self.transient = transient;
    }
}
