//! Non-destructive object pack import, ghost placement and spline construction.
use super::*;
use crate::renderer::Extra;
use anyhow::ensure;
use bve_core::{AssetKind, Meters, StructureId, StructureKind};
use bve_formats::interchange::{self, Import};
use serde_json::{json, Value};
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
    manual_o3d: bool,
    confirm_pack: bool,
    format: usize,
    units: usize,
    flip: bool,
    bridge: bool,
    register_after: bool,
    loaded: Option<(TempDir, Import)>,
    remote_preview: Option<(TempDir, AssetKey)>,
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
        .saturating_add(1)
}
fn register(id: i64, relative: &Path) -> Patch {
    Patch::Insert(
        None,
        format!("Structure.FreeObj({id}) {}", relative.display()),
    )
}
fn valid_folder(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    !name.is_empty()
        && name.len() <= 150
        && name.trim() == name
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' '))
        && !matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !["COM", "LPT"].iter().any(|p| {
            upper
                .strip_prefix(p)
                .is_some_and(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_digit())
        })
}

fn suggested_pack(source: &Path) -> String {
    // OMSI packs can have arbitrary subdirectories below model/.
    if source
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("o3d"))
    {
        let pack = source
            .ancestors()
            .skip(1)
            .find(|dir| {
                dir.parent()
                    .and_then(Path::file_name)
                    .is_some_and(|name| name.eq_ignore_ascii_case("Sceneryobjects"))
            })
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .filter(|name| valid_folder(name));
        if let Some(name) = pack {
            return name.to_owned();
        }
    }
    source
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .take(45)
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn user_object_root() -> Option<PathBuf> {
    [
        PathBuf::from("UserData"),
        PathBuf::from(r"F:\openBVE UserData"),
        PathBuf::from(r"F:\openBVE\UserData"),
    ]
    .into_iter()
    .map(|root| root.join("LegacyContent/Railway/Object"))
    .find(|p| p.is_dir())
}

fn ask_pack(ctx: &egui::Context, b: &mut BrowserState, l: Locale) {
    let t = |a, c| tr(l, a, c);
    let Some((_, data)) = &b.loaded else {
        b.confirm_pack = false;
        return;
    };
    let response=egui::Modal::new("new-object-pack".into()).show(ctx,|ui|{
        ui.set_width(530.);
        ui.heading(t("Where should the imported object go?","要將匯入的物件放在哪裡？"));
        ui.label(t("Enter a new folder name under Railway/Object.","請在 Railway/Object 下輸入新資料夾名稱。"));
        if let Some(root)=user_object_root(){
            if ui.button(t("Use UserData / LegacyContent / Railway / Object","使用 UserData / LegacyContent / Railway / Object")).clicked(){b.root=root;}
        }
        ui.horizontal(|ui|{
            ui.label(t("Folder name","資料夾名稱"));
            ui.text_edit_singleline(&mut b.pack);
            for (i,f) in OUTPUT.iter().enumerate(){ui.selectable_value(&mut b.format,i,*f);}
        });
        let dest=b.root.join(&b.pack);
        let format=OUTPUT[b.format];
        ui.monospace(dest.join(format!("model.{format}")).display().to_string());
        let valid=valid_folder(&b.pack)&&b.root.is_dir()&&matches!(dest.try_exists(),Ok(false));
        if !valid{
            ui.colored_label(egui::Color32::GOLD,t("Choose an existing Object root and a new folder. Use letters, numbers, spaces, - or _.","請選擇現有物件目錄，並輸入未使用的名稱。可用文字、數字、空格、- 或 _。"));
        }
        let locked=valid&&crate::edits::check_destination(&dest).is_err();
        if locked{
            ui.label(t("UserData is protected. Allow this new object folder once? The route and existing files stay unchanged on disk.","UserData 受保護。是否允許這次建立新物件資料夾？不會覆寫路線或現有檔案。"));
        }
        ui.checkbox(&mut b.register_after,t("Register and place in the open route","在目前路線登記並放置物件"));
        ui.horizontal(|ui|{
            let label=if locked{t("Allow once and export","僅允許這次匯出")}else{t("Create folder and export","建立資料夾並匯出")};
            if ui.add_enabled(valid,egui::Button::new(label)).clicked(){
                let result=(||->Result<PathBuf>{
                    if format=="x"{
                        let dir=directory(&b.root,&b.pack,false)?;
                        let path=dir.join("model.x");
                        interchange::export(&path,&data.mesh)?;
                        write_images(&dir,data)?;
                        Ok(path)
                    }else{
                        let text=verified_model(data,format)?;
                        export_new_pack(&dest,data,format,&text,!locked)
                    }
                })();
                match result{
                    Ok(path)=>{
                        b.error=format!("{} {}",t("Exported","已匯出"),path.display());
                        if b.register_after{b.register=Some(path);}
                        b.confirm_pack=false;
                    }
                    Err(e)=>b.error=e.to_string(),
                }
            }
            if ui.button(t("Cancel","取消")).clicked(){b.confirm_pack=false;}
        });
        ui.label(&b.error);
    });
    if response.should_close() {
        b.confirm_pack = false;
    }
}

