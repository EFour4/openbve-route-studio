//! Isolated authoring session over a route placement. World space stays f64.
use super::*;
use crate::asset::{self, TextureKey};
use crate::renderer::Extra;
use anyhow::{bail, ensure};
use bve_formats::Mesh;
use egui::{Color32, Key};
use serde_json::{json, Value};
#[cfg(test)]
use std::fs;
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

mod animation;
mod mesh;
mod panels;
mod save;
#[cfg(test)]
mod tests;
mod viewport;
use animation::AnimationEditor;
use mesh::MeshEditor;
use viewport::{Gesture, Mode, Tool};

enum Document {
    Mesh(Box<MeshEditor>),
    Animated(Box<AnimationEditor>),
}

pub(super) fn consume_shortcut(i: &mut egui::InputState, mods: egui::Modifiers, key: Key) -> bool {
    let mut found = false;
    i.events.retain(|event| {
        if let egui::Event::Key {
            key: pressed,
            pressed: true,
            repeat,
            modifiers,
            ..
        } = event
        {
            if *pressed == key && modifiers.matches_exact(mods) {
                found |= !*repeat;
                return false;
            }
        }
        true
    });
    found
}

fn is_animated(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("animated"))
}

fn mesh_summary(mesh: &Mesh) -> Value {
    json!({"type":"mesh","vertices":mesh.vertex_count(),"faces":mesh.face_count(),"triangles":mesh.triangle_count(),
        "bounds":mesh.bounds(),"submeshes":mesh.submeshes.iter().enumerate().map(|(index,m)|json!({
            "index":index,"name":m.name,"vertices":m.vertices.len(),"faces":m.faces.len(),"double_sided":m.faces.iter().filter(|f|f.double_sided).count(),
            "material":m.material,"color_key":m.material.transparent_color,"lines":[m.provenance.first_line,m.provenance.last_line]
        })).collect::<Vec<_>>()})
}

struct Review {
    plan: save::Plan,
    destination: PathBuf,
    replace: bool,
    diff: String,
}
pub(super) struct Editor {
    path: PathBuf,
    original: save::Source,
    doc: Document,
    entity: Option<EntityId>,
    world: DMat4,
    copies: usize,
    protected: bool,
    part_center: Option<DVec3>,
    old_view: (CameraMode, OrbitState, RenderSettings),
    uploaded: Option<u64>,
    textures: Arc<Mutex<HashSet<TextureKey>>>,
    context: LoadContext,
    mode: Mode,
    tool: Tool,
    wire: bool,
    grid: bool,
    gesture: Option<Gesture>,
    delta: DVec3,
    review: Option<Review>,
    leaving: bool,
    pub(super) message: Option<String>,
}

impl Editor {
    fn dirty(&self) -> bool {
        match &self.doc {
            Document::Mesh(v) => v.dirty() || v.pending(),
            Document::Animated(v) => v.dirty() || v.pending(),
        }
    }
    fn pending(&self) -> bool {
        match &self.doc {
            Document::Animated(v) => v.pending(),
            Document::Mesh(v) => v.pending(),
        }
    }
    pub(super) fn status(&self) -> Value {
        json!({"path":self.path,"entity":self.entity,"dirty":self.dirty(),"references":self.copies})
    }
    fn step(&mut self, redo: bool) {
        if self.pending() || self.gesture.is_some() {
            return;
        }
        match &mut self.doc {
            Document::Mesh(v) => {
                if redo {
                    v.redo()
                } else {
                    v.undo()
                }
            }
            Document::Animated(v) => {
                if redo {
                    v.redo()
                } else {
                    v.undo()
                }
            }
        }
    }
    fn review(&mut self, destination: PathBuf, replace: bool) -> Result<()> {
        ensure!(
            !self.pending(),
            "Apply or discard the field first / 請先套用或捨棄欄位變更"
        );
        ensure!(
            !replace || self.path != destination,
            "Choose a new file / 請選擇新檔案"
        );
        self.original.check()?;
        let plan = match &self.doc {
            Document::Mesh(m) => save::Plan::mesh(&self.path, &destination, &m.mesh)?,
            Document::Animated(v) => save::Plan::animated(&self.path, &destination, v.bytes()?)?,
        };
        self.review = Some(Review {
            diff: plan.diff(),
            plan,
            destination,
            replace,
        });
        Ok(())
    }
}

