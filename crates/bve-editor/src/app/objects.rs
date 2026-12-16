//! Non-destructive object pack import, ghost placement and spline construction.
use super::*;
use crate::renderer::Extra;
use anyhow::ensure;
use bve_core::{AssetKind, Meters, StructureId, StructureKind};
use bve_formats::interchange::{self, Import};
use std::fs;
use tempfile::TempDir;
#[derive(Default)]
pub(super) struct BrowserState {
    pub import: bool,
    pub spline: bool,
    pub array: Vec<(AssetKey, DMat4)>,
    pub root: PathBuf,
    pub browse: PathBuf,
    pub register: Option<PathBuf>,
    pub source: String,
    pack: String,
    format: usize,
    units: usize,
    flip: bool,
    bridge: bool,
    register_after: bool,
    loaded: Option<(TempDir, Import)>,
    yaw: f64,
    offset: DVec2,
    orbit: Option<OrbitState>,
    turntable: Option<Preview>,
    rotation: bool,
    preview_key: Option<AssetKey>,
    pub pick_end: bool,
    pub ready: bool,
    pub commit: bool,
    live_preview: bool,
    previous: Option<RunSettings>,
    pub a: f64,
    pub b: f64,
    pub rail: u32,
    step: f64,
    offsets: [f64; 4],
    id: i32,
    kind: usize,
    tangent: bool,
    profile: usize,
    custom: String,
    loft: Vec<(TrackPos, bve_formats::Mesh)>,
    temp: Option<TempDir>,
    changes: Vec<Patch>,
    error: String,
}
#[derive(PartialEq)]
struct RunSettings {
    range: [f64; 3],
    offsets: [f64; 4],
    rail: u32,
    id: i32,
    kind: usize,
    tangent: bool,
    profile: usize,
    custom: String,
}
struct Preview {
    renderer: RouteRenderer,
    texture: egui::TextureId,
    route: LoadedRoute,
    live: playback::Playback,
}
fn next_id(d: &RouteDocument) -> i64 {
    d.index()
        .assets
        .entries()
        .iter()
        .filter(|e| e.kind == AssetKind::Structure(StructureKind::FreeObj))
        .map(|e| e.index)
        .max()
        .unwrap_or(-1)
        + 1
}
fn register(id: i64, relative: &Path) -> Patch {
    Patch::Insert(
        None,
        format!("Structure.FreeObj({id}) {}", relative.display()),
    )
}
const OUTPUT: [&str; 3] = ["b3d", "csv", "x"];
fn directory(root: &Path, pack: &str, protect: bool) -> Result<PathBuf> {
    ensure!(
        root.is_dir()
            && !pack.is_empty()
            && pack
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_'),
        "Choose an Object folder and a new pack name / 請選擇物件資料夾及新套件名稱"
    );
    let out = root.join(pack);
    if protect {
        crate::edits::check_destination(&out)?
    }
    fs::create_dir(&out)?;
    Ok(out)
}
fn output(ui: &mut egui::Ui, l: Locale, b: &mut BrowserState) {
    let t = |a, c| tr(l, a, c);
    ui.horizontal(|ui| {
        if ui.button(t("Object folder…", "物件資料夾…")).clicked() {
            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                b.root = p;
            }
        }
        ui.label(b.root.display().to_string())
    });
    ui.horizontal(|ui| {
        ui.label(t("New pack", "新套件"));
        ui.add(egui::TextEdit::singleline(&mut b.pack).desired_width(122.));
        for (i, f) in OUTPUT.iter().enumerate() {
            ui.selectable_value(&mut b.format, i, *f);
        }
    });
}
impl BrowserState {
    pub fn reset(&mut self, scene: &RouteScene) {
        self.pick_end = false;
        self.live_preview = false;
        self.previous = None;
        self.register = None;
        self.a = scene.initial_track_pos();
        self.b = self.a + 100.;
        self.step = 25.;
        self.register_after = true;
        self.pack = "Studio".into();
        self.changes.clear();
        self.array.clear();
        self.loft.clear();
        self.root = Default::default();
        self.browse = Default::default();
        self.preview_key = None;
        self.offset = DVec2::ZERO;
        self.yaw = 0.;
    }
    pub fn pick(&mut self, p: f64, rail: u32) {
        if self.pick_end && p != self.a && self.rail == rail {
            self.b = self.a.max(p);
            self.a = self.a.min(p);
            self.pick_end = false;
            self.ready = true;
        } else {
            self.pick_end = true;
            self.ready = false;
            self.a = p;
            self.b = p + 100.;
            self.rail = rail
        }
    }
    pub(super) fn convert(&mut self, exe: &str) -> Result<AssetKey> {
        let temp = tempfile::tempdir()?;
        let mut source = PathBuf::from(self.source.trim().trim_matches('"')).canonicalize()?;
        if self.bridge {
            let dest = temp.path().join("bridge.glb");
            let command = r#"import bpy,sys
src,dst=sys.argv[-2:]
if src.lower().endswith('.blend'):
 bpy.ops.wm.open_mainfile(filepath=src,load_ui=False,use_scripts=False)
else:
 bpy.ops.wm.read_factory_settings(use_empty=True)
 if src.lower().endswith('.fbx'): bpy.ops.import_scene.fbx(filepath=src)
 else: bpy.ops.wm.usd_import(filepath=src)
bpy.ops.export_scene.gltf(filepath=dst,export_format='GLB')"#;
            let status = std::process::Command::new(exe)
                .args([
                    "--background",
                    "--factory-startup",
                    "--disable-autoexec",
                    "--python-exit-code",
                    "1",
                    "--python-expr",
                    command,
                    "--",
                ])
                .arg(source)
                .arg(&dest)
                .status()?;
            ensure!(status.success(), "Blender {status}");
            source = dest;
        }
        let data = interchange::load(&source, [1., 0.01, 0.001][self.units], self.flip)?;
        for (name, bytes) in &data.images {
            fs::write(temp.path().join(name), bytes)?
        }
        let path = temp.path().join("preview.csv");
        interchange::export(&path, &data.mesh)?;
        self.loaded = Some((temp, data));
        Ok(AssetKey::new(path))
    }
    fn run_settings(&self) -> RunSettings {
        RunSettings {
            range: [self.a, self.b, self.step],
            offsets: self.offsets,
            rail: self.rail,
            id: self.id,
            kind: self.kind,
            tangent: self.tangent,
            profile: self.profile,
            custom: self.custom.clone(),
        }
    }
    fn clear_preview(&mut self, r: &mut LoadedRoute, renderer: &mut RouteRenderer) {
        if let Some(dir) = self.temp.take() {
            let keys: Vec<_> = self
                .array
                .iter()
                .filter(|(k, _)| k.path().starts_with(dir.path()))
                .map(|(k, _)| k.clone())
                .collect();
            renderer.retire(&keys);
            for key in keys {
                r.library.assets.remove(&key);
                r.library.failed.remove(&key);
            }
        }
        self.array.clear();
        self.previous = None;
    }
    fn plan(&mut self, r: &mut LoadedRoute) -> Result<()> {
        let d = &r.history.doc;
        let s = &r.scene.spline;
        let rail = RailIndex(self.rail);
        self.array.clear();
        self.changes.clear();
        self.loft.clear();
        ensure!(
            self.b > self.a
                && self.a >= 0.
                && self.b <= r.scene.extent
                && self.step > 0.
                && (self.b - self.a) / self.step <= 10000.,
            "Invalid span / 里程範圍無效"
        );
        let unit = d
            .index()
            .options
            .units_of_length
            .last()
            .copied()
            .unwrap_or(1.);
        let frame = |v| {
            s.attachment_frame(rail, TrackPos(v))
                .context("Inactive rail / 軌道未啟用")
        };
        let mut keys = vec![];
        if self.kind == 5 {
            let points = match self.profile {
                0 => "-4,0;4,0;4,-0.4;2,-1;1.8,-2.2;-1.8,-2.2;-2,-1;-4,-0.4",
                1 => "-3,2;-3,-0.6;3,-0.6;3,2;2.7,2;2.7,-0.3;-2.7,-0.3;-2.7,2",
                2 => "3,0;3.2,0;3.2,4;3,4",
                3 => "-1.8,-0.4;1.8,-0.4;1.8,-0.1;-1.8,-0.1",
                4 => "1.6,1.1;1.6,0;5,0;5,1.1",
                _ => &self.custom,
            };
            let profile = points
                .split(';')
                .enumerate()
                .map(|(i, t)| {
                    let (x, y) = t.split_once(',').context("x,y")?;
                    Ok((DVec2::new(x.trim().parse()?, y.trim().parse()?), i as f32))
                })
                .collect::<Result<Vec<_>>>()?;
            let options = bve_mesh_ops::LoftOptions::new(
                rail,
                TrackPos(self.a),
                TrackPos(self.b),
                profile,
                Default::default(),
            )
            .with_closed_profile()
            .with_double_sided()
            .with_step(Meters(1.));
            self.loft = bve_mesh_ops::loft_blocks(s, &options, Meters(r.scene.block_length))?;
            let tmp = tempfile::tempdir()?;
            for (i, (p, mesh)) in self.loft.iter().enumerate() {
                let path = tmp.path().join(format!("{i}.csv"));
                interchange::export(&path, mesh)?;
                let k = AssetKey::new(path);
                keys.push(k.clone());
                self.array.push((k, frame(p.0)?))
            }
            self.temp = Some(tmp);
        } else {
            let name = ["FreeObj", "Wall", "Dike", "Pole", "Rail"][self.kind];
            let kind = [
                StructureKind::FreeObj,
                StructureKind::WallL,
                StructureKind::DikeL,
                StructureKind::Pole(RailIndex(0)),
                StructureKind::Rail,
            ][self.kind];
            let asset = d
                .index()
                .assets
                .structure(kind, StructureId(self.id))
                .context("Structure ID / 結構編號")?;
            let key = AssetKey::new(&asset.resolved_path);
            keys.push(key.clone());
            let step = if self.kind == 0 || self.kind == 3 {
                self.step
            } else {
                r.scene.block_length
            };
            let n = ((self.b - self.a) / step).ceil() as usize;
            for i in 0..n {
                let p = self.a + i as f64 * step;
                let u = (p - self.a) / (self.b - self.a);
                let [x0, y0, x1, y1] = if self.kind == 0 {
                    self.offsets
                } else {
                    [0.; 4]
                };
                let x = x0 + (x1 - x0) * u;
                let y = y0 + (y1 - y0) * u;
                let m = frame(p)?;
                let yaw = if self.tangent && self.kind == 0 {
                    let f = s.follow(TrackPos(p)).context("Track")?;
                    let z = m.inverse().transform_vector3(f.direction);
                    z.x.atan2(z.z)
                } else {
                    0.
                };
                self.array.push((
                    key.clone(),
                    m * DMat4::from_translation(DVec3::new(x, y, 0.)) * DMat4::from_rotation_y(yaw),
                ));
                if self.kind == 0 {
                    self.changes.push(Patch::Insert(
                        Some(TrackPos(p)),
                        format!(
                            "Track.FreeObj {};{};{};{};{}",
                            rail.0,
                            self.id,
                            x / unit,
                            y / unit,
                            yaw.to_degrees()
                        ),
                    ))
                }
            }
            if self.kind != 0 {
                let (start, end) = match self.kind {
                    1 | 2 => (
                        format!("Track.{name} {}; -1;{}", rail.0, self.id),
                        format!("Track.{name}End {}", rail.0),
                    ),
                    3 => (
                        format!("Track.Pole {};0;0;{};{}", rail.0, self.step / unit, self.id),
                        format!("Track.PoleEnd {}", rail.0),
                    ),
                    _ => {
                        let original = d
                            .index()
                            .rails
                            .iter()
                            .rev()
                            .find(|v| v.rail == rail && v.track_pos.0 <= self.b)
                            .map_or(0, |v| v.rail_type.0);
                        (
                            format!("Track.RailType {};{}", rail.0, self.id),
                            format!("Track.RailType {};{original}", rail.0),
                        )
                    }
                };
                self.changes.extend([
                    Patch::Insert(Some(TrackPos(self.a)), start),
                    Patch::Insert(Some(TrackPos(self.b)), end),
                ]);
            }
        }
        r.load_missing(keys);
        Ok(())
    }
}
impl Preview {
    fn new(state: &eframe::egui_wgpu::RenderState) -> Result<Self> {
        let d = RouteDocument::from_text("preview.csv", "With Track\n0,.Pitch 0\n25,.Pitch 0")?;
        let mut scene = RouteScene::build(&d)?;
        scene.entities.clear();
        scene.placements.clear();
        scene.track_polyline.clear();
        let route = LoadedRoute {
            scene,
            history: crate::edits::History::new(d),
            route_warnings: vec![],
            library: AssetLibrary::new(),
        };
        let mut renderer = RouteRenderer::new(&state.device, &state.queue);
        renderer.ensure_target(660, 396);
        let view = renderer
            .target()
            .context("GPU")?
            .color_texture()
            .create_view(&wgpu::TextureViewDescriptor {
                format: Some(wgpu::TextureFormat::Rgba8Unorm),
                ..Default::default()
            });
        let texture = state.renderer.write().register_native_texture(
            &state.device,
            &view,
            wgpu::FilterMode::Linear,
        );
        Ok(Self {
            renderer,
            texture,
            route,
            live: Default::default(),
        })
    }
}
impl EditorApp {
    pub(super) fn ghost_pose(
        &self,
        hit: &PickResult,
        id: i64,
    ) -> Option<(TrackPos, String, DMat4)> {
        let r = self.route.as_ref()?;
        let e = r.scene.entity(hit.entity)?;
        let rail = RailIndex(e.rail);
        let mut pos = TrackPos(e.track_pos);
        let s = &r.scene.spline;
        for _ in 0..3 {
            let local = s
                .attachment_frame(rail, pos)?
                .inverse()
                .transform_point3(hit.point);
            pos.0 = (pos.0 + local.z).clamp(0., r.scene.extent);
        }
        let m = s.attachment_frame(rail, pos)?;
        let b = &self.studio.objects;
        let xy = m.inverse().transform_point3(hit.point).truncate() + b.offset;
        let unit = r
            .history
            .doc
            .index()
            .options
            .units_of_length
            .last()
            .copied()
            .unwrap_or(1.);
        Some((
            pos,
            format!(
                "Track.FreeObj {};{id};{};{};{}",
                rail.0,
                xy.x / unit,
                xy.y / unit,
                b.yaw
            ),
            m * DMat4::from_translation(xy.extend(0.)) * DMat4::from_rotation_y(b.yaw.to_radians()),
        ))
    }
    pub(super) fn ghost(
        &mut self,
        ui: &egui::Ui,
        res: &egui::Response,
        rect: egui::Rect,
        pose: CameraPose,
    ) {
        let Some(id) = self.work.placing.filter(|i| *i >= 0) else {
            return;
        };
        let Some(cursor) = res.hover_pos() else {
            return;
        };
        let Some(key) = self
            .route
            .as_ref()
            .and_then(|r| {
                r.history
                    .doc
                    .index()
                    .assets
                    .get(AssetKind::Structure(StructureKind::FreeObj), id)
            })
            .map(|a| AssetKey::new(&a.resolved_path))
        else {
            return;
        };
        ui.input(|i| {
            let obj = &mut self.studio.objects;
            let step = if i.key_pressed(egui::Key::OpenBracket) {
                -1.
            } else if i.key_pressed(egui::Key::CloseBracket) {
                1.
            } else {
                i.events
                    .iter()
                    .find_map(|e| {
                        if let egui::Event::MouseWheel { delta, .. } = e {
                            Some(delta.y.signum())
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default()
            };
            obj.yaw += step as f64 * 5.;
            if i.modifiers.shift && i.pointer.primary_down() {
                let v = i.pointer.delta();
                obj.offset += DVec2::new(v.x as f64, -v.y as f64) * 0.01;
            }
        });
        let p = cursor - rect.min;
        let Some(ray) = pose.pixel_ray(
            DVec2::new(p.x as f64, p.y as f64),
            DVec2::new(rect.width() as f64, rect.height() as f64),
        ) else {
            return;
        };
        self.ensure_pick_index();
        let Some(r) = &self.route else { return };
        if let Some((_, _, world)) = self
            .pick_index
            .as_ref()
            .and_then(|b| {
                b.pick(
                    &ray,
                    &r.scene,
                    &r.library,
                    &self.settings.visibility,
                    PICK_MAX_DISTANCE_M,
                )
            })
            .and_then(|hit| self.ghost_pose(&hit, id))
        {
            self.renderer.extras.push(Extra {
                key: Some(key),
                world,
                uv: [0.; 2],
                tint: [0.65, 1., 0.9, 0.48],
            });
        }
    }
    pub(super) fn object_windows(&mut self, ctx: &egui::Context) {
        let l = self.locale;
        let t = |a, b| tr(l, a, b);
        let vars = self.studio.vars();
        let protect = self.studio.prefs.protect;
        let b = &mut self.studio.objects;
        let mut ops = vec![];
        let mut import = b.import;
        if b.root.as_os_str().is_empty() {
            b.root = if !self.studio.prefs.home.is_empty() {
                self.studio.prefs.home.clone().into()
            } else {
                self.route
                    .as_ref()
                    .and_then(|r| r.history.doc.asset_roots().object_roots().first().cloned())
                    .unwrap_or_default()
            };
            b.browse = b.root.clone();
        }
        if import {
            egui::Window::new(t("Import / Convert 3D Object", "匯入／轉換 3D 物件"))
                .default_width(500.)
                .default_pos([180., 160.])
                .open(&mut import)
                .show(ctx, |ui| {
                    let previous = (b.source.clone(), b.units, b.flip, b.bridge);
                    ui.heading(t("1   Source geometry", "1   來源模型"));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut b.source).desired_width(340.));
                        if ui.button(t("Browse…", "瀏覽…")).clicked() {
                            if let Some(p) = rfd::FileDialog::new()
                                .add_filter(
                                    "3D",
                                    &[
                                        "fbx", "glb", "gltf", "usd", "usdz", "usda", "usdc", "obj",
                                        "x", "o3d", "blend", "csv", "b3d",
                                    ],
                                )
                                .pick_file()
                            {
                                b.source = p.display().to_string();
                                b.loaded = None
                            }
                        }
                    });
                    ui.small("DirectX · FBX · glTF 2.0 / GLB · USD · OBJ / MTL · OMSI O3D");
                    ui.horizontal(|ui| {
                        for (i, u) in ["m", "cm", "mm"].iter().enumerate() {
                            ui.selectable_value(&mut b.units, i, *u);
                        }
                        ui.checkbox(&mut b.flip, t("Flip Z (LH OBJ)", "反轉 Z（左手座標 OBJ）"));
                        ui.checkbox(&mut b.bridge, "Blender CLI");
                    });
                    if previous != (b.source.clone(), b.units, b.flip, b.bridge) {
                        b.loaded = None;
                        self.studio.preview = None;
                    }
                    if ui.button(t("Load 3D preview", "載入三維預覽")).clicked() {
                        match b.convert(&self.studio.prefs.blender) {
                            Ok(k) => {
                                self.studio.preview = Some(k);
                                b.error.clear()
                            }
                            Err(e) => b.error = e.to_string(),
                        }
                    }
                    ui.separator();
                    ui.heading(t("2   Route object pack", "2   路線物件套件"));
                    output(ui, l, b);
                    ui.checkbox(
                        &mut b.register_after,
                        t("Register and place", "登記並放置物件"),
                    );
                    if let Some((_, data)) = &b.loaded {
                        if ui.button(t("Export", "匯出")).clicked() {
                            let save = (|| -> Result<()> {
                                let dir = directory(&b.root, &b.pack, protect)?;
                                for (name, bytes) in &data.images {
                                    fs::write(dir.join(name), bytes)?
                                }
                                let path = dir.join(format!("model.{}", OUTPUT[b.format]));
                                interchange::export(&path, &data.mesh)?;
                                if b.register_after {
                                    b.register = Some(path)
                                }
                                Ok(())
                            })();
                            b.error = save.err().map_or_else(
                                || t("Exported", "已匯出").to_owned(),
                                |e| e.to_string(),
                            );
                        }
                    }
                    ui.label(&b.error);
                });
            b.import = import;
        }
        if let Some(r) = &mut self.route {
            if let Some(path) = b.register.take() {
                let id = next_id(&r.history.doc);
                if let Ok(rel) = path.strip_prefix(&b.root) {
                    ops.push(register(id, rel));
                    self.work.placing = Some(id);
                    self.studio.preview = Some(AssetKey::new(path));
                }
            }
            if b.spline {
                let mut open = true;
                egui::Window::new(t(
                    "Continuous spline & profile loft",
                    "連續樣條放置與斷面放樣",
                ))
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        for (i, name) in
                            ["FreeObj", "Wall", "Dike", "Pole", "Rail", t("Loft", "放樣")]
                                .iter()
                                .enumerate()
                        {
                            ui.selectable_value(&mut b.kind, i, *name);
                        }
                    });
                    ui.label(t(
                        "Pick start and end on the track, or enter metres",
                        "在軌道上點選起終點，或輸入里程（米）",
                    ));
                    ui.horizontal(|ui| {
                        ui.label(t("Rail", "軌道"));
                        ui.add(egui::DragValue::new(&mut b.rail));
                        ui.add(egui::DragValue::new(&mut b.a));
                        ui.label("→");
                        ui.add(egui::DragValue::new(&mut b.b));
                    });
                    if b.kind == 5 {
                        egui::ComboBox::from_id_salt("profile")
                            .selected_text(t("Profile", "斷面"))
                            .show_ui(ui, |ui| {
                                for (i, name) in [
                                    t("Box girder", "高架橋箱樑"),
                                    t("U-trough", "U 形槽"),
                                    t("Barrier", "隔音屏障"),
                                    t("Slab", "混凝土道床"),
                                    t("Platform edge", "月台邊緣"),
                                    t("Custom", "自訂"),
                                ]
                                .into_iter()
                                .enumerate()
                                {
                                    ui.selectable_value(&mut b.profile, i, name);
                                }
                            });
                        if b.profile == 5 {
                            ui.text_edit_singleline(&mut b.custom);
                            ui.small("x,y;x,y;…");
                        }
                        output(ui, l, b);
                    } else {
                        ui.horizontal(|ui| {
                            ui.label("ID");
                            ui.add(egui::DragValue::new(&mut b.id));
                            if matches!(b.kind, 0 | 3) {
                                ui.label(t("Interval (m)", "間距（米）"));
                                ui.add(egui::DragValue::new(&mut b.step).range(0.01..=5000.));
                            }
                        });
                        if b.kind == 0 {
                            ui.horizontal(|ui| {
                                ui.label("X,Y → X,Y");
                                for n in &mut b.offsets {
                                    ui.add(egui::DragValue::new(n).speed(0.01));
                                }
                            });
                            ui.checkbox(&mut b.tangent, t("Tangent alignment", "切線對齊"));
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.toggle_value(&mut b.live_preview, t("Live preview", "即時預覽"));
                        let settings = b.run_settings();
                        if b.live_preview && b.previous.as_ref() != Some(&settings) {
                            b.clear_preview(r, &mut self.renderer);
                            b.error = b.plan(r).err().map_or_else(String::new, |e| e.to_string());
                            b.previous = Some(settings);
                        } else if !b.live_preview && b.previous.is_some() {
                            b.clear_preview(r, &mut self.renderer);
                        }
                        if std::mem::take(&mut b.commit)
                            || ui.button(t("Commit run", "套用整段")).clicked()
                        {
                            let result = (|| -> Result<()> {
                                if !b.live_preview || !b.error.is_empty() {
                                    b.clear_preview(r, &mut self.renderer);
                                    b.plan(r)?;
                                }
                                if b.kind == 5 {
                                    let dir = directory(&b.root, &b.pack, protect)?;
                                    let first = next_id(&r.history.doc);
                                    for (i, (p, m)) in b.loft.iter().enumerate() {
                                        let id = first + i as i64;
                                        let path =
                                            dir.join(format!("slice-{i}.{}", OUTPUT[b.format]));
                                        interchange::export(&path, m)?;
                                        ops.push(register(id, path.strip_prefix(&b.root)?));
                                        ops.push(Patch::Insert(
                                            Some(*p),
                                            format!("Track.FreeObj {};{id}", b.rail),
                                        ))
                                    }
                                } else {
                                    ops.append(&mut b.changes)
                                }
                                b.clear_preview(r, &mut self.renderer);
                                b.live_preview = false;
                                b.ready = false;
                                Ok(())
                            })();
                            if let Err(e) = result {
                                ops.clear();
                                b.error = e.to_string()
                            }
                        }
                    });
                    ui.label(&b.error);
                });
                b.spline = open;
            } else {
                b.clear_preview(r, &mut self.renderer)
            }
        }
        if let Some(key) = self.studio.preview.clone() {
            if b.preview_key.as_ref() != Some(&key) {
                b.orbit = None;
                b.preview_key = Some(key.clone());
                if let Some(r) = &mut self.route {
                    r.load_missing(vec![key.clone()])
                }
            }
            let mut open = true;
            egui::Window::new(t("3D turntable", "三維轉盤預覽"))
                .default_pos([745., 180.])
                .open(&mut open)
                .show(ctx, |ui| {
                    let result = (|| -> Result<()> {
                        if b.turntable.is_none() {
                            b.turntable = Some(Preview::new(&self.wgpu_state)?)
                        }
                        let v = b.turntable.as_mut().context("GPU")?;
                        v.live.prepare(&mut v.route, &key);
                        self.studio.turn.ui(ui, l, &key, &v.live, vars);
                        v.live.controls = self.studio.turn.values(&key, vars[0]);
                        v.renderer.upload_all(&v.route.library);
                        let asset = v.route.library.get(&key).context("Mesh / 模型")?;
                        let bounds = asset.local_bounds();
                        let size = bounds.size();
                        let orbit = b.orbit.get_or_insert(OrbitState {
                            target: bounds.center(),
                            distance: (size.length() * 1.26).max(0.2),
                            pitch: 0.32,
                            yaw: 2.6,
                        });
                        let res = ui.add(
                            egui::Image::new((v.texture, egui::vec2(432., 259.2)))
                                .sense(egui::Sense::drag()),
                        );
                        if res.dragged() {
                            let d = res.drag_delta();
                            orbit.yaw += d.x as f64 * 0.01;
                            orbit.pitch = (orbit.pitch + d.y as f64 * 0.01).clamp(-1.5, 1.5)
                        }
                        if res.hovered() {
                            orbit.distance *=
                                ui.input(|i| (-i.smooth_scroll_delta.y * 0.004).exp()) as f64
                        }
                        if b.rotation {
                            orbit.yaw += self.last_dt as f64 * 0.55;
                        }
                        let pose = orbit_pose(orbit, 0.88, 0.01, 1e5).context("Camera")?;
                        v.renderer.extras.clear();
                        v.live
                            .emit(&mut v.renderer, &key, DMat4::IDENTITY, vars, 1.);
                        let _ = v.renderer.render(&FrameInput {
                            scene: &v.route.scene,
                            library: &v.route.library,
                            pose: &pose,
                            settings: &RenderSettings {
                                sky: false,
                                fullbright: true,
                                alignment: false,
                                draw_distance_m: 1e5,
                                ..Default::default()
                            },
                            selected_entity: None,
                        });
                        ui.label(format!(
                            "{:.2} × {:.2} × {:.2} m   •   {} V   {} △",
                            size.x, size.y, size.z, asset.stats.vertices, asset.stats.triangles
                        ));
                        ui.horizontal(|ui| {
                            ui.toggle_value(&mut b.rotation, t("Auto rotate", "自動旋轉"));
                            ui.toggle_value(&mut self.studio.play, t("Play", "播放"));
                            studio::clock_ui(ui, &mut self.studio.time);
                        });
                        Ok(())
                    })();
                    if let Err(e) = result {
                        ui.label(e.to_string());
                    }
                });
            if !open {
                self.studio.preview = None;
                self.work.placing = None
            }
        }
        self.apply(ops)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spline_array_and_loft_sections() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("route.csv");
        let doc=RouteDocument::from_text(path,"Structure.FreeObj(0) test.b3d\nWith Track\n0,.Curve -300,.RailStart 10002;5;1;0\n100,.Pitch 0")?;
        let scene = RouteScene::build(&doc)?;
        let mut route = LoadedRoute {
            scene,
            history: crate::edits::History::new(doc),
            library: AssetLibrary::new(),
            route_warnings: vec![],
        };
        let mut b = BrowserState {
            b: 75.,
            step: 5.,
            rail: 10002,
            offsets: [0., 0., 1., 1.],
            ..Default::default()
        };
        b.plan(&mut route)?;
        assert_eq!(b.array.len(), 15);
        route.history.doc.batch(&b.changes)?;
        assert_eq!(route.history.doc.index().free_objects.len(), 15);
        b.kind = 5;
        b.profile = 1;
        b.plan(&mut route)?;
        assert_eq!(b.loft.len(), 3);
        assert!(b.loft.iter().all(|(_, m)| m.triangle_count() > 0));
        Ok(())
    }
}