const OUTPUT: [&str; 3] = ["b3d", "csv", "x"];
fn directory(root: &Path, pack: &str, protect: bool) -> Result<PathBuf> {
    ensure!(
        root.is_dir() && valid_folder(pack),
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
        self.clear_remote_preview();
        self.pick_end = false;
        self.live_preview = false;
        self.previous = None;
        self.register = None;
        self.a = scene.initial_track_pos();
        self.b = self.a + 100.;
        self.step = 25.;
        self.register_after = true;
        self.pack = "Studio".into();
        self.confirm_pack = false;
        self.loaded = None;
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
        let key = Self::preview_files(&temp, &data)?;
        self.loaded = Some((temp, data));
        Ok(key)
    }
    fn preview_files(temp: &TempDir, data: &Import) -> Result<AssetKey> {
        for (name, bytes) in &data.images {
            ensure!(
                Path::new(name).file_name() == Some(name.as_ref()),
                "Invalid image name"
            );
            fs::write(temp.path().join(name), bytes)?
        }
        let path = temp.path().join("preview.csv");
        interchange::export(&path, &data.mesh)?;
        Ok(AssetKey::new(path))
    }
    fn clear_remote_preview(&mut self) {
        if let Some((_temp, key)) = self.remote_preview.take() {
            if let Some(preview) = &mut self.turntable {
                preview.renderer.retire(std::slice::from_ref(&key));
                preview.route.library.assets.remove(&key);
                preview.route.library.failed.remove(&key);
            }
        }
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
        self.plan_geometry(r)?;
        if self.kind == 5 {
            let tmp = tempfile::tempdir()?;
            for (i, (p, mesh)) in self.loft.iter().enumerate() {
                let path = tmp.path().join(format!("{i}.csv"));
                interchange::export(&path, mesh)?;
                let frame = r
                    .scene
                    .spline
                    .attachment_frame(RailIndex(self.rail), *p)
                    .context("Inactive rail / 軌道未啟用")?;
                self.array.push((AssetKey::new(path), frame));
            }
            self.temp = Some(tmp);
        }
        // Repetitions all refer to one object. A loft has one mesh per slice.
        let count = self.loft.len().max(1);
        r.load_missing(
            self.array
                .iter()
                .take(count)
                .map(|(k, _)| k.clone())
                .collect(),
        );
        Ok(())
    }
    // A command preview needs only geometry and patches. Keep temporary files
    // and GPU resource changes confined to the interactive preview.
    fn plan_geometry(&mut self, r: &LoadedRoute) -> Result<()> {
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
            let step = if self.kind == 0 || self.kind == 3 {
                self.step
            } else {
                r.scene.block_length
            };
            let n = ((self.b - self.a) / step).ceil() as usize;
            ensure!(n <= 10000, "Too many placements / 放置數量過多");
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
                    let mut picked_o3d = false;
                    let mut automatic_o3d = !b.manual_o3d;
                    ui.checkbox(
                        &mut automatic_o3d,
                        t("Auto-convert O3D on Browse", "選取 O3D 時自動轉換"),
                    );
                    b.manual_o3d = !automatic_o3d;
                    let previous = (b.source.clone(), b.units, b.flip, b.bridge);
                    ui.heading(t("1   Source geometry", "1   來源模型"));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut b.source).desired_width(340.));
                        if ui.button(t("Browse…", "瀏覽…")).clicked() {
                            if let Some(p) = rfd::FileDialog::new()
                                .add_filter(
                                    "3D",
                                    &[
                                        "3ds", "fbx", "glb", "gltf", "usd", "usdz", "usda", "usdc",
                                        "obj", "x", "o3d", "blend", "csv", "b3d",
                                    ],
                                )
                                .pick_file()
                            {
                                picked_o3d = p
                                    .extension()
                                    .is_some_and(|ext| ext.eq_ignore_ascii_case("o3d"));
                                if picked_o3d {
                                    b.bridge = false;
                                    if automatic_o3d && b.format > 1 {
                                        b.format = 0;
                                    }
                                }
                                b.source = p.display().to_string();
                                b.loaded = None
                            }
                        }
                    });
                    ui.small("DirectX · 3DS · FBX · glTF 2.0 / GLB · USD · OBJ / MTL · OMSI O3D");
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
                    let automatic = automatic_o3d && picked_o3d;
                    if ui.button(t("Load 3D preview", "載入三維預覽")).clicked() || automatic
                    {
                        match b.convert(&self.studio.prefs.blender) {
                            Ok(k) => {
                                self.studio.preview = Some(k);
                                b.error.clear();
                                if let Some(root) = user_object_root() {
                                    b.root = root;
                                }
                                b.pack =
                                    suggested_pack(Path::new(b.source.trim().trim_matches('"')));
                                b.confirm_pack = true;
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
                    if b.loaded.is_some() && ui.button(t("Export…", "匯出…")).clicked() {
                        b.confirm_pack = true;
                    }
                    ui.label(&b.error);
                });
            if b.confirm_pack {
                ask_pack(ctx, b, l);
            }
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
        if b.remote_preview
            .as_ref()
            .is_some_and(|(_, k)| Some(k) != self.studio.preview.as_ref())
        {
            b.clear_remote_preview();
        }
        if let Some(key) = self.studio.preview.clone() {
            if b.preview_key.as_ref() != Some(&key) {
                b.orbit = None;
                b.preview_key = Some(key.clone());
                // Only library assets may be placed on the route. Remote
                // imports are temporary and stay in the turntable's cache.
                if b.remote_preview.is_none() {
                    if let Some(r) = &mut self.route {
                        r.load_missing(vec![key.clone()])
                    }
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
                b.clear_remote_preview();
                self.studio.preview = None;
                self.work.placing = None
            }
        }
        self.apply(ops)
    }
}

