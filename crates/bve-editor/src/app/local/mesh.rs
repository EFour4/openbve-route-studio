//! Static asset editing in native openBVE coordinates. One history record
//! represents a completed gesture, including the original builder selection.
use crate::app::{tr, Locale};
use crate::paths::LoadContext;
use bve_core::Meters;
use bve_formats::{BlendMode, GlowAttenuationMode, Material, Mesh, TextureImage};
use bve_mesh_ops::{self as ops, ProjectionAxis, Selection};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Vec2};
use glam::{DVec2, DVec3};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
};

const MAX_HISTORY: usize = 64;

struct Snapshot {
    mesh: Mesh,
    selection: Selection,
    state: u64,
}

pub(crate) struct MeshEditor {
    pub mesh: Mesh,
    pub selection: Selection,
    pub normals: bool,
    pub revision: u64,
    path: PathBuf,
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
    state: u64,
    saved: u64,
    card: UvCard,
    settings: Settings,
    message: Option<String>,
    editing_material: Option<usize>,
}

struct Settings {
    offset: DVec2,
    scale: DVec2,
    span: f64,
    size: DVec3,
    radius: f64,
    segments: u32,
    caps: bool,
    plane_two_sided: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            offset: DVec2::ZERO,
            scale: DVec2::ONE,
            span: 1.,
            size: DVec3::ONE,
            radius: 0.5,
            segments: 24,
            caps: true,
            plane_two_sided: true,
        }
    }
}