impl EditorApp {
    pub(super) fn inspect_asset_mesh(&self, a: &Value) -> Result<Value> {
        ensure!(
            a.get("path").is_none_or(Value::is_string) && a.get("id").is_none_or(Value::is_u64),
            "expected a path string or nonnegative entity id"
        );
        let requested = a["path"].as_str().map(Path::new);
        let id = a["id"].as_u64().map(usize::try_from).transpose()?;
        ensure!(requested.is_none() || id.is_none(), "use path or id");
        let current = self.local.as_deref();
        let path = if let Some(path) = requested {
            path.to_owned()
        } else if let Some(ed) = current.filter(|_| id.is_none()) {
            ed.path.clone()
        } else {
            let id = id
                .or(self.selected)
                .context("select an asset or specify path or entity id")?;
            self.route
                .as_ref()
                .and_then(|r| r.scene.entity(id))
                .and_then(|e| e.asset.as_ref()?.key.as_ref())
                .context("no associated mesh")?
                .path()
                .to_owned()
        };
        let path = path.canonicalize()?;
        let active = current.filter(|ed| ed.path == path);
        let mut result = if let Some(ed) = active {
            match &ed.doc {
                Document::Animated(v) => v.summary(),
                Document::Mesh(m) => mesh_summary(&m.mesh),
            }
        } else if is_animated(&path) {
            AnimationEditor::open(&path)?.summary()
        } else {
            mesh_summary(&asset::editable_mesh(&path)?)
        };
        if !result.is_object() {
            result = json!({"objects":result});
        }
        result["path"] = json!(path);
        result["dirty"] = json!(active.is_some_and(Editor::dirty));
        if is_animated(&path) {
            result["type"] = json!("animated");
        }
        Ok(result)
    }

    pub(super) fn open_local(&mut self, path: Option<PathBuf>) {
        if let Err(err) = self.begin_local(path) {
            self.last_error = Some(format!("{err:#}"));
            logging::record(Level::Warn, "asset", format!("{err:#}"));
        }
    }
    fn begin_local(&mut self, path: Option<PathBuf>) -> Result<()> {
        self.require_idle()?;
        let r = self.route.as_ref().context("Open a route / 請先開啟路線")?;
        let placement = if let Some(p) = &path {
            let key = AssetKey::new(p);
            r.scene
                .placements
                .iter()
                .find(|v| Some(v.entity) == self.selected && v.asset.path() == key.path())
        } else {
            let id = self.selected.context("Select an asset / 請選擇物件")?;
            Some(
                r.scene
                    .placements
                    .iter()
                    .find(|v| v.entity == id)
                    .context("Select a mesh or animation / 請選擇網格或動畫")?,
            )
        };
        let path = path
            .or_else(|| placement.map(|v| v.asset.path().to_owned()))
            .context("asset path")?
            .canonicalize()?;
        let original = save::Source::read(&path)?;
        let entity = placement.map(|p| p.entity);
        let key = AssetKey::new(&path);
        let copies = r
            .scene
            .placements
            .iter()
            .filter(|p| p.asset.path() == key.path())
            .count();
        let doc = if is_animated(&path) {
            Document::Animated(Box::new(AnimationEditor::open(&path)?))
        } else {
            let source = asset::editable_mesh(&path)?;
            source.validate().map_err(anyhow::Error::msg)?;
            Document::Mesh(Box::new(MeshEditor::new(&path, source)))
        };
        let camera = self.current_pose().context("camera")?;
        let world = placement.map_or_else(
            || DMat4::from_translation(camera.position + camera.forward * 12.),
            |v| v.world,
        );
        ensure!(
            world.is_finite() && world.determinant().abs() > 1e-12,
            "singular placement"
        );
        let mut ed = Editor {
            protected: crate::edits::check_destination(&path).is_err(),
            part_center: None,
            old_view: (self.mode, self.orbit, self.settings.clone()),
            world,
            entity,
            path,
            original,
            doc,
            copies,
            context: LoadContext::from_document(&r.history.doc),
            textures: Default::default(),
            uploaded: None,
            mode: Mode::Batch,
            tool: Tool::Translate,
            wire: true,
            grid: true,
            gesture: None,
            delta: DVec3::ZERO,
            review: None,
            leaving: false,
            message: None,
        };
        let (center, size) = match &ed.doc {
            Document::Mesh(m) => m
                .mesh
                .bounds()
                .map(|b| (world.transform_point3(b.center()), b.size().length())),
            Document::Animated(_) => entity
                .and_then(|id| r.scene.entity(id))
                .filter(|e| e.bounds.is_valid())
                .map(|e| (e.bounds.center(), e.bounds.size().length())),
        }
        .unwrap_or_else(|| (world.transform_point3(DVec3::ZERO), 5.));
        self.orbit = OrbitState {
            target: center,
            distance: (size * 1.2).clamp(1.5, 5000.),
            yaw: 2.6,
            pitch: 0.27,
        };
        if matches!(ed.doc, Document::Animated(_)) {
            ed.wire = false;
        }
        self.mode = CameraMode::Orbit;
        self.cached_pose = self.current_pose();
        self.settings.local_edit = true;
        self.settings.alignment = false;
        self.settings.visibility.show_grid = false;
        self.work.palette = false;
        self.work.placing = None;
        self.studio.preview = None;
        self.last_error = None;
        self.local = Some(Box::new(ed));
        self.local_extras();
        Ok(())
    }