// Only assets in the route's existing Object libraries can be registered.
// Validate the actual resolved target as well as the authored CSV token.
fn registration(doc: &RouteDocument, path: &str) -> Result<(StructureId, Patch)> {
    let path = path.trim().replace('\\', "/");
    ensure!(
        !path.is_empty()
            && !path.contains([',', ';', '$', '"', ':'])
            && !path.chars().any(char::is_control)
            && path.split('/').all(|s| !matches!(s, "" | "." | "..")),
        "expected a relative Object path without CSV delimiters"
    );
    let roots = doc.asset_roots();
    let (resolved, exists) = roots.resolve(&path);
    ensure!(exists && resolved.is_file(), "object not found");
    let target = resolved.canonicalize()?;
    ensure!(
        roots
            .object_roots()
            .iter()
            .any(|r| r.canonicalize().is_ok_and(|p| target.starts_with(p))),
        "object is outside Railway/Object"
    );
    let ext = target
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    ensure!(
        matches!(ext.as_str(), "b3d" | "csv" | "animated" | "obj" | "x"),
        "unsupported object"
    );
    let id = next_id(doc);
    Ok((
        StructureId(i32::try_from(id)?),
        register(id, Path::new(&path)),
    ))
}

fn declarations(doc: &RouteDocument, a: &Value) -> Value {
    let limit = a["limit"].as_u64().unwrap_or(100).min(4096) as usize;
    let offset = a["offset"].as_u64().unwrap_or(0) as usize;
    let keyword = a["keyword"].as_str().unwrap_or("").to_lowercase();
    let filter = a["kind"].as_str();
    let mut items = vec![];
    let mut total = 0;
    for entry in doc.index().assets.entries() {
        let AssetKind::Structure(kind) = entry.kind else {
            continue;
        };
        let name = kind.command_suffix();
        if filter.is_some_and(|f| !name.eq_ignore_ascii_case(f))
            || (!keyword.is_empty()
                && !entry.declared_path.to_lowercase().contains(&keyword)
                && !entry.index.to_string().contains(&keyword))
        {
            continue;
        }
        if total >= offset && items.len() < limit {
            let additional_rails = match kind {
                StructureKind::Pole(rail) => Some(rail.0),
                _ => None,
            };
            items.push(json!({
                "kind":name,"structure_id":entry.index,"additional_rails":additional_rails,
                "node_id":entry.origin.node.0,"path":entry.declared_path,
                "resolved":entry.resolved_path,"exists":entry.exists
            }));
        }
        total += 1;
    }
    json!({"total":total, "offset":offset, "items":items})
}