impl MeshEditor {
    pub fn new(path: &Path, mesh: Mesh) -> Self {
        let mut selection = Selection::new();
        if !mesh.is_empty() {
            selection.select_submesh(0);
        }
        Self {
            mesh,
            selection,
            normals: false,
            revision: 0,
            path: path.into(),
            undo: VecDeque::new(),
            redo: Vec::new(),
            state: 0,
            saved: 0,
            card: UvCard::default(),
            settings: Settings::default(),
            message: None,
            editing_material: None,
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.card
            .builder
            .and_then(|i| self.mesh.submeshes.get(i))
            .is_some_and(|s| {
                self.card.filename != s.material.daytime_texture.as_deref().unwrap_or_default()
            })
    }
    pub fn dirty(&self) -> bool {
        self.state != self.saved
    }
    pub fn mark_saved(&mut self) {
        self.saved = self.state;
        self.editing_material = None;
    }
    fn swap(&mut self, s: Snapshot) -> Snapshot {
        self.revision += 1;
        self.editing_material = None;
        self.card.pending_key = None;
        self.card.builder = None;
        self.message = None;
        Snapshot {
            mesh: std::mem::replace(&mut self.mesh, s.mesh),
            selection: std::mem::replace(&mut self.selection, s.selection),
            state: std::mem::replace(&mut self.state, s.state),
        }
    }
    pub fn undo(&mut self) {
        if let Some(s) = self.undo.pop_back() {
            let redo = self.swap(s);
            self.redo.push(redo);
        }
    }
    pub fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            let undo = self.swap(s);
            self.undo.push_back(undo);
        }
    }
    pub fn commit(&mut self, original: Mesh) {
        self.record(original, self.selection.clone());
    }
    fn record(&mut self, mesh: Mesh, selection: Selection) {
        self.editing_material = None;
        if mesh == self.mesh {
            return;
        }
        self.revision += 1;
        if let Err(err) = self.mesh.validate() {
            self.message = Some(err);
            self.mesh = mesh;
            self.selection = selection;
            return;
        }
        if self.undo.len() == MAX_HISTORY {
            self.undo.pop_front();
        }
        self.undo.push_back(Snapshot {
            mesh,
            selection,
            state: self.state,
        });
        self.redo.clear();
        self.state = self.revision;
        self.message = None;
    }
    fn edit(
        &mut self,
        op: impl FnOnce(&mut Mesh, &mut Selection) -> ops::Result<usize>,
        l: Locale,
    ) {
        let before = self.mesh.clone();
        let selection = self.selection.clone();
        match op(&mut self.mesh, &mut self.selection) {
            Ok(0) => {
                self.message = Some(
                    tr(
                        l,
                        "No matching geometry. Select a face or a whole builder.",
                        "沒有可編輯的幾何。請選取面或整個網格組。",
                    )
                    .into(),
                )
            }
            Ok(_) => self.record(before, selection),
            Err(e) => {
                self.mesh = before;
                self.selection = selection;
                self.message = Some(format!(
                    "{} · {e}",
                    tr(
                        l,
                        "Check the selection and input values",
                        "請檢查選取範圍及輸入數值"
                    )
                ));
            }
        }
    }
    fn append(&mut self, part: ops::Result<bve_formats::SubMesh>, l: Locale) {
        self.edit(
            |m, s| {
                let mut submesh = part?;
                submesh.provenance.builder_index = m
                    .submeshes
                    .iter()
                    .map(|s| s.provenance.builder_index)
                    .max()
                    .map_or(0, |i| i.saturating_add(1));
                s.clear();
                s.select_submesh(m.submeshes.len());
                m.submeshes.push(submesh);
                Ok(1)
            },
            l,
        );
    }
    fn material(&mut self, i: usize, mat: Material, dragging: bool) {
        if self.mesh.submeshes[i].material != mat {
            if self.editing_material == Some(i) {
                self.mesh.submeshes[i].material = mat;
                self.revision += 1;
                self.state = self.revision;
            } else {
                let before = self.mesh.clone();
                self.mesh.submeshes[i].material = mat;
                self.commit(before);
            }
            self.editing_material = dragging.then_some(i);
        }
        if !dragging {
            self.editing_material = None;
        }
    }
    fn active(&self) -> Option<usize> {
        self.selection
            .vertices()
            .next()
            .map(|v| v.submesh)
            .or_else(|| self.selection.faces().next().map(|f| f.submesh))
            .or_else(|| self.selection.submeshes().next())
            .filter(|&i| i < self.mesh.submeshes.len())
    }

    pub fn panel(&mut self, ui: &mut egui::Ui, l: Locale, context: &LoadContext) {
        let t = |a, b| tr(l, a, b);
        egui::ScrollArea::vertical()
            .id_salt("local-mesh-inspector")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.;
                ui.heading(t("Mesh inspector", "網格屬性"));
                let pending = self.pending();
                if pending {
                    ui.colored_label(
                        Color32::GOLD,
                        t(
                            "Apply or reset the day texture path below.",
                            "請在下方套用或重設日間貼圖路徑。",
                        ),
                    );
                }
                ui.add_enabled_ui(!pending, |ui| {
                    if !self.mesh.is_empty() {
                        let mut picked = self.active();
                        let label = |i: usize| {
                            let batch = &self.mesh.submeshes[i];
                            format!(
                                "#{}  {}  ·  {} {}",
                                i,
                                batch.name.as_deref().unwrap_or(t("Builder", "網格組")),
                                batch.faces.len(),
                                t("faces", "個面")
                            )
                        };
                        egui::ComboBox::from_id_salt("mesh-builder")
                            .width(ui.available_width())
                            .selected_text(
                                picked.map_or_else(
                                    || t("Select a builder", "選擇網格組").into(),
                                    label,
                                ),
                            )
                            .show_ui(ui, |ui| {
                                for i in 0..self.mesh.submeshes.len() {
                                    if ui.selectable_label(picked == Some(i), label(i)).clicked() {
                                        self.selection.clear();
                                        self.selection.select_submesh(i);
                                        picked = Some(i);
                                    }
                                }
                            });
                    }
                    ui.horizontal_wrapped(|ui| {
                        if tool(
                            ui,
                            Icon::Grid,
                            t("Select all", "全部選取"),
                            t("Select every mesh builder.", "選取物件內所有網格組。"),
                        ) {
                            self.selection.clear();
                            for i in 0..self.mesh.submeshes.len() {
                                self.selection.select_submesh(i);
                            }
                        }
                        if tool(
                            ui,
                            Icon::Clear,
                            t("Clear", "取消選取"),
                            t(
                                "Clear the current selection.",
                                "取消目前的面、頂點及網格組選取。",
                            ),
                        ) {
                            self.selection.clear();
                        }
                        ui.checkbox(&mut self.normals, t("Show normals", "顯示法線"))
                            .on_hover_text(t(
                                "Display face normals in the viewport.",
                                "在視口顯示面的法線方向。",
                            ));
                    });
                });
                if let Some(ref message) = self.message {
                    ui.colored_label(Color32::GOLD, message);
                }
                if let Some(i) = self.active() {
                    let s = &self.mesh.submeshes[i];
                    let mut mat = s.material.clone();
                    if self.card.builder != Some(i) {
                        self.card.builder = Some(i);
                        self.card.filename = mat.daytime_texture.clone().unwrap_or_default();
                        self.card.pending_key = None;
                    }
                    self.card.show(ui, l, &self.path, context, s, &mut mat);
                    if mat != s.material {
                        self.material(i, mat, false);
                    }
                }
                let has_selection = self.active().is_some();
                ui.add_enabled_ui(has_selection, |ui| {
                    egui::CollapsingHeader::new(t("Faces & normals", "面與法線"))
                        .default_open(true)
                        .show(ui, |ui| self.repair(ui, l));
                    egui::CollapsingHeader::new(t("UV mapping", "UV 貼圖座標"))
                        .default_open(true)
                        .show(ui, |ui| self.uv_ops(ui, l));
                    if let Some(i) = self.active() {
                        egui::CollapsingHeader::new(t("Builder material", "網格組材質"))
                            .show(ui, |ui| self.material_ui(ui, l, i));
                        egui::CollapsingHeader::new(t(
                            "CSV/B3D · lighting & signs",
                            "CSV/B3D · 光照與標牌",
                        ))
                        .show(ui, |ui| self.advanced_material(ui, l, i));
                    }
                });
                ui.add_enabled_ui(!self.pending(), |ui| {
                    egui::CollapsingHeader::new(t("Add geometry", "新增幾何圖形"))
                        .default_open(!has_selection)
                        .show(ui, |ui| self.primitives(ui, l))
                });
                if let Some(i) = self.active() {
                    let p = &self.mesh.submeshes[i].provenance;
                    if p.first_line > 0 {
                        ui.colored_label(
                            Color32::LIGHT_BLUE,
                            format!(
                                "{} #{} · {} {}–{}",
                                t("Source builder", "原始網格組"),
                                p.builder_index,
                                t("lines", "行號"),
                                p.first_line,
                                p.last_line
                            ),
                        );
                    }
                }
            });
    }
}