    pub(super) fn leave_local(&mut self) {
        let Some(ed) = self.local.take() else { return };
        let key = AssetKey::local_edit(&ed.path);
        self.renderer.retire(std::slice::from_ref(&key));
        if let Some(r) = &mut self.route {
            r.library.assets.remove(&key);
        }
        self.renderer.hidden.clear();
        self.renderer.extras.clear();
        (self.mode, self.orbit, self.settings) = ed.old_view;
        self.mode_before_ui = self.mode;
        self.cached_pose = self.current_pose();
    }

    pub(super) fn local_extras(&mut self) {
        let (Some(ed), Some(r)) = (&mut self.local, &mut self.route) else {
            return;
        };
        let renderer = &mut self.renderer;
        renderer.extras.clear();
        renderer.hidden.clear();
        renderer.hidden.extend(ed.entity);
        match &ed.doc {
            Document::Mesh(m) => {
                let key = AssetKey::local_edit(&ed.path);
                if ed.uploaded != Some(m.revision) {
                    let preview = asset::preview_mesh(&ed.path, &m.mesh, &ed.context, &ed.textures);
                    renderer.upload_edit(&preview, r.library.assets.get(&key));
                    r.library.assets.insert(key.clone(), preview);
                    ed.uploaded = Some(m.revision);
                }
                renderer.extras.push(Extra {
                    key: Some(key),
                    world: ed.world,
                    tint: [1.; 4],
                    uv: [0.; 2],
                });
            }
            Document::Animated(anim) => {
                let selected = anim.preview_selected();
                let parts = anim.preview();
                let mut keys = Vec::new();
                let mut bounds = crate::geom::Aabb::empty();
                for (i, (path, local, uv)) in parts.into_iter().enumerate() {
                    let key = AssetKey::new(path);
                    if !r.library.assets.contains_key(&key) && !r.library.failed.contains_key(&key)
                    {
                        keys.push(key.clone());
                    }
                    let delta = if selected.get(i) == Some(&true) {
                        if let Some(asset) = r.library.assets.get(&key) {
                            bounds = bounds.union(asset.local_bounds().transformed(local));
                        }
                        ed.delta
                    } else {
                        DVec3::ZERO
                    };
                    renderer.extras.push(Extra {
                        key: Some(key),
                        world: ed.world * DMat4::from_translation(delta) * local,
                        uv,
                        tint: [1.; 4],
                    });
                }
                // Many PIDS objects put their origin at track level. Anchor the
                // handle to the visible state, while editing the authored Position.
                ed.part_center = bounds.is_valid().then(|| bounds.center());
                if !keys.is_empty() {
                    r.load_missing(keys);
                    renderer.upload_all(&r.library);
                }
            }
        }
    }