const MESH_TEXT_LIMIT: usize = 512 * 1024;

fn mesh_report(mesh: &bve_formats::Mesh, a: &Value, remaining: &mut usize) -> Result<Value> {
    let mut report = json!({"vertices":mesh.vertex_count(),"triangles":mesh.triangle_count(),
        "submeshes":mesh.submeshes.len(),"bounds":mesh.bounds()});
    if let Some(format) = a["mesh_format"].as_str() {
        ensure!(
            mesh.vertex_count() <= MESH_TEXT_LIMIT && mesh.triangle_count() <= MESH_TEXT_LIMIT,
            "mesh too large for inline output"
        );
        let text = match format {
            "csv" => bve_formats::try_serialize_csv(mesh)?,
            "b3d" => bve_formats::try_serialize_b3d(mesh)?,
            _ => anyhow::bail!("mesh_format must be csv or b3d"),
        };
        *remaining = remaining
            .checked_sub(text.len())
            .context("mesh text exceeds 512 KiB")?;
        report["mesh_text"] = Value::String(text);
    }
    Ok(report)
}

fn verified_model(data: &Import, format: &str) -> Result<String> {
    let (text, decoded) = match format {
        "b3d" => {
            let text = bve_formats::try_serialize_b3d(&data.mesh)?;
            let mesh = bve_formats::parse_b3d(&text, Path::new("model.b3d"))?;
            (text, mesh)
        }
        "csv" => {
            let text = bve_formats::try_serialize_csv(&data.mesh)?;
            let mesh = bve_formats::parse_csv(&text, Path::new("model.csv"))?;
            (text, mesh)
        }
        _ => anyhow::bail!("mesh_format must be b3d or csv"),
    };
    decoded.validate().map_err(anyhow::Error::msg)?;
    ensure!(
        decoded.triangle_count() == data.mesh.triangle_count()
            && decoded.vertex_count() == data.mesh.vertex_count(),
        "geometry changed in conversion"
    );
    Ok(text)
}

