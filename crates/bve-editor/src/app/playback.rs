//! Cache animation programs independently from the GPU meshes referenced by their states.
use super::*;
use crate::renderer::Extra;
use bve_core::{
    traffic::{self, Car},
    Seconds,
};
use bve_formats::{AnimatedBlock, FunctionContext, ObjectBlock};
use std::collections::HashMap;
#[derive(Default)]
pub(super) struct Playback {
    programs: HashMap<AssetKey, Vec<LayerProgram>>,
    cars: HashMap<String, Vec<(Car, Option<AssetKey>)>>,
}
struct LayerProgram {
    parent: DMat4,
    object: Box<ObjectBlock>,
    states: Vec<Option<AssetKey>>,
    last: Option<[f64; 5]>,
    active: Option<(AssetKey, DMat4, [f64; 2])>,
}
impl LayerProgram {
    fn eval(&mut self, vars: [f64; 5]) -> Option<(AssetKey, DMat4, [f64; 2])> {
        if self.last.is_some_and(|v| {
            v == vars
                || v[1..] == vars[1..]
                    && vars[0] >= v[0]
                    && vars[0] - v[0] < self.object.refresh_rate
        }) {
            return self.active.clone();
        }
        self.last = Some(vars);
        self.active = None;
        let o = &self.object;
        let [time, distance, speed, doors, aspect] = vars;
        let ctx = FunctionContext::new()
            .with_variable("time", time)
            .with_variable("trackdistance", distance)
            .with_variable("speed", speed / 3.6)
            .with_variable("speedometer", speed / 3.6)
            .with_variable("doors", doors)
            .with_variable("leftdoors", doors)
            .with_variable("rightdoors", doors)
            .with_variable("section", aspect)
            .with_variable("distancenextstation", 100.);
        let value = |e: &Option<bve_formats::FunctionExpr>| {
            e.as_ref()
                .map(|f| f.evaluate(&ctx))
                .filter(|n| n.is_finite())
                .unwrap_or_default()
        };
        let i = o
            .state_function
            .as_ref()
            .map_or(Some(0), |f| f.evaluate_state(&ctx, self.states.len()))?;
        let key = self.states.get(i)?.clone()?;
        let local = self.parent
            * DMat4::from_translation(
                DVec3::from(o.position)
                    + DVec3::new(
                        value(&o.translate_x_function),
                        value(&o.translate_y_function),
                        value(&o.translate_z_function),
                    ),
            )
            * DMat4::from_rotation_z(value(&o.rotate_z_function))
            * DMat4::from_rotation_y(value(&o.rotate_y_function))
            * DMat4::from_rotation_x(value(&o.rotate_x_function));
        self.active = Some((
            key,
            local,
            [
                value(&o.texture_shift_x_function).rem_euclid(1.),
                value(&o.texture_shift_y_function).rem_euclid(1.),
            ],
        ));
        self.active.clone()
    }
}
fn compile(
    path: &Path,
    ctx: &LoadContext,
    parent: DMat4,
    out: &mut Vec<LayerProgram>,
    depth: usize,
) -> bool {
    if depth > 12 {
        return false;
    }
    let Ok(blocks) = bve_formats::read_animated(path).and_then(|d| d.blocks()) else {
        return false;
    };
    let dir = path.parent().unwrap_or(Path::new("."));
    let resolve = |s: &str| ctx.resolve_reference(dir, s, &["animated", "b3d", "csv", "x", "obj"]);
    let mut dynamic = false;
    for b in blocks {
        match b {
            AnimatedBlock::Object(object) => {
                dynamic |= [
                    &object.state_function,
                    &object.rotate_x_function,
                    &object.rotate_y_function,
                    &object.rotate_z_function,
                    &object.translate_x_function,
                    &object.translate_y_function,
                    &object.translate_z_function,
                    &object.texture_shift_x_function,
                    &object.texture_shift_y_function,
                ]
                .iter()
                .any(|f| {
                    f.as_ref()
                        .is_some_and(bve_formats::FunctionExpr::is_dynamic)
                });
                let states = object
                    .states
                    .iter()
                    .map(|s| resolve(s).map(AssetKey::new))
                    .collect();
                out.push(LayerProgram {
                    parent,
                    object,
                    states,
                    last: None,
                    active: None,
                })
            }
            AnimatedBlock::Include(inc) => {
                for f in inc.files {
                    if let Some(p) = resolve(&f) {
                        let m = parent * DMat4::from_translation(inc.position.into());
                        if p.extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("animated"))
                        {
                            dynamic |= compile(&p, ctx, m, out, depth + 1)
                        } else {
                            let doc = "[Object]\nStates=static.csv";
                            if let Ok(blocks) =
                                bve_formats::parse_animated(doc, path).and_then(|d| d.blocks())
                            {
                                for b in blocks {
                                    if let AnimatedBlock::Object(object) = b {
                                        out.push(LayerProgram {
                                            parent: m,
                                            object,
                                            states: vec![Some(AssetKey::new(&p))],
                                            last: None,
                                            active: None,
                                        })
                                    }
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    dynamic
}
impl Playback {
    pub fn reset_traffic(&mut self) {
        self.cars.clear()
    }
    fn ensure(&mut self, r: &mut LoadedRoute, key: &AssetKey) {
        if self.programs.contains_key(key) {
            return;
        }
        let mut layers = vec![];
        if compile(
            key.path(),
            &LoadContext::from_document(&r.history.doc),
            DMat4::IDENTITY,
            &mut layers,
            0,
        ) {
            let children = layers
                .iter()
                .flat_map(|l| l.states.iter().flatten().cloned())
                .collect();
            r.load_missing(children);
        } else {
            layers.clear()
        }
        self.programs.insert(key.clone(), layers);
    }
    pub fn emit(
        &mut self,
        renderer: &mut RouteRenderer,
        key: &AssetKey,
        world: DMat4,
        vars: [f64; 5],
        alpha: f32,
    ) {
        let tint = [1., 1., 1., alpha];
        if let Some(program) = self.programs.get_mut(key).filter(|v| !v.is_empty()) {
            for layer in program {
                if let Some((k, m, uv)) = layer.eval(vars) {
                    renderer.extras.push(Extra {
                        key: Some(k),
                        world: world * m,
                        tint,
                        uv,
                    })
                }
            }
        } else {
            renderer.extras.push(Extra {
                key: Some(key.clone()),
                world,
                tint,
                uv: [0.; 2],
            })
        }
    }
    pub fn prepare(&mut self, r: &mut LoadedRoute, key: &AssetKey) {
        r.load_missing(vec![key.clone()]);
        if key
            .path()
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("animated"))
        {
            self.ensure(r, key)
        }
    }
    fn train(
        &mut self,
        r: &mut LoadedRoute,
        renderer: &mut RouteRenderer,
        train: &timetable::Train,
        vars: [f64; 5],
    ) {
        let dir = &train.name;
        if !self.cars.contains_key(dir) {
            let folder = r
                .history
                .doc
                .asset_roots()
                .train_roots()
                .into_iter()
                .map(|root| root.join(dir.replace('\\', "/")))
                .find(|p| !dir.is_empty() && p.is_dir());
            let read = |name: &str| {
                folder
                    .as_ref()
                    .and_then(|p| bve_formats::read_text_file(&p.join(name), None).ok())
                    .map(|t| t.text)
                    .unwrap_or_default()
            };
            let mut cars = Vec::new();
            for car in traffic::consist(&read("train.dat"), &read("extensions.cfg")) {
                let key = folder
                    .as_ref()
                    .map(|p| p.join(car.object.replace('\\', "/")))
                    .filter(|p| p.is_file())
                    .map(AssetKey::new);
                if let Some(k) = &key {
                    self.prepare(r, k)
                }
                cars.push((car, key));
            }
            self.cars.insert(dir.clone(), cars);
        }
        let Some(cars) = self.cars.get(dir) else {
            return;
        };
        let mut distance = 0.;
        let mut pieces = vec![];
        for i in 0..cars.len() {
            let (car, key) = &cars[if train.reverse { cars.len() - 1 - i } else { i }];
            let length = car.length.0;
            let center = TrackPos(
                train.pos.0
                    + if train.back {
                        distance + length * 0.5
                    } else {
                        -distance - length * 0.5
                    },
            );
            distance += length;
            let Some(mut m) = car.frame(&r.scene.spline, train.rail, center, train.back) else {
                continue;
            };
            if train.reverse {
                m *= DMat4::from_rotation_y(std::f64::consts::PI)
            }
            if let Some(k) = key.as_ref().filter(|k| r.library.has_geometry(k)) {
                pieces.push((k.clone(), m));
                continue;
            }
            let mut cube = |x, y, z, w, h, d, tint| {
                renderer.extras.push(Extra {
                    key: None,
                    world: crate::procedural::marker_box(
                        m,
                        DVec3::new(x, y, z),
                        DVec3::new(w, h, d),
                    ),
                    uv: [0.; 2],
                    tint,
                })
            };
            cube(
                0.,
                1.94,
                0.,
                2.94,
                3.35,
                length - 0.36,
                [0.77, 0.83, 0.88, 1.],
            );
            cube(
                0.,
                2.42,
                0.,
                2.97,
                0.94,
                length - 0.32,
                [0.08, 0.18, 0.26, 1.],
            );
            cube(
                0.,
                1.79,
                0.,
                2.98,
                0.2,
                length - 0.31,
                [0.05, 0.55, 0.84, 1.],
            );
            for x in [-1., 1.] {
                if i == 0 {
                    cube(
                        x,
                        1.4,
                        length / 2. - 0.13,
                        0.28,
                        0.2,
                        0.18,
                        [1., 1., 0.85, 1.],
                    )
                }
                if i + 1 == cars.len() {
                    cube(
                        x,
                        1.4,
                        -length / 2. + 0.13,
                        0.28,
                        0.2,
                        0.18,
                        [1., 0.04, 0., 1.],
                    )
                }
            }
        }
        for (key, m) in pieces {
            self.emit(renderer, &key, m, vars, 1.)
        }
    }
}
impl Studio {
    pub fn vars(&self) -> [f64; 5] {
        [
            self.time,
            self.distance,
            self.speed,
            self.doors,
            self.section as f64,
        ]
    }
}
impl EditorApp {
    pub(super) fn update_extras(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        rect: egui::Rect,
        pose: CameraPose,
    ) {
        self.renderer.extras.clear();
        self.renderer.hidden.clear();
        self.ghost(ui, response, rect, pose);
        let Some(r) = &mut self.route else { return };
        let vars = self.studio.vars();
        let trains = self.studio.table.trains(Seconds(vars[0]));
        let live = &mut self.studio.live;
        for train in &trains {
            live.train(r, &mut self.renderer, train, vars)
        }
        let pending = r
            .library
            .assets
            .iter()
            .filter(|(k, a)| a.stats.animated && !live.programs.contains_key(*k))
            .take(3)
            .map(|(k, _)| k.clone())
            .collect::<Vec<_>>();
        for k in pending {
            live.ensure(r, &k)
        }
        let idx = r.history.doc.index();
        for p in &r.scene.placements {
            let Some(a) = r.library.get(&p.asset) else {
                continue;
            };
            if !a.stats.animated || live.programs.get(&p.asset).is_none_or(Vec::is_empty) {
                continue;
            }
            self.renderer.hidden.insert(p.entity);
            let e = &r.scene.entities[p.entity];
            if !self.settings.visibility.layers.is_visible(e.layer)
                || pose.position.distance(p.world.w_axis.truncate())
                    > self.settings.draw_distance_m + 200.
            {
                continue;
            }
            let mut v = vars;
            if let Some(section) = e
                .provenance
                .node
                .and_then(|n| idx.sigfs.iter().find(|s| s.origin.node == n))
                .and_then(|s| s.resolved_section(&idx.sections))
            {
                if let Some((_, aspect)) = self.work.preview.filter(|(id, _)| *id == section) {
                    v[4] = aspect as f64
                } else if let Some(aspect) = trains
                    .iter()
                    .filter(|t| t.pre)
                    .filter_map(|t| traffic::aspect(&idx.sections, section, t.pos))
                    .min()
                {
                    v[4] = aspect as f64
                }
            }
            live.emit(&mut self.renderer, &p.asset, p.world, v, 1.);
        }
        for (k, m) in &self.studio.objects.array {
            live.emit(&mut self.renderer, k, *m, vars, 0.55)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gpu_playback_pages_and_moving_consist() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        for (name, color) in [("first", "255,0,0"), ("second", "0,255,0")] {
            std::fs::write(dir.join(format!("{name}.csv")),format!("CreateMeshBuilder\nAddVertex,-1,-1,0\nAddVertex,1,-1,0\nAddVertex,1,1,0\nAddVertex,-1,1,0\nAddFace2,0,1,2,3\nSetColor,{color}"))?;
        }
        let path = dir.join("pids.animated");
        std::fs::write(
            &path,
            "[Object]\nStates=first.csv,second.csv\nStateFunction=mod[floor[time/5],2]\n",
        )?;
        let key = AssetKey::new(path);
        let doc=RouteDocument::from_text(dir.join("route.csv"),"With Track\n0,.RailStart 10002;4;0,.Curve 300,.PreTrain 00.0000\n300,.PreTrain 00.0010")?;
        let mut scene = RouteScene::build(&doc)?;
        scene.placements.clear();
        scene.entities.clear();
        scene.track_polyline.clear();
        let mut r = LoadedRoute {
            scene,
            history: crate::edits::History::new(doc),
            library: AssetLibrary::new(),
            route_warnings: vec![],
        };
        let mut live = Playback::default();
        live.prepare(&mut r, &key);
        let gpu = crate::headless::create_gpu_context()?;
        let scope = gpu
            .device
            .push_error_scope(eframe::wgpu::ErrorFilter::Validation);
        let mut renderer = RouteRenderer::new(&gpu.device, &gpu.queue);
        renderer.ensure_target(160, 90);
        renderer.upload_all(&r.library);
        let pose = CameraPose::from_basis(DVec3::Y * 3., DVec3::Z, DVec3::Y, 0.7, 0.1, 500.)
            .context("camera")?;
        let settings = RenderSettings {
            alignment: false,
            fullbright: true,
            ..Default::default()
        };
        let mut table = timetable::Table::default();
        table.refresh(&r.history.doc, &Default::default());
        for time in [0., 5.] {
            renderer.extras.clear();
            let vars = [time, 0., 0., 0., 0.];
            live.emit(
                &mut renderer,
                &key,
                DMat4::from_translation(DVec3::new(0., 3., 5.)),
                vars,
                1.,
            );
            let trains = table.trains(Seconds(time));
            assert_eq!(trains.len(), 1);
            live.train(&mut r, &mut renderer, &trains[0], vars);
            if time > 0. {
                assert!(renderer.extras.len() >= 19);
            }
            let _ = renderer.render(&FrameInput {
                scene: &r.scene,
                library: &r.library,
                pose: &pose,
                settings: &settings,
                selected_entity: None,
            });
            let rgba = renderer.read_target_rgba().map_err(anyhow::Error::msg)?;
            let i = (45 * 160 + 80) * 4;
            assert_eq!(
                &rgba[i..i + 3],
                if time == 0. {
                    &[255, 0, 0]
                } else {
                    &[0, 255, 0]
                }
            );
        }
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
        Ok(())
    }
    #[test]
    fn clock_refresh_and_pages() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        for name in ["one.csv", "two.csv"] {
            std::fs::write(dir.join(name), "CreateMeshBuilder")?
        }
        let path = dir.join("pids.animated");
        std::fs::write(&path,"[Object]\nStates=one.csv,two.csv\nStateFunction=mod[floor[time/5],2]\nRefreshRate=0.5\nTextureShiftXFunction=time/10\nTranslateYFunction=doors\n")?;
        let mut layers = vec![];
        let ctx = LoadContext {
            route_dir: dir.into(),
            object_roots: vec![],
        };
        assert!(compile(&path, &ctx, DMat4::IDENTITY, &mut layers, 0));
        let p = &mut layers[0];
        let a = p.eval([0.; 5]).context("first")?;
        let same = p.eval([0.2, 0., 0., 0., 0.]).context("cache")?;
        assert_eq!(a, same);
        let b = p.eval([5., 0., 0., 1., 0.]).context("second")?;
        assert_ne!(a.0, b.0);
        assert_eq!(b.2, [0.5, 0.]);
        assert_eq!(b.1.w_axis.y, 1.);
        assert_eq!(p.eval([0.; 5]), Some(a));
        Ok(())
    }
}