    fn save_local(&mut self, unlock: bool) -> Result<()> {
        ensure!(!self.streaming, "Wait for route loading / 請等待載入完成");
        let ed = self.local.as_mut().context("editor")?;
        let review = ed.review.as_ref().context("review")?;
        let dst = review.destination.clone();
        let target = if review.replace {
            let r = self.route.as_ref().context("route")?;
            ensure!(
                ed.entity.is_some() && ed.entity == self.selected,
                "Select the placement first / 請先選取要替換的擺放"
            );
            let node = ed
                .entity
                .and_then(|id| r.scene.entity(id))
                .and_then(|e| e.provenance.node)
                .context("Choose a FreeObj / 請選擇自由物件")?;
            ensure!(
                !dst.try_exists()?,
                "Choose an unused destination / 請選擇未使用的檔名"
            );
            let next = save::replacement(&r.history.doc, node, &dst)?;
            r.history.preview(next, &[])?;
            Some(node)
        } else {
            None
        };
        ed.original.check()?;
        review.plan.write(unlock)?;
        ed.review = None;
        logging::record(Level::Info, "asset", format!("saved {}", dst.display()));
        if dst == ed.path {
            ed.original = save::Source::read(&dst)?;
            match &mut ed.doc {
                Document::Mesh(m) => m.mark_saved(),
                Document::Animated(a) => a.mark_saved(),
            }
        }
        if let Some(node) = target {
            let r = self.route.as_mut().context("route")?;
            let next = save::replacement(&r.history.doc, node, &dst).with_context(|| {
                format!(
                    "Saved {}. Failed to replace placement / 已儲存，但無法替換擺放",
                    dst.display()
                )
            })?;
            let scene = RouteScene::build(&next)?;
            r.history.commit(next, Some(node))?;
            self.leave_local();
            self.present(scene, Some(node));
        }
        self.hot_reload(&dst)?;
        if let Some(ed) = &mut self.local {
            ed.message = Some(format!(
                "{} {}",
                tr(self.locale, "Saved", "已儲存"),
                dst.display()
            ));
        }
        Ok(())
    }

    fn hot_reload(&mut self, path: &Path) -> Result<()> {
        let r = self.route.as_mut().context("route")?;
        let source = AssetKey::new(path);
        let key = AssetKey::local_edit(path);
        let mut affected = r
            .library
            .assets
            .iter()
            .filter(|(k, v)| {
                **k != key
                    && (k.path() == source.path()
                        || v.parts
                            .iter()
                            .any(|p| asset::normalize_fs_path(&p.source_path) == source.path()))
            })
            .map(|(k, _)| k.clone())
            .collect::<Vec<_>>();
        affected.extend(
            r.library
                .failed
                .keys()
                .filter(|k| k.path() == source.path())
                .cloned(),
        );
        if affected.is_empty() {
            affected.push(source);
        }
        let results =
            asset::load_assets_blocking(&affected, &LoadContext::from_document(&r.history.doc));
        for result in &results {
            if let Err(e) = &result.result {
                bail!("Saved, reload failed / 已儲存但重新載入失敗 · {e}");
            }
        }
        self.renderer.retire(&affected);
        for result in results {
            r.library.insert(result);
        }
        self.renderer.upload_all(&r.library);
        r.scene.refresh_bounds(&r.library);
        self.studio.live.invalidate();
        self.pick_stale = true;
        self.pick_index = None;
        let revision = self.reload_notice["revision"].as_u64().unwrap_or_default() + 1;
        self.reload_notice = json!({"revision":revision,"path":path,"assets":affected.len()});
        logging::record(
            Level::Info,
            "asset",
            format!(
                "hot reload {} · {} variants",
                path.display(),
                affected.len()
            ),
        );
        Ok(())
    }
}