fn write_images(dir: &Path, data: &Import) -> Result<()> {
    for (name, bytes) in &data.images {
        let path = Path::new(name);
        ensure!(
            path.file_name() == Some(name.as_ref())
                && !name.contains(['/', '\\', ':'])
                && path.extension().is_some_and(|ext| matches!(
                    ext.to_string_lossy().to_ascii_lowercase().as_str(),
                    "png"
                        | "bmp"
                        | "jpg"
                        | "jpeg"
                        | "dds"
                        | "tga"
                        | "gif"
                        | "webp"
                        | "tiff"
                        | "tif"
                )),
            "unsupported texture filename {name}"
        );
        use std::io::Write;
        fs::File::create_new(dir.join(name))?.write_all(bytes)?;
    }
    Ok(())
}

fn export_new_pack(
    dir: &Path,
    data: &Import,
    format: &str,
    text: &str,
    protect: bool,
) -> Result<PathBuf> {
    use std::io::Write;
    if protect {
        crate::edits::check_destination(dir)?;
    }
    ensure!(!dir.try_exists()?, "choose a new output directory");
    fs::create_dir(dir)?;
    let path = dir.join(format!("model.{format}"));
    write_images(dir, data)?;
    fs::File::create_new(&path)?.write_all(text.as_bytes())?;
    Ok(path)
}

fn convert_pack(a: &Value) -> Result<Value> {
    let format = a["mesh_format"].as_str().unwrap_or("b3d");
    let mut request = a.clone();
    request["mesh_format"] = Value::Null;
    let (data, mut report) = import_preview(&request)?;
    let body = verified_model(&data, format)?;
    report["mesh_format"] = json!(format);
    report["verified"] = json!(true);
    report["bytes"] = json!(body.len());
    if let Some(dir) = a["output_dir"].as_str() {
        ensure!(!dir.trim().is_empty(), "output_dir is empty");
        let dir = std::path::absolute(dir)?;
        report["path"] = json!(export_new_pack(&dir, &data, format, &body, true)?);
    } else if body.len() <= MESH_TEXT_LIMIT {
        report["mesh_text"] = Value::String(body);
    } else {
        report["inline_limit_exceeded"] = json!(true);
    }
    Ok(report)
}

fn import_preview(a: &Value) -> Result<(Import, Value)> {
    let source = Path::new(a["path"].as_str().context("path")?).canonicalize()?;
    let ext = source
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    ensure!(
        source.is_file()
            && matches!(
                ext.as_str(),
                "3ds"
                    | "fbx"
                    | "glb"
                    | "gltf"
                    | "usd"
                    | "usdz"
                    | "usda"
                    | "usdc"
                    | "obj"
                    | "x"
                    | "o3d"
                    | "csv"
                    | "b3d"
            ),
        "expected a supported static 3D object"
    );
    let scale = match a["units"].as_str().unwrap_or("m") {
        "m" => 1.,
        "cm" => 0.01,
        "mm" => 0.001,
        _ => anyhow::bail!("units must be m, cm or mm"),
    };
    // Never consult the GUI's optional external importer preference here.
    let data = interchange::load(&source, scale, a["flip_z"].as_bool().unwrap_or(false))?;
    let mut remaining = MESH_TEXT_LIMIT;
    let mut report = mesh_report(&data.mesh, a, &mut remaining)?;
    report["suggested_folder"] = json!(suggested_pack(&source));
    report["images"] = json!(data.images.keys().collect::<Vec<_>>());
    report["missing_textures"] = json!(data
        .mesh
        .submeshes
        .iter()
        .filter_map(|s| s.material.daytime_texture.as_ref())
        .filter(|name| !data.images.contains_key(*name))
        .collect::<std::collections::BTreeSet<_>>());
    Ok((data, report))
}

