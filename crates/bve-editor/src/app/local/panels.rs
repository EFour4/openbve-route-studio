//! Local tools, staged save review and independent document shortcuts.
use super::*;
use egui::{vec2, Modifiers, Stroke, Ui};

#[derive(Clone, Copy)]
enum Action {
    Exit,
    Save,
    Copy,
    Replace,
    Undo,
    Redo,
    Select(Mode),
    Transform(Tool),
    All(bool),
    Cancel,
}
use Action::*;

fn modes(l: Locale) -> [(Mode, &'static str, &'static str); 3] {
    [
        (
            Mode::Vertex,
            tr(l, "Vertex (1)", "頂點 (1)"),
            tr(l, "1 · Pick individual vertices", "1 · 點選個別頂點"),
        ),
        (
            Mode::Face,
            tr(l, "Face (2)", "面 (2)"),
            tr(l, "2 · Pick the closest polygon", "2 · 選取最接近的面"),
        ),
        (
            Mode::Batch,
            tr(l, "Submesh (3)", "子網格 (3)"),
            tr(
                l,
                "3 · Pick all faces sharing a material batch",
                "3 · 選取同一材質批次的所有面",
            ),
        ),
    ]
}
fn button(ui: &mut Ui, action: Action, active: bool, label: &str, hint: &str) -> bool {
    tool_button(ui, action, active, label, hint, false)
}
fn tool_button(
    ui: &mut Ui,
    action: Action,
    active: bool,
    label: &str,
    hint: &str,
    compact: bool,
) -> bool {
    let r = if compact {
        ui.add_sized(
            [ui.available_width(), 36.],
            egui::Button::new("").selected(active),
        )
    } else {
        ui.add(
            egui::Button::new(format!("      {label}"))
                .selected(active)
                .min_size(vec2(0., 27.)),
        )
    };
    let p = ui.painter();
    let center = if compact {
        r.rect.center()
    } else {
        r.rect.left_center() + vec2(12., 0.)
    };
    let stroke = Stroke::new(1.5, Color32::from_rgb(133, 216, 249));
    let at = |x, y| center + vec2(x, y);
    let line = |v: &[(i8, i8)]| {
        p.add(egui::Shape::line(
            v.iter().map(|&(x, y)| at(x.into(), y.into())).collect(),
            stroke,
        ));
    };
    match action {
        Select(Mode::Vertex) => {
            p.circle_filled(center, 4., stroke.color);
        }
        Select(Mode::Face) => line(&[(-6, 5), (0, -6), (6, 5), (-6, 5)]),
        Transform(Tool::Rotate) => {
            p.circle_stroke(center, 6., stroke);
            line(&[(1, 0), (6, -1), (6, -6)]);
        }
        Transform(Tool::Scale) => {
            line(&[(-6, 6), (6, -6), (6, 0)]);
            line(&[(0, -6), (6, -6)]);
            line(&[(-6, 0), (-6, 6), (0, 6)]);
        }
        Transform(Tool::Translate) => {
            line(&[(-6, 0), (6, 0), (3, -3)]);
            line(&[(0, 6), (0, -6), (-3, -3)]);
        }
        Undo | Exit => {
            line(&[(6, 4), (6, 0), (-6, 0), (-2, 4)]);
            line(&[(-6, 0), (-2, -4)]);
        }
        Redo => {
            line(&[(-6, 4), (-6, 0), (6, 0), (2, 4)]);
            line(&[(6, 0), (2, -4)]);
        }
        Cancel | All(false) => {
            line(&[(-5, -5), (5, 5)]);
            line(&[(-5, 5), (5, -5)]);
        }
        Save | Copy | Replace => {
            line(&[(-6, 1), (-6, 6), (6, 6), (6, 1)]);
            line(&[(0, -6), (0, 2), (-4, -2)]);
            line(&[(0, 2), (4, -2)]);
        }
        _ => {
            line(&[(0, -7), (6, -3), (6, 3), (0, 7), (-6, 3), (-6, -3), (0, -7)]);
            line(&[(-6, -3), (0, 0), (6, -3)]);
            line(&[(0, 0), (0, 7)]);
        }
    }
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, active, label));
    r.on_hover_ui(|ui| {
        ui.strong(label);
        ui.label(hint);
    })
    .clicked()
}
fn shortcuts(ctx: &egui::Context) -> Option<Action> {
    if ctx.text_edit_focused() {
        return None;
    }
    ctx.input_mut(|i| {
        for (mods, key, action) in [
            (Modifiers::COMMAND | Modifiers::SHIFT, Key::Z, Redo),
            (Modifiers::COMMAND | Modifiers::SHIFT, Key::S, Copy),
            (Modifiers::COMMAND, Key::S, Save),
            (Modifiers::COMMAND, Key::Z, Undo),
            (Modifiers::COMMAND, Key::Y, Redo),
            (Modifiers::COMMAND, Key::A, All(true)),
            (Modifiers::ALT, Key::A, All(false)),
            (Modifiers::NONE, Key::Tab, Exit),
            (Modifiers::NONE, Key::Escape, Cancel),
            (Modifiers::NONE, Key::Num1, Select(Mode::Vertex)),
            (Modifiers::NONE, Key::Num2, Select(Mode::Face)),
            (Modifiers::NONE, Key::Num3, Select(Mode::Batch)),
            (Modifiers::NONE, Key::W, Transform(Tool::Translate)),
            (Modifiers::NONE, Key::E, Transform(Tool::Rotate)),
            (Modifiers::NONE, Key::R, Transform(Tool::Scale)),
        ] {
            if consume_shortcut(i, mods, key) {
                return Some(action);
            }
        }
        None
    })
}