#[derive(Clone, Copy)]
enum Icon {
    Grid,
    Clear,
    Flip,
    Normal,
    Apply,
    Cube,
    Reset,
}
fn tool(ui: &mut egui::Ui, icon: Icon, label: &str, help: &str) -> bool {
    let response = ui.button(format!("     {label}"));
    let c = egui::pos2(response.rect.left() + 12., response.rect.center().y);
    let pen = egui::Stroke::new(1.4, ui.style().interact(&response).text_color());
    let p = ui.painter();
    let at = |x: f32, y: f32| c + egui::vec2(x, y);
    let line = |v: &[(f32, f32)]| {
        p.add(egui::Shape::line(
            v.iter().map(|&(x, y)| at(x, y)).collect(),
            pen,
        ));
    };
    match icon {
        Icon::Grid => {
            line(&[(-5., -5.), (5., -5.), (5., 5.), (-5., 5.), (-5., -5.)]);
            line(&[(-5., 0.), (5., 0.)]);
            line(&[(0., -5.), (0., 5.)]);
        }
        Icon::Clear => {
            line(&[(-4., -4.), (4., 4.)]);
            line(&[(4., -4.), (-4., 4.)]);
        }
        Icon::Flip => {
            line(&[(-5., -2.), (5., -2.), (2., -5.)]);
            line(&[(5., 2.), (-5., 2.), (-2., 5.)]);
        }
        Icon::Normal => {
            line(&[(-6., 4.), (6., 4.)]);
            line(&[(0., 4.), (0., -6.), (-3., -3.)]);
            line(&[(0., -6.), (3., -3.)]);
        }
        Icon::Apply => line(&[(-5., 0.), (-1., 4.), (5., -4.)]),
        Icon::Reset => {
            line(&[
                (-4., -2.),
                (0., -5.),
                (5., -2.),
                (5., 2.),
                (0., 5.),
                (-4., 3.),
            ]);
            line(&[(-4., -6.), (-4., -2.), (0., -2.)]);
        }
        Icon::Cube => {
            line(&[
                (0., -6.),
                (5., -3.),
                (5., 3.),
                (0., 6.),
                (-5., 3.),
                (-5., -3.),
                (0., -6.),
            ]);
            line(&[(-5., -3.), (0., 0.), (5., -3.)]);
            line(&[(0., 0.), (0., 6.)]);
        }
    }
    response.on_hover_text(help).clicked()
}

fn number(ui: &mut egui::Ui, label: &str, value: &mut f64, suffix: &str, default: f64, l: Locale) {
    ui.horizontal_wrapped(|ui| {
        ui.label(label);
        ui.add(
            egui::DragValue::new(value)
                .speed(0.02)
                .suffix(suffix)
                .range(-1000000.0..=1000000.0),
        );
        if tool(
            ui,
            Icon::Reset,
            tr(l, "Reset", "重設"),
            tr(
                l,
                "Restore this value to its default.",
                "將此數值還原為預設值。",
            ),
        ) {
            *value = default;
        }
    });
}