fn spline_run(route: &LoadedRoute, a: &Value) -> Result<BrowserState> {
    let name = a["kind"].as_str().context("kind")?;
    let kind = ["freeobj", "wall", "dike", "pole", "rail", "loft"]
        .iter()
        .position(|s| name.eq_ignore_ascii_case(s))
        .context("unknown run kind")?;
    let mut run = BrowserState {
        kind,
        a: a["start_m"].as_f64().context("start_m")?,
        b: a["end_m"].as_f64().context("end_m")?,
        rail: u32::try_from(a["rail"].as_u64().unwrap_or(0))?,
        step: a["step_m"].as_f64().unwrap_or(25.),
        ..Default::default()
    };
    ensure!(
        matches!(kind, 0 | 3) || a.get("step_m").is_none(),
        "step_m only for FreeObj and Pole"
    );
    ensure!(
        (0.01..=5000.).contains(&run.step),
        "step_m outside 0.01..5000"
    );
    if kind == 0 {
        run.tangent = a["tangent"].as_bool().unwrap_or(false);
        let x = a["x0"].as_f64().unwrap_or(0.);
        let y = a["y0"].as_f64().unwrap_or(0.);
        run.offsets = [
            x,
            y,
            a["x1"].as_f64().unwrap_or(x),
            a["y1"].as_f64().unwrap_or(y),
        ];
        ensure!(
            run.offsets.iter().all(|v| v.abs() <= 1e6),
            "offset out of range"
        );
    } else {
        ensure!(
            ["tangent", "x0", "x1", "y0", "y1"]
                .iter()
                .all(|k| a.get(k).is_none()),
            "offsets and tangent only for FreeObj"
        );
    }
    if kind == 5 {
        ensure!(
            a["dry_run"].as_bool().unwrap_or(true) && a.get("structure_id").is_none(),
            "loft is preview-only and does not use structure_id"
        );
        let profile = a["profile"].as_str().unwrap_or("box");
        run.profile = ["box", "trough", "barrier", "slab", "platform"]
            .iter()
            .position(|s| profile.eq_ignore_ascii_case(s))
            .unwrap_or(5);
        if run.profile == 5 {
            ensure!(
                profile.len() <= 4096 && (3..=64).contains(&profile.split(';').count()),
                "use a preset or 3–64 x,y points separated by semicolons"
            );
            run.custom = profile.to_owned();
        }
        ensure!(
            run.b - run.a <= 2000. && (run.b - run.a) / route.scene.block_length <= 512.,
            "request at most 2000 m and 512 loft slices at once"
        );
    } else {
        ensure!(
            a.get("profile").is_none() && a.get("mesh_format").is_none(),
            "profile and mesh_format only for loft"
        );
        run.id = i32::try_from(
            a["structure_id"]
                .as_u64()
                .context("structure_id required")?,
        )?;
    }
    run.plan_geometry(route)?;
    Ok(run)
}