impl Editor {
    fn act(&mut self, a: Action, l: Locale) -> Result<()> {
        if self.gesture.is_some() && !matches!(a, Cancel | Exit) {
            return Ok(());
        }
        if self.pending() && matches!(a, Select(_) | All(_) | Save | Copy | Replace | Undo | Redo) {
            self.message = Some(
                tr(
                    l,
                    "Apply or reset the edited field first.",
                    "請先套用或重設正在編輯的欄位。",
                )
                .to_owned(),
            );
            return Ok(());
        }
        let mesh = matches!(self.doc, Document::Mesh(_));
        match a {
            Exit => {
                self.cancel_drag();
                self.leaving = true;
            }
            Cancel => {
                self.cancel_drag();
                self.message = None;
            }
            Undo | Redo => self.step(matches!(a, Redo)),
            Transform(tool) if mesh || tool == Tool::Translate => self.tool = tool,
            Select(mode) if self.mode != mode => {
                self.mode = mode;
                if let Document::Mesh(m) = &mut self.doc {
                    m.selection.clear();
                }
            }
            All(all) => {
                if let Document::Mesh(m) = &mut self.doc {
                    m.fill_selection(self.mode, all);
                }
            }
            Save => self.review(self.path.clone(), false)?,
            Copy | Replace => {
                let mut dialog =
                    rfd::FileDialog::new().set_title(tr(l, "Save new asset", "另存新物件"));
                if let Some(dir) = self.path.parent() {
                    dialog = dialog.set_directory(dir);
                }
                if mesh {
                    for (name, ext) in [
                        ("MeshBuilder", "csv"),
                        ("B3D", "b3d"),
                        ("Wavefront", "obj"),
                        ("DirectX", "x"),
                    ] {
                        dialog = dialog.add_filter(name, &[ext]);
                    }
                } else {
                    dialog = dialog.add_filter("Animated", &["animated"]);
                }
                if let Some(dst) = dialog.save_file() {
                    let dst = if dst.exists() {
                        dst.canonicalize()?
                    } else {
                        dst
                    };
                    ensure!(dst != self.path, "Choose another file / 請選擇其他檔案");
                    self.review(dst, matches!(a, Replace))?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn controls(
        &mut self,
        ui: &mut Ui,
        l: Locale,
        replace: bool,
        protect: bool,
        icon_only: &mut bool,
        action: &mut Option<Action>,
    ) {
        let t = |a, b| tr(l, a, b);
        let mesh = matches!(self.doc, Document::Mesh(_));
        let compact = *icon_only;
        let commands = [
            (
                Exit,
                t("Route (Tab)", "返回路線 (Tab)"),
                t(
                    "Tab · Return to the original camera",
                    "Tab · 返回路線及原來的鏡頭",
                ),
            ),
            (
                Undo,
                t("Undo", "復原"),
                t("Ctrl+Z · Undo asset edit", "Ctrl+Z · 復原物件變更"),
            ),
            (
                Redo,
                t("Redo", "重做"),
                t("Ctrl+Y · Restore asset edit", "Ctrl+Y · 重做物件變更"),
            ),
            (
                Save,
                t("Save asset", "儲存物件"),
                t(
                    "Ctrl+S · Review edits to the shared source",
                    "Ctrl+S · 檢視共用來源的修改",
                ),
            ),
            (
                Copy,
                t("Save as…", "另存新物件…"),
                t(
                    "Write a copy and continue editing this source",
                    "儲存副本並繼續編輯目前來源",
                ),
            ),
            (
                Replace,
                t(
                    "Save new and replace placement…",
                    "另存為新物件並替換當前擺放…",
                ),
                t(
                    "Create a new structure and retarget only this FreeObj. Undo in Route mode.",
                    "建立結構並只替換此自由物件，返回路線後可復原。",
                ),
            ),
        ];
        egui::Panel::top("asset-tools").show(ui, |ui| {
            egui::ScrollArea::horizontal()
                .id_salt("asset-commands")
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.set_min_height(36.);
                        for (a, name, tip) in commands {
                            if matches!(a, Replace) && !replace {
                                continue;
                            }
                            if button(ui, a, false, name, tip) {
                                *action = Some(a);
                            }
                        }
                        ui.separator();
                        let name = self.path.file_name().unwrap_or_default().to_string_lossy();
                        ui.strong(format!("{}{name}", if self.dirty() { "* " } else { "" }))
                            .on_hover_text(self.path.display().to_string());
                        ui.weak(format!("{} {}", self.copies, t("placements", "個擺放")));
                        if protect && self.protected {
                            ui.colored_label(Color32::GOLD, t("Read only", "唯讀保護"));
                        }
                    })
                });
            egui::Frame::NONE
                .fill(Color32::from_rgb(25, 63, 78))
                .inner_margin(4.)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        if mesh {
                            for (mode, name, tip) in modes(l) {
                                if button(ui, Select(mode), self.mode == mode, name, tip) {
                                    *action = Some(Select(mode));
                                }
                            }
                        } else {
                            ui.strong(t("Animated assembly", "動畫組件與公式"));
                        }
                        ui.separator();
                        let prompt = if self.gesture.is_some() {
                            t("2/2 · Release to apply", "2/2 · 放開滑鼠套用")
                        } else if mesh {
                            t(
                                "1/2 · Click or box-select, then drag an axis",
                                "1/2 · 點選或框選，再拖曳座標軸",
                            )
                        } else {
                            t(
                                "1/2 · Choose an object, then drag an axis to move it",
                                "1/2 · 選擇組件，再拖曳座標軸移動位置",
                            )
                        };
                        ui.label(prompt);
                        if button(
                            ui,
                            Cancel,
                            false,
                            t("Cancel (Esc)", "取消 (Esc)"),
                            t("Esc · Cancel the current gesture", "Esc · 取消目前的操作"),
                        ) {
                            *action = Some(Cancel);
                        }
                        if compact {
                            ui.checkbox(&mut self.grid, t("Local grid", "本地格線"));
                            if mesh {
                                ui.checkbox(&mut self.wire, t("Wireframe", "線框"));
                            }
                        }
                    });
                });
        });
        egui::Panel::left("local-shelf")
            .exact_size(if compact { 52. } else { 158. })
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        studio::shelf_toggle(ui, l, icon_only);
                        if !compact {
                            ui.heading(t("Transform", "變換"));
                        }
                        for (tool, name, hint) in [
                            (
                                Tool::Translate,
                                t("Move (W)", "平移 (W)"),
                                t("W · Move along a local axis", "W · 沿本地軸移動"),
                            ),
                            (
                                Tool::Rotate,
                                t("Rotate (E)", "旋轉 (E)"),
                                t(
                                    "E · Rotate around the selection centre",
                                    "E · 繞選取中心旋轉",
                                ),
                            ),
                            (
                                Tool::Scale,
                                t("Scale (R)", "縮放 (R)"),
                                t("R · Scale about the selection centre", "R · 以選取中心縮放"),
                            ),
                        ] {
                            if !mesh && tool != Tool::Translate {
                                continue;
                            }
                            if tool_button(
                                ui,
                                Transform(tool),
                                self.tool == tool,
                                name,
                                hint,
                                compact,
                            ) {
                                *action = Some(Transform(tool));
                            }
                        }
                        if mesh {
                            ui.separator();
                            if !compact {
                                ui.heading(t("Selection", "選取"));
                            }
                            for (mode, name, tip) in modes(l) {
                                if tool_button(
                                    ui,
                                    Select(mode),
                                    self.mode == mode,
                                    name,
                                    tip,
                                    compact,
                                ) {
                                    *action = Some(Select(mode));
                                }
                            }
                            for (all, label, hint) in [
                                (
                                    true,
                                    t("Select all", "全選"),
                                    t(
                                        "Ctrl+A · Select all in current mode",
                                        "Ctrl+A · 全選目前類型",
                                    ),
                                ),
                                (
                                    false,
                                    t("Clear", "清除選取"),
                                    t("Alt+A · Clear selection", "Alt+A · 清除選取"),
                                ),
                            ] {
                                if tool_button(ui, All(all), false, label, hint, compact) {
                                    *action = Some(All(all));
                                }
                            }
                        }
                        ui.separator();
                        if compact {
                            return;
                        }
                        ui.heading(t("Overlays", "疊加層"));
                        ui.checkbox(&mut self.grid, t("Local grid", "本地格線"));
                        if mesh {
                            ui.checkbox(&mut self.wire, t("Wireframe", "線框"));
                        }
                    });
            });
        egui::Panel::right("asset-inspector")
            .resizable(true)
            .default_size(428.)
            .size_range(350.0..=720.)
            .show(ui, |ui| {
                ui.add_space(5.);
                if let Some(msg) = &self.message {
                    ui.colored_label(Color32::GOLD, msg);
                }
                ui.add_enabled_ui(
                    self.gesture.is_none() && self.review.is_none() && !self.leaving,
                    |ui| match &mut self.doc {
                        Document::Mesh(m) => m.panel(ui, l, &self.context),
                        Document::Animated(a) => a.panel(ui, l),
                    },
                );
            });
    }
}
impl EditorApp {
    pub(in crate::app) fn local_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let Some(ed) = &mut self.local else {
            return;
        };
        let l = self.locale;
        let t = |a, b| tr(l, a, b);
        let mut action = shortcuts(&ctx);
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            action = Some(Exit);
        }
        let modal = ed.review.is_some() || ed.leaving;
        let replace = self
            .route
            .as_ref()
            .and_then(|r| r.scene.entity(ed.entity?))
            .is_some_and(|e| e.kind == EntityKind::FreeObj && self.selected == ed.entity);
        egui::Panel::bottom("asset-status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(25.);
                ui.label(t(
                    "Alt + drag to orbit · Wheel to zoom · F to focus",
                    "Alt + 拖曳環繞 · 滾輪縮放 · F 聚焦",
                ));
                if matches!(ed.doc, Document::Mesh(_)) {
                    ui.label(t(
                        "Shift + click to toggle · Ctrl+A all · Alt+A clear",
                        "Shift + 點選切換 · Ctrl+A 全選 · Alt+A 清除",
                    ));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.monospace(format!(
                        "{:.3} km    {} {}    {:.0} FPS",
                        self.track_pos / 1000.,
                        t("Rail", "軌道"),
                        self.track_rail,
                        self.fps
                    ))
                });
            })
        });
        self.studio.tutorial.show(
            ui,
            l,
            match &ed.doc {
                Document::Mesh(_) => tutorial::Topic::Mesh,
                Document::Animated(_) => tutorial::Topic::Animation,
            },
        );
        ed.controls(
            ui,
            l,
            replace,
            self.studio.prefs.protect,
            &mut self.studio.prefs.icon_only,
            &mut action,
        );
        if !modal {
            if let Some(a) = action {
                if let Err(e) = ed.act(a, l) {
                    ed.message = Some(format!("{e:#}"));
                }
            }
        }
        // Builder dropdowns, primitive creation and history navigation can
        // all change the domain. A subsequent Shift-click must act on it.
        if let Document::Mesh(m) = &ed.doc {
            if m.selection.submeshes().next().is_some() {
                ed.mode = Mode::Batch;
            } else if m.selection.faces().next().is_some() {
                ed.mode = Mode::Face;
            } else if m.selection.vertices().next().is_some() {
                ed.mode = Mode::Vertex;
            }
        }
        let mut exit = ed.leaving && !ed.dirty();
        let mut publish = None;
        if let Some(r) = &ed.review {
            let mut cancel = matches!(action, Some(Cancel));
            egui::Modal::new("review-asset".into()).show(&ctx, |ui| {
                ui.set_width(660.);
                ui.heading(t("Review asset changes", "確認物件變更"));
                ui.label(r.destination.display().to_string());
                if r.replace {
                    ui.label(t(
                        "Only the selected FreeObj will change in route history.",
                        "路線歷史只會替換選取的自由物件。",
                    ));
                }
                egui::ScrollArea::both().max_height(350.).show(ui, |ui| {
                    for s in r.diff.lines() {
                        let color = match s.as_bytes().first() {
                            Some(b'+') => Color32::LIGHT_GREEN,
                            Some(b'-') => Color32::LIGHT_RED,
                            _ => Color32::WHITE,
                        };
                        ui.label(egui::RichText::new(s).monospace().color(color));
                    }
                });
                let protected = self.studio.prefs.protect
                    && crate::edits::check_destination(&r.destination).is_err();
                if protected {
                    ui.colored_label(
                        Color32::GOLD,
                        t(
                            "UserData is protected. Saving here changes your library.",
                            "UserData 受唯讀保護，在此儲存將修改共用物件庫。",
                        ),
                    );
                }
                ui.horizontal(|ui| {
                    cancel |= ui.button(t("Cancel (Esc)", "取消 (Esc)")).clicked();
                    let label = if protected {
                        t("Unlock once and save", "僅本次解除保護並儲存")
                    } else {
                        t("Confirm save", "確認儲存")
                    };
                    if ui
                        .add_enabled(!self.streaming, egui::Button::new(label))
                        .clicked()
                    {
                        publish = Some(protected || !self.studio.prefs.protect);
                    }
                });
            });
            if cancel {
                ed.review = None;
            }
        } else if ed.leaving && ed.dirty() {
            egui::Modal::new("discard-asset".into()).show(&ctx, |ui| {
                ui.heading(t("Unsaved asset edits", "物件變更尚未儲存"));
                ui.label(t(
                    "Return to the editor to save or review your changes.",
                    "可返回編輯器檢視變更或另存副本。",
                ));
                ui.horizontal(|ui| {
                    if ui
                        .button(t("Keep editing (Esc)", "繼續編輯 (Esc)"))
                        .clicked()
                        || matches!(action, Some(Cancel))
                    {
                        ed.leaving = false;
                    }
                    exit = ui
                        .button(t("Discard edits and exit", "捨棄變更並返回路線"))
                        .clicked();
                });
            });
        }
        if exit {
            self.leave_local();
            return;
        }
        if let Some(unlock) = publish {
            if let Err(e) = self.save_local(unlock) {
                self.last_error = Some(format!("{e:#}"));
                if let Some(ed) = &mut self.local {
                    ed.review = None;
                    ed.message = Some(format!("{e:#}"));
                }
            }
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.draw_viewport(ui));
    }
}