impl MeshEditor {
    fn repair(&mut self, ui: &mut egui::Ui, l: Locale) {
        let t = |a, b| tr(l, a, b);
        ui.horizontal_wrapped(|ui| {
            if tool(
                ui,
                Icon::Flip,
                t("Flip faces", "翻轉面"),
                t(
                    "Reverse winding and normals for selected faces.",
                    "反轉所選面的頂點順序及法線。",
                ),
            ) {
                self.edit(|m, s| ops::flip_faces(m, s), l);
            }
            if tool(
                ui,
                Icon::Normal,
                t("Rebuild normals", "重算法線"),
                t(
                    "Recalculate vertex normals from face geometry.",
                    "依據面積和面方向重算頂點法線。",
                ),
            ) {
                self.edit(|m, s| ops::recompute_normals(m, s), l);
            }
            if tool(
                ui,
                Icon::Flip,
                t("Toggle two-sided", "切換雙面"),
                t(
                    "Toggle AddFace2 / Face2 on selected faces.",
                    "切換所選面的 AddFace2 / Face2 雙面設定。",
                ),
            ) {
                self.edit(|m, s| ops::toggle_double_sided(m, s), l);
            }
        });
        number(
            ui,
            t("Max Z spacing", "Z 最大間距"),
            &mut self.settings.span,
            " m",
            1.,
            l,
        );
        ui.horizontal_wrapped(|ui|{
            if tool(ui,Icon::Grid,t("Subdivide along Z","沿 Z 軸細分"),t("Split straight rail or wall quads at equal intervals. UVs follow the new vertices.","等距細分直線軌道或牆身的四邊形，並插值新頂點的 UV。")){
                let span=Meters(self.settings.span);
                self.edit(|m,s|ops::subdivide_z(m,s,span),l);
            }
        });
    }
    fn uv_ops(&mut self, ui: &mut egui::Ui, l: Locale) {
        let t = |a, b| tr(l, a, b);
        for (label, value, default) in [
            (t("Offset", "位移"), &mut self.settings.offset, DVec2::ZERO),
            (t("Scale", "比例"), &mut self.settings.scale, DVec2::ONE),
        ] {
            ui.horizontal_wrapped(|ui| {
                ui.label(label);
                ui.add(
                    egui::DragValue::new(&mut value.x)
                        .prefix("U ")
                        .speed(0.01)
                        .range(-1e6..=1e6),
                );
                ui.add(
                    egui::DragValue::new(&mut value.y)
                        .prefix("V ")
                        .speed(0.01)
                        .range(-1e6..=1e6),
                );
                if tool(
                    ui,
                    Icon::Reset,
                    t("Reset", "重設"),
                    t("Restore both U and V.", "重設 U 和 V 數值。"),
                ) {
                    *value = default;
                }
            });
        }
        let offset = self.settings.offset;
        let scale = self.settings.scale;
        ui.horizontal_wrapped(|ui| {
            if tool(
                ui,
                Icon::Apply,
                t("Offset UV", "平移 UV"),
                t(
                    "Add the offsets to the selected UVs.",
                    "將位移加到所選頂點的 UV。",
                ),
            ) {
                self.edit(|m, s| ops::offset_uv(m, s, offset), l);
            }
            if tool(
                ui,
                Icon::Apply,
                t("Scale UV", "縮放 UV"),
                t(
                    "Scale the selected UVs around the origin.",
                    "以原點為中心縮放所選頂點的 UV。",
                ),
            ) {
                self.edit(|m, s| ops::scale_uv(m, s, scale, DVec2::ZERO), l);
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (axis, label) in [
                (ProjectionAxis::X, t("Planar X", "X 平面投影")),
                (ProjectionAxis::Y, t("Planar Y", "Y 平面投影")),
                (ProjectionAxis::Z, t("Planar Z", "Z 平面投影")),
            ] {
                if tool(
                    ui,
                    Icon::Grid,
                    label,
                    t(
                        "Project along this axis using the UV scale and offset above.",
                        "沿此軸投影，並套用上方的 UV 比例及位移。",
                    ),
                ) {
                    self.edit(|m, s| ops::project_planar_uv(m, s, axis, scale, offset), l);
                }
            }
            if tool(
                ui,
                Icon::Cube,
                t("Box UV", "盒狀投影"),
                t(
                    "Project each face along its dominant normal axis.",
                    "沿各面的主要法線軸投影。",
                ),
            ) {
                self.edit(|m, s| ops::project_box_uv(m, s, scale, offset), l);
            }
        });
    }
    fn primitives(&mut self, ui: &mut egui::Ui, l: Locale) {
        let t = |a, b| tr(l, a, b);
        let opts = &mut self.settings;
        number(ui, t("Width X", "寬度 X"), &mut opts.size.x, " m", 1., l);
        number(ui, t("Height Y", "高度 Y"), &mut opts.size.y, " m", 1., l);
        number(ui, t("Depth Z", "深度 Z"), &mut opts.size.z, " m", 1., l);
        ui.checkbox(&mut opts.plane_two_sided, t("Two-sided plane", "雙面平面"));
        let size = opts.size;
        let both = opts.plane_two_sided;
        ui.horizontal_wrapped(|ui| {
            if tool(
                ui,
                Icon::Cube,
                t("Add box", "新增長方體"),
                t(
                    "Create a box centred on the origin.",
                    "以原點為中心建立長方體。",
                ),
            ) {
                self.append(ops::create_box(size, Material::default()), l);
            }
            if tool(
                ui,
                Icon::Grid,
                t("Add plane", "新增平面"),
                t(
                    "Create an XY plane using width and height.",
                    "使用寬度及高度建立 XY 平面。",
                ),
            ) {
                self.append(
                    ops::create_plane(size.x, size.y, both, Material::default()),
                    l,
                );
            }
        });
        number(
            ui,
            t("Radius", "半徑"),
            &mut self.settings.radius,
            " m",
            0.5,
            l,
        );
        ui.horizontal_wrapped(|ui| {
            ui.label(t("Cylinder sides", "圓柱邊數"));
            ui.add(egui::DragValue::new(&mut self.settings.segments).range(3..=1024));
            if tool(
                ui,
                Icon::Reset,
                t("Reset", "重設"),
                t("Restore 24 sides.", "還原為 24 邊。"),
            ) {
                self.settings.segments = 24;
            }
            ui.checkbox(&mut self.settings.caps, t("End caps", "封口"));
        });
        if tool(
            ui,
            Icon::Cube,
            t("Add cylinder", "新增圓柱"),
            t(
                "Create a cylinder along Y with the given height and radius.",
                "依指定的高度及半徑沿 Y 軸建立圓柱。",
            ),
        ) {
            self.append(
                ops::create_cylinder(
                    self.settings.radius,
                    size.y,
                    self.settings.segments,
                    self.settings.caps,
                    Material::default(),
                ),
                l,
            );
        }
    }
    fn advanced_material(&mut self, ui: &mut egui::Ui, l: Locale, i: usize) {
        use bve_formats::mesh::WrapMode;
        let t = |a, b| tr(l, a, b);
        let mut mat = self.mesh.submeshes[i].material.clone();
        ui.weak(t(
            "Save as CSV or B3D and check the effects in openBVE.",
            "請儲存為 CSV 或 B3D，再於 openBVE 檢查效果。",
        ));
        let mut typing = false;
        for (name, path, is_text) in [
            (
                t("Night texture", "夜間貼圖"),
                &mut mat.nighttime_texture,
                false,
            ),
            (t("Light map", "光照貼圖"), &mut mat.csv.light_map, false),
            (t("Sign text", "標牌文字"), &mut mat.csv.text, true),
        ] {
            ui.label(name);
            let mut text = path.clone().unwrap_or_default();
            let edit = ui.add(egui::TextEdit::singleline(&mut text).desired_width(f32::INFINITY));
            typing |= edit.has_focus();
            if edit.changed() {
                if text.contains([';', '\n', '\r']) || (!is_text && text.contains(',')) {
                    self.message = Some(
                        t(
                            "Remove separators in this field.",
                            "請刪除欄位中的分隔符號。",
                        )
                        .into(),
                    );
                } else {
                    *path = (!text.is_empty()).then_some(text);
                }
            }
        }
        let ext = &mut mat.csv;
        let auto = t("Automatic", "自動");
        ui.horizontal_wrapped(|ui| {
            ui.label(t("U / V wrapping", "U / V 包覆模式"));
            egui::ComboBox::from_id_salt(("mesh-wrap", i))
                .selected_text(
                    ext.wrap_mode
                        .map_or_else(|| auto.to_owned(), |v| format!("{v:?}")),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut ext.wrap_mode, None, auto);
                    for mode in [
                        WrapMode::ClampClamp,
                        WrapMode::ClampRepeat,
                        WrapMode::RepeatClamp,
                        WrapMode::RepeatRepeat,
                    ] {
                        ui.selectable_value(&mut ext.wrap_mode, Some(mode), format!("{mode:?}"));
                    }
                });
        });
        for (name, slot) in [
            (t("Text colour", "文字顏色"), &mut ext.text_color),
            (t("Background", "背景顏色"), &mut ext.background_color),
        ] {
            ui.horizontal_wrapped(|ui| {
                let mut enabled = slot.is_some();
                if ui.checkbox(&mut enabled, name).changed() {
                    *slot = enabled.then_some([255; 4]);
                }
                if let Some(c) = slot {
                    let mut color = *c;
                    if ui
                        .color_edit_button_srgba_unmultiplied(&mut color)
                        .changed()
                    {
                        *c = color;
                    }
                }
            });
        }
        let mut padding = ext.text_padding.is_some();
        if ui
            .checkbox(&mut padding, t("Text padding", "文字邊距"))
            .changed()
        {
            ext.text_padding = padding.then_some(DVec2::ZERO);
        }
        if let Some(p) = &mut ext.text_padding {
            number(ui, t("Horizontal", "水平"), &mut p.x, "", 0., l);
            number(ui, t("Vertical", "垂直"), &mut p.y, "", 0., l);
        }
        for (name, flag) in [
            (
                t("Disable shadows", "停用投影"),
                &mut ext.disable_shadow_casting,
            ),
            (t("Crossfade", "交叉淡化"), &mut ext.cross_fading),
        ] {
            ui.horizontal_wrapped(|ui| {
                ui.label(name);
                ui.selectable_value(flag, None, auto);
                ui.selectable_value(flag, Some(true), t("Yes", "是"));
                ui.selectable_value(flag, Some(false), t("No", "否"));
            });
        }
        ui.weak(t(
            "openBVE 1.14.1.4 may ignore these flags.",
            "openBVE 1.14.1.4 可能會忽略以上設定。",
        ));
        self.material(i, mat, typing || ui.input(|v| v.pointer.primary_down()));
        ui.separator();
        ui.label(t(
            "Light map UV · selected vertices",
            "光照貼圖 UV · 所選頂點",
        ));
        ui.horizontal_wrapped(|ui| {
            for (copy, name, help) in [
                (
                    true,
                    t("Copy primary UV", "複製主要 UV"),
                    t(
                        "Copy each selected vertex’s UV to its light map.",
                        "將所選頂點的 UV 複製至光照貼圖。",
                    ),
                ),
                (
                    false,
                    t("Clear secondary UV", "清除次要 UV"),
                    t(
                        "Remove light map coordinates from selected vertices.",
                        "清除所選頂點的光照貼圖座標。",
                    ),
                ),
            ] {
                if tool(ui, if copy { Icon::Grid } else { Icon::Clear }, name, help) {
                    self.edit(
                        |mesh, selection| {
                            let vertices = selection.resolve_vertices(mesh)?;
                            for v in &vertices {
                                let vertex = &mut mesh.submeshes[v.submesh].vertices[v.vertex];
                                vertex.light_uv = copy.then_some(vertex.uv);
                            }
                            Ok(vertices.len())
                        },
                        l,
                    );
                }
            }
        });
        let single = self
            .selection
            .vertices()
            .next()
            .filter(|_| self.selection.vertices().nth(1).is_none());
        if let Some(id) = single {
            let v = &self.mesh.submeshes[id.submesh].vertices[id.vertex];
            let mut pair = v.light_uv.unwrap_or(v.uv);
            let old = pair;
            number(ui, t("Light U", "光照 U"), &mut pair.x, "", v.uv.x, l);
            number(ui, t("Light V", "光照 V"), &mut pair.y, "", v.uv.y, l);
            if old != pair {
                let before = self.mesh.clone();
                self.mesh.submeshes[id.submesh].vertices[id.vertex].light_uv = Some(pair);
                self.commit(before);
            }
        } else {
            ui.weak(t(
                "Select one vertex to edit U and V.",
                "選擇單一頂點以修改 U 和 V。",
            ));
        }
    }

    fn material_ui(&mut self, ui: &mut egui::Ui, l: Locale, i: usize) {
        let t = |a, b| tr(l, a, b);
        let mut mat = self.mesh.submeshes[i].material.clone();
        ui.horizontal_wrapped(|ui| {
            ui.label(t("Diffuse RGBA", "漫射色 RGBA"));
            // egui premultiplies even on idle frames, losing RGB at zero alpha.
            let mut color = mat.color;
            if ui
                .color_edit_button_srgba_unmultiplied(&mut color)
                .changed()
            {
                mat.color = color;
            }
            ui.label(t("Emissive RGB", "自發光 RGB"));
            ui.color_edit_button_srgb(&mut mat.emissive_color);
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(t("Blending", "混合模式"));
            ui.selectable_value(&mut mat.blend_mode, BlendMode::Normal, t("Normal", "一般"));
            ui.selectable_value(
                &mut mat.blend_mode,
                BlendMode::Additive,
                t("Additive", "加色"),
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(t("Glow half-distance", "發光半距離"));
            ui.add(
                egui::DragValue::new(&mut mat.glow_half_distance)
                    .range(0..=4095)
                    .suffix(" m"),
            );
            if tool(
                ui,
                Icon::Reset,
                t("Reset", "重設"),
                t("Disable the glow falloff.", "停用發光衰減。"),
            ) {
                mat.glow_half_distance = 0;
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(t("Falloff", "衰減模式"));
            ui.selectable_value(
                &mut mat.glow_attenuation,
                GlowAttenuationMode::DivideExponent2,
                t("Quadratic", "二次方"),
            );
            ui.selectable_value(
                &mut mat.glow_attenuation,
                GlowAttenuationMode::DivideExponent4,
                t("Quartic", "四次方"),
            );
        });
        ui.label(t(
            "Day texture · relative to the object",
            "日間貼圖 · 相對於物件檔案",
        ));
        ui.add(
            egui::TextEdit::singleline(&mut self.card.filename)
                .desired_width(f32::INFINITY)
                .hint_text(t("e.g. textures/wall.png", "例如 textures/wall.png")),
        );
        ui.horizontal_wrapped(|ui| {
            if tool(
                ui,
                Icon::Apply,
                t("Apply path", "套用路徑"),
                t(
                    "Apply the daytime texture. An empty field removes it.",
                    "套用日間貼圖，留空則移除。",
                ),
            ) {
                let filename = self.card.filename.trim();
                if filename.contains([';', ',', '\n', '\r']) {
                    self.message = Some(
                        t("Invalid filename separators.", "檔案名稱含有無效分隔符號。").into(),
                    );
                } else {
                    mat.daytime_texture = (!filename.is_empty()).then(|| filename.to_owned());
                    self.card.filename = mat.daytime_texture.clone().unwrap_or_default();
                    self.card.source = None;
                }
            }
            if tool(
                ui,
                Icon::Reset,
                t("Reset field", "重設欄位"),
                t("Restore the current texture path.", "還原目前的貼圖路徑。"),
            ) {
                self.card.filename = mat.daytime_texture.clone().unwrap_or_default();
            }
        });
        self.material(i, mat, ui.input(|v| v.pointer.primary_down()));
    }
}

struct UvCard {
    builder: Option<usize>,
    pending_key: Option<[u8; 3]>,
    source: Option<Option<String>>,
    filename: String,
    image: Option<(TextureImage, egui::TextureHandle)>,
    height: f32,
    zoom: f32,
    pan: Vec2,
    wire: bool,
}

impl Default for UvCard {
    fn default() -> Self {
        Self {
            builder: None,
            pending_key: None,
            source: None,
            filename: String::new(),
            image: None,
            height: 188.,
            zoom: 1.,
            pan: Vec2::ZERO,
            wire: true,
        }
    }
}
impl UvCard {
    // A changed key creates a distinct cutout texture on the GPU. Keep the
    // picker's in-progress swatch here and publish just the released colour.
    fn key_preview(&mut self, key: &mut [u8; 3], swatch: [u8; 3], dragging: bool) {
        if dragging {
            self.pending_key = Some(swatch);
        } else {
            self.pending_key = None;
            *key = swatch;
        }
    }

    fn refresh(
        &mut self,
        ui: &egui::Ui,
        path: &Path,
        context: &LoadContext,
        texture: &Option<String>,
    ) {
        if self.source.as_ref() == Some(texture) {
            return;
        }
        self.filename = texture.clone().unwrap_or_default();
        self.source = Some(texture.clone());
        self.zoom = 1.;
        self.pan = Vec2::ZERO;
        self.image = texture.as_ref().and_then(|file| {
            let resolved = context.resolve_reference(
                path.parent()?,
                file,
                crate::asset::TEXTURE_EXTENSIONS,
            )?;
            let img = bve_formats::load_texture(&resolved).ok()?;
            // Keep the unpremultiplied original for exact RGB, including
            // fully transparent pixels. Only downsample the GPU preview.
            let max = ui.input(|i| i.max_texture_side) as u32;
            let thumb;
            let view = if img.width.max(img.height) > max {
                let raw = image::RgbaImage::from_raw(img.width, img.height, img.rgba.clone())?;
                let scale = f64::from(max) / f64::from(img.width.max(img.height));
                thumb = image::imageops::resize(
                    &raw,
                    (img.width as f64 * scale).max(1.) as u32,
                    (img.height as f64 * scale).max(1.) as u32,
                    image::imageops::FilterType::Nearest,
                );
                egui::ColorImage::from_rgba_unmultiplied(
                    [thumb.width() as usize, thumb.height() as usize],
                    thumb.as_raw(),
                )
            } else {
                egui::ColorImage::from_rgba_unmultiplied(
                    [img.width as usize, img.height as usize],
                    &img.rgba,
                )
            };
            let handle =
                ui.ctx()
                    .load_texture("local-texture", view, egui::TextureOptions::NEAREST);
            Some((img, handle))
        });
    }
    fn pixel(image: &TextureImage, rect: Rect, p: Pos2) -> Option<(u32, u32, [u8; 3])> {
        if !rect.contains(p) || rect.width() <= 0. || rect.height() <= 0. {
            return None;
        }
        let uv = (p - rect.min) / rect.size();
        let x = ((uv.x * image.width as f32) as u32).min(image.width.saturating_sub(1));
        let y = ((uv.y * image.height as f32) as u32).min(image.height.saturating_sub(1));
        let [r, g, b, _] = image.pixel(x, y)?;
        Some((x, y, [r, g, b]))
    }
    fn show(
        &mut self,
        ui: &mut egui::Ui,
        l: Locale,
        path: &Path,
        context: &LoadContext,
        batch: &bve_formats::SubMesh,
        mat: &mut Material,
    ) {
        let t = |a, b| tr(l, a, b);
        self.refresh(ui, path, context, &mat.daytime_texture);
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong(t("Texture & UV", "貼圖與 UV"));
            ui.checkbox(&mut self.wire, t("Wireframe", "線框"));
            if tool(
                ui,
                Icon::Reset,
                t("Fit", "適合視窗"),
                t(
                    "Restore zoom and centre the texture.",
                    "重設縮放並將貼圖置中。",
                ),
            ) {
                self.pan = Vec2::ZERO;
                self.zoom = 1.;
            }
        });
        let width = ui.available_width().max(1.);
        let (rect, r) =
            ui.allocate_exact_size(egui::vec2(width, self.height), Sense::click_and_drag());
        let aspect = self
            .image
            .as_ref()
            .map_or(1., |(img, _)| img.width as f32 / img.height as f32);
        if r.dragged_by(egui::PointerButton::Secondary) || r.dragged_by(egui::PointerButton::Middle)
        {
            self.pan += r.drag_delta();
        }
        let pointer = r.hover_pos();
        if let Some(p) = pointer {
            let previous = self.zoom;
            self.zoom = (self.zoom * ui.input(|i| i.zoom_delta())).clamp(0.2, 256.);
            self.pan += (p - (rect.center() + self.pan)) * (1. - self.zoom / previous);
        }
        let height = self.height.min(rect.width() / aspect) * self.zoom;
        let panel = Rect::from_center_size(
            rect.center() + self.pan,
            egui::vec2(height * aspect, height),
        );
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4., Color32::from_rgb(19, 25, 33));
        let mut sample = None;
        if let Some((img, handle)) = &self.image {
            painter.image(
                handle.id(),
                panel,
                Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)),
                Color32::WHITE,
            );
            sample = pointer.and_then(|p| Self::pixel(img, panel, p));
            if let Some((_, _, rgb)) = sample {
                if r.clicked() {
                    self.pending_key = None;
                    mat.transparent_color = Some(rgb);
                }
                r.on_hover_cursor(egui::CursorIcon::Crosshair);
            }
        } else {
            painter.rect_filled(panel, 0., Color32::from_rgb(45, 56, 70));
        }
        if self.wire && ui.is_rect_visible(rect) {
            let map = |idx: u32| {
                batch
                    .vertices
                    .get(idx as usize)
                    .map(|v| panel.min + panel.size() * egui::vec2(v.uv.x as f32, v.uv.y as f32))
            };
            for f in &batch.faces {
                let points: Vec<_> = f.indices.iter().copied().filter_map(map).collect();
                if points.len() >= 3 && points.iter().all(|p| p.is_finite()) {
                    painter.add(egui::Shape::closed_line(
                        points,
                        (1.2, Color32::from_rgb(75, 230, 246)),
                    ));
                }
            }
        }
        let (bar, split) = ui.allocate_exact_size(egui::vec2(width, 8.), Sense::drag());
        ui.painter().hline(
            bar.center().x - 32.0..=bar.center().x + 32.,
            bar.center().y,
            (2., ui.visuals().weak_text_color()),
        );
        if split.dragged() {
            self.height = (self.height + split.drag_delta().y).clamp(100., 1400.);
        }
        split
            .on_hover_cursor(egui::CursorIcon::ResizeVertical)
            .on_hover_text(t("Drag to resize the UV view.", "拖曳調整 UV 視圖高度。"));
        if let Some((x, y, [red, g, b])) = sample {
            ui.monospace(format!("({x}, {y})  RGB {red}, {g}, {b}"));
        } else if let Some((img, _)) = &self.image {
            ui.label(
                egui::RichText::new(format!(
                    "{} × {} · {}",
                    img.width, img.height, self.filename
                ))
                .monospace(),
            )
            .on_hover_text(&self.filename);
        } else if mat.daytime_texture.is_some() {
            ui.colored_label(
                Color32::GOLD,
                t(
                    "Texture unavailable. Check the material path.",
                    "無法載入貼圖，請檢查材質路徑。",
                ),
            );
        } else {
            ui.weak(t(
                "Set a day texture under Builder material.",
                "請在「網格組材質」指定日間貼圖。",
            ));
        }
        if self.image.is_some() {
            ui.weak(t(
                "Click to sample RGB · Ctrl + wheel to zoom · Right-drag to pan",
                "點擊吸取色鍵 · Ctrl + 滾輪縮放 · 右鍵拖移",
            ));
        }
        ui.horizontal_wrapped(|ui| {
            let mut enabled = mat.transparent_color.is_some();
            if ui
                .checkbox(&mut enabled, t("Color key", "透明色鍵"))
                .changed()
            {
                self.pending_key = None;
                mat.transparent_color = enabled.then_some([0, 0, 255]);
            }
            if let Some(key) = &mut mat.transparent_color {
                let mut swatch = self.pending_key.unwrap_or(*key);
                let changed = ui.color_edit_button_srgb(&mut swatch).changed();
                if changed || self.pending_key.is_some() {
                    self.key_preview(key, swatch, ui.input(|i| i.pointer.primary_down()));
                }
                ui.monospace(format!("RGB {}, {}, {}", swatch[0], swatch[1], swatch[2]));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::{Context, Result};

    fn sample() -> Result<MeshEditor> {
        let mut s = ops::create_plane(4., 2., false, Material::default())?;
        s.provenance.builder_index = 9;
        s.provenance.first_line = 37;
        s.provenance.last_line = 48;
        s.provenance.source_path = Some("wall.csv".into());
        s.provenance.source_format = bve_formats::MeshSourceFormat::Csv;
        Ok(MeshEditor::new(
            Path::new("wall.csv"),
            Mesh::from_submeshes(vec![s]),
        ))
    }

    #[test]
    fn gesture_history_is_bounded_and_independent_of_the_save_point() -> Result<()> {
        let mut editor = sample()?;
        let original = editor.mesh.submeshes[0].clone();
        for _ in 0..65 {
            let before = editor.mesh.clone();
            for _ in 0..2 {
                ops::translate(&mut editor.mesh, &editor.selection, DVec3::Z * 0.5)?;
                editor.revision += 1;
            }
            editor.commit(before);
        }
        editor.mark_saved();
        assert!(!editor.dirty());
        assert_eq!(editor.undo.len(), 64);
        let revision = editor.revision;
        for _ in 0..65 {
            editor.undo();
        }
        assert!(editor.revision > revision);
        assert!(editor.dirty());
        assert_eq!(editor.mesh.submeshes[0].vertices[0].position.z, 1.);
        assert_eq!(editor.mesh.submeshes[0].provenance, original.provenance);
        for _ in 0..64 {
            editor.redo();
        }
        assert!(!editor.dirty());
        editor.undo();
        editor.edit(|m, s| ops::toggle_double_sided(m, s), Locale::En);
        editor.redo();
        assert!(editor.dirty());
        assert!(editor.mesh.submeshes[0].faces[0].double_sided);
        assert_eq!(editor.mesh.submeshes[0].vertices[0].position.z, 64.);
        Ok(())
    }
    #[test]
    fn procedural_builder_undo_restores_selection_and_authored_provenance() -> Result<()> {
        let mut editor = sample()?;
        let original = editor.mesh.clone();
        editor.selection.clear();
        editor.selection.select_face(0, 0);
        editor.append(ops::create_box(DVec3::ONE, Material::default()), Locale::En);
        assert_eq!(editor.active(), Some(1));
        assert_eq!(editor.mesh.submeshes[1].provenance.builder_index, 10);
        editor.undo();
        assert_eq!(editor.mesh, original);
        assert_eq!(editor.selection.faces().count(), 1);
        editor.redo();
        assert_eq!(editor.active(), Some(1));
        Ok(())
    }
    #[test]
    fn inspecting_a_transparent_material_preserves_its_rgb() -> Result<()> {
        let mut editor = sample()?;
        let color = [235, 115, 17, 0];
        editor.mesh.submeshes[0].material.color = color;
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            editor.material_ui(ui, Locale::En, 0);
        });
        assert_eq!(editor.mesh.submeshes[0].material.color, color);
        assert!(!editor.dirty());
        Ok(())
    }
    #[test]
    fn picker_drag_publishes_only_the_released_color() {
        let mut key = [0, 0, 255];
        let mut card = UvCard::default();
        card.key_preview(&mut key, [10, 20, 30], true);
        card.key_preview(&mut key, [30, 60, 90], true);
        assert_eq!(key, [0, 0, 255]);
        assert_eq!(card.pending_key, Some([30, 60, 90]));
        card.key_preview(&mut key, [30, 60, 90], false);
        assert_eq!(key, [30, 60, 90]);
        assert!(card.pending_key.is_none());
    }
    #[test]
    fn eyedropper_uses_exact_rgb_even_when_fully_transparent() -> Result<()> {
        let image = TextureImage {
            width: 2,
            height: 1,
            rgba: vec![10, 20, 30, 255, 129, 183, 245, 0],
            cutout_mask: vec![255; 2],
            uses_cutout: false,
            color_key: None,
        };
        let panel = Rect::from_min_max(egui::pos2(10., 5.), egui::pos2(210., 105.));
        assert!(UvCard::pixel(&image, panel, Pos2::ZERO).is_none());
        let (x, y, rgb) = UvCard::pixel(&image, panel, egui::pos2(129., 25.)).context("pixel")?;
        assert_eq!((x, y, rgb), (1, 0, [129, 183, 245]));
        let mut editor = sample()?;
        let mat = Material {
            transparent_color: Some(rgb),
            ..Material::default()
        };
        editor.material(0, mat, false);
        editor.undo();
        assert_eq!(editor.mesh.submeshes[0].material.transparent_color, None);
        editor.redo();
        assert_eq!(
            editor.mesh.submeshes[0].material.transparent_color,
            Some(rgb)
        );
        Ok(())
    }
}