impl EditorApp {
    pub(super) fn object_operation(&mut self, name: &str, a: &Value) -> Result<Value> {
        if name == "convert_object_pack" {
            return convert_pack(a);
        }
        if name == "preview_object_import" {
            ensure!(
                self.work.placing.is_none(),
                "finish placement before previewing an import"
            );
            let (data, mut report) = import_preview(a)?;
            if self.bridge.is_some() {
                let base = std::env::temp_dir();
                crate::edits::check_destination(&base)?;
                let temp = tempfile::tempdir_in(base)?;
                let key = BrowserState::preview_files(&temp, &data)?;
                self.studio.objects.clear_remote_preview();
                self.studio.preview = Some(key.clone());
                self.studio.objects.remote_preview = Some((temp, key));
            }
            report["turntable"] = json!(self.bridge.is_some());
            return Ok(report);
        }
        let r = self.route.as_mut().context("open a route first")?;
        let doc = &r.history.doc;
        let dry = a["dry_run"].as_bool().unwrap_or(true);
        let mut result = json!({"dry_run":dry});
        let patches = match name {
            "list_object_declarations" => return Ok(declarations(doc, a)),
            "register_object" => {
                let (id, patch) = registration(doc, a["path"].as_str().context("path")?)?;
                result["structure_id"] = json!(id.0);
                vec![patch]
            }
            "edit_spline_run" => {
                let run = spline_run(r, a)?;
                if run.kind == 5 {
                    let mut remaining = MESH_TEXT_LIMIT;
                    let mut slices = Vec::with_capacity(run.loft.len());
                    for (pos, mesh) in &run.loft {
                        let mut report = mesh_report(mesh, a, &mut remaining)?;
                        report["track_pos"] = json!(pos.0);
                        slices.push(report);
                    }
                    return Ok(
                        json!({"dry_run":true,"changed":false,"rail":run.rail,"slices":slices}),
                    );
                }
                result["placements"] = json!(run.array.len());
                run.changes
            }
            _ => anyhow::bail!("unknown object operation"),
        };
        let mut next = doc.clone();
        next.batch(&patches)?;
        if let Some(id) = result["structure_id"].as_i64() {
            let entry = next
                .index()
                .assets
                .structure(StructureKind::FreeObj, StructureId(i32::try_from(id)?))
                .context("registration did not produce a FreeObj declaration")?;
            ensure!(entry.exists, "registered object could not be resolved");
        }
        let diff = r.history.preview(next.clone(), &[])?;
        let scene = RouteScene::build(&next)?;
        if !dry && !diff.is_empty() {
            r.history
                .commit(next, self.work.current.as_ref().map(|s| s.node))?;
            self.present(scene, None);
        }
        result["changed"] = json!(!diff.is_empty());
        result["diff"] = json!(diff);
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn omsi_pack_uses_scenery_folder_even_for_nested_models() {
        for (path, expected) in [
            (
                "Sceneryobjects/kelvin1324/model/st_BT_ShaTinStation_13o2_.o3d",
                "kelvin1324",
            ),
            (
                "Sceneryobjects/kelvin1324/model/st_BT_ShaTinStation_13o2/_.o3d",
                "kelvin1324",
            ),
            (
                "OMSI 2/SCENERYOBJECTS/沙田 Station/model/part.O3D",
                "沙田 Station",
            ),
            ("Sceneryobjects/CON/model/part.o3d", "part"),
            ("Sceneryobjects/kelvin1324/model/Tower.obj", "Tower"),
            ("model/Station sign.o3d", "Station_sign"),
        ] {
            assert_eq!(suggested_pack(Path::new(path)), expected, "{path}");
        }
    }

    #[test]
    fn import_folder_is_one_new_component() {
        assert!(valid_folder("沙田 Station_1"));
        for invalid in [
            "",
            "..",
            "a/b",
            r"..\model",
            "CON",
            "Lpt2",
            "A,2",
            "dir ",
            "C:",
        ] {
            assert!(!valid_folder(invalid));
        }
    }
    #[test]
    fn object_previews_use_native_meshes_and_registered_library_paths() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let folder = temp.path().join("Railway/Object");
        fs::create_dir_all(folder.join("Buildings"))?;
        let routes = temp.path().join("Railway/Route");
        fs::create_dir_all(&routes)?;
        let path = folder.join("Buildings/Tower.csv");
        let source = "CreateMeshBuilder\nAddVertex,0,0,0\nAddVertex,100,0,0\nAddVertex,0,0,100\nAddFace,0,1,2\n";
        fs::write(&path, source)?;
        fs::write(routes.join("other.csv"), source)?;
        let (data, result) = import_preview(&json!({
            "path":path,"units":"cm","flip_z":true,"mesh_format":"b3d"
        }))?;
        for format in ["csv", "b3d"] {
            let dest = temp.path().join(format);
            let args = json!({"path":path,"mesh_format":format,"output_dir":dest});
            let converted = convert_pack(&args)?;
            assert_eq!(converted["verified"], true);
            assert_eq!(converted["suggested_folder"], "Tower");
            assert_eq!(
                bve_formats::read_mesh_file(&dest.join(format!("model.{format}")))?
                    .triangle_count(),
                1
            );
            assert!(convert_pack(&args).is_err());
        }
        assert_eq!(fs::read_to_string(&path)?, source);
        let bounds = data.mesh.bounds().context("bounds")?;
        assert_eq!(bounds.min.z, -1.);
        assert_eq!(bounds.max.x, 1.);
        assert_eq!(result["triangles"], 1);
        assert_eq!(
            bve_formats::parse_b3d(
                result["mesh_text"].as_str().context("mesh")?,
                Path::new("Tower.b3d")
            )?
            .triangle_count(),
            1
        );
        assert!(import_preview(&json!({"path":path,"units":"px"})).is_err());
        let mut budget = 4;
        assert!(mesh_report(&data.mesh, &json!({"mesh_format":"csv"}), &mut budget).is_err());
        let mut doc = RouteDocument::from_text(
            routes.join("route.csv"),
            "With Track\n0,.Pitch 0\n100,.Pitch 0",
        )?;
        for invalid in [
            "../Object/Buildings/Tower.csv",
            "other.csv",
            "Buildings/Tower.csv,.Pitch 1",
            "Buildings/Tower.csv\n.Pitch 1",
            "Buildings/missing.csv",
        ] {
            assert!(registration(&doc, invalid).is_err(), "{invalid}");
        }
        let (id, patch) = registration(&doc, r"Buildings\Tower.csv")?;
        doc.batch(&[patch])?;
        let page = declarations(&doc, &json!({"keyword":"tower","kind":"freeobj"}));
        assert_eq!(page["total"], 1);
        assert_eq!(page["items"][0]["structure_id"], id.0);
        assert_eq!(page["items"][0]["exists"], true);
        assert_eq!(declarations(&doc, &json!({"offset":1}))["items"], json!([]));
        assert_eq!(fs::read_to_string(&path)?, source);
        assert_eq!(fs::read_dir(folder.join("Buildings"))?.count(), 1);
        Ok(())
    }
    #[test]
    fn spline_command_plans_are_non_destructive_and_undoable() -> Result<()> {
        let doc = RouteDocument::from_text(
            "route.csv",
            "Structure.FreeObj(7) post.b3d\nWith Track\n0,.Curve 300\n100,.Pitch 0",
        )?;
        let mut route = LoadedRoute {
            scene: RouteScene::build(&doc)?,
            history: crate::edits::History::new(doc),
            library: AssetLibrary::new(),
            route_warnings: vec![],
        };
        let free = spline_run(
            &route,
            &json!({"kind":"FreeObj","structure_id":7,"start_m":0,"end_m":75,"step_m":5,"x0":1,"tangent":true}),
        )?;
        assert_eq!(free.array.len(), 15);
        let mut next = route.history.doc.clone();
        next.batch(&free.changes)?;
        assert_eq!(next.index().free_objects.len(), 15);
        assert!(!route.history.preview(next.clone(), &[])?.is_empty());
        assert!(route.history.doc.index().free_objects.is_empty());
        route.history.commit(next, None)?;
        assert!(route.history.step(false, None)?.is_some());
        assert!(route.history.doc.index().free_objects.is_empty());
        for profile in [
            "box",
            "trough",
            "barrier",
            "slab",
            "platform",
            "-2,0;2,0;2,-1;-2,-1",
        ] {
            let loft = spline_run(
                &route,
                &json!({"kind":"loft","profile":profile,"start_m":0,"end_m":75}),
            )?;
            assert_eq!(loft.loft.len(), 3);
            assert!(loft.temp.is_none() && loft.array.is_empty() && loft.changes.is_empty());
        }
        for invalid in [
            json!({"kind":"loft","start_m":0,"end_m":75,"dry_run":false}),
            json!({"kind":"loft","start_m":0,"end_m":75,"profile":"bad"}),
            json!({"kind":"freeobj","structure_id":7,"start_m":0,"end_m":75,"step_m":0}),
            json!({"kind":"wall","start_m":0,"end_m":75}),
        ] {
            assert!(spline_run(&route, &invalid).is_err(), "{invalid}");
        }
        Ok(())
    }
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
