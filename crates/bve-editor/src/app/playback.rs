//! Cache animation programs independently from the GPU meshes referenced by their states.
use super::*;
use crate::assembly::{local_motion, sampled_time, ANIMATED_EXTENSIONS, MESH_EXTENSIONS};
use crate::renderer::Extra;
use bve_core::{
    traffic::{self, Car},
    Seconds,
};
use bve_formats::{AnimatedBlock, FunctionContext, FunctionKey, ObjectBlock};
use std::collections::HashMap;
type Controls = std::collections::BTreeMap<String, f64>;
#[derive(Default)]
pub(super) struct Bench {
    key: Option<AssetKey>,
    names: std::collections::BTreeSet<String>,
    cycle: bool,
    elapsed: f64,
    manual: Controls,
}
fn phase(t: f64) -> f64 {
    let t = t.rem_euclid(9.);
    let k = ((t - 1.).min(8. - t) / 2.).clamp(0., 1.);
    k * k * (3. - 2. * k)
}
impl Bench {
    fn bind(&mut self, key: &AssetKey, live: &Playback) -> bool {
        let Some(program) = live.programs.get(key) else {
            return false;
        };
        if self.key.as_ref() != Some(key) {
            *self = Self {
                key: Some(key.clone()),
                names: program.names.clone(),
                ..Default::default()
            };
        }
        true
    }

    pub(super) fn operation(
        &mut self,
        key: &AssetKey,
        live: &Playback,
        time: f64,
        a: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        anyhow::ensure!(
            self.bind(key, live),
            "no loaded animation on selected asset"
        );
        let mut manual = if a["reset"] == true {
            Controls::new()
        } else {
            self.manual.clone()
        };
        if let Some(variables) = a["variables"].as_object() {
            for (name, raw) in variables {
                anyhow::ensure!(
                    self.names.contains(name),
                    "unknown animation variable {name}"
                );
                let value = raw.as_f64().context("numeric animation input required")?;
                anyhow::ensure!(
                    value.is_finite() && value.abs() <= 3_600_000.,
                    "animation input outside range"
                );
                manual.insert(name.clone(), value);
            }
        }
        self.manual = manual;
        if a["reset"] == true || a.get("variables").is_some() {
            self.cycle = false;
        }
        if let Some(on) = a["cycle"].as_bool() {
            self.cycle = on;
            self.elapsed = 0.;
        }
        Ok(
            serde_json::json!({"names":self.names,"cycle":self.cycle,"values":self.values(key,time)}),
        )
    }

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        l: Locale,
        key: &AssetKey,
        live: &Playback,
        vars: [f64; 5],
    ) {
        if !self.bind(key, live) {
            return;
        }
        let t = |a, b| tr(l, a, b);
        ui.group(|ui| {
            ui.strong(t("Object animation bench", "物件動畫測試台"));
            if self.names.is_empty() {
                ui.label(t("No variable inputs", "沒有動態變數"));
                return;
            }
            if ui
                .toggle_value(
                    &mut self.cycle,
                    t(
                        "▶ Cycle doors / pages",
                        "▶ 自動循環測試物件動畫（開門／翻頁預覽）",
                    ),
                )
                .clicked()
            {
                self.elapsed = 0.;
            }
            let values = self.values(key, vars[0]);
            egui::ScrollArea::vertical()
                .id_salt("bench")
                .max_height((self.names.len() as f32 * 49.).min(174.))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for name in &self.names {
                        let (label, end, unit, initial) = match name.as_str() {
                            "leftdoors" => (t("Left PSD", "左車門／幕門"), 1., "", vars[3]),
                            "rightdoors" => (t("Right PSD", "右車門／幕門"), 1., "", vars[3]),
                            "doors" => (t("Doors", "車門"), 1., "", vars[3]),
                            "distance" | "trackdistance" => {
                                (t("Train distance", "列車距離"), 500., " m", vars[1])
                            }
                            "section" => (t("Section aspect", "信號區間燈號"), 8., "", vars[4]),
                            "time" => (t("Time", "時間"), 86400., " s", vars[0]),
                            "speed" | "speedometer" => {
                                (t("Speed", "車速"), 60., " m/s", vars[2] / 3.6)
                            }
                            _ if name.starts_with("pluginstate") => {
                                (t("Plugin state", "插件狀態"), 255., "", 0.)
                            }
                            _ => ("", 100., "", 0.),
                        };
                        let mut v = values.get(name).copied().unwrap_or(initial);
                        ui.label(format!("{label}  {name}"));
                        ui.horizontal(|ui| {
                            if ui
                                .add(egui::Slider::new(&mut v, 0.0..=end).suffix(unit))
                                .changed()
                            {
                                self.cycle = false;
                                self.manual.insert(name.clone(), v);
                            }
                            if ui.small_button(t("Reset", "重設")).clicked() {
                                self.cycle = false;
                                self.manual.remove(name);
                            }
                        });
                    }
                });
        });
    }
    pub fn tick(&mut self, dt: f32) {
        if self.cycle {
            self.elapsed += dt as f64
        }
    }
    pub fn values(&self, key: &AssetKey, time: f64) -> Controls {
        if self.key.as_ref() != Some(key) {
            return Controls::new();
        }
        if !self.cycle {
            return self.manual.clone();
        }
        let k = phase(self.elapsed);
        self.names
            .iter()
            .map(|n| {
                (
                    n.clone(),
                    match n.as_str() {
                        "time" => time + self.elapsed,
                        "distance" | "trackdistance" => 25. * (1. - k),
                        "section" => (k * 3.).round(),
                        _ => k,
                    },
                )
            })
            .collect()
    }
}
fn sides(d: &str) -> [f64; 2] {
    match d.trim().to_ascii_uppercase().as_str() {
        "-1" | "L" => [1., 0.],
        "R" | "1" => [0., 1.],
        "B" | "2" => [1., 1.],
        _ => [0., 0.],
    }
}
#[derive(Debug, PartialEq)]
struct Dwell {
    at: f64,
    rail: RailIndex,
    doors: [f64; 2],
}
impl Dwell {
    fn player(at: f64, doors: &str) -> Self {
        Self {
            at,
            rail: RailIndex(0),
            doors: sides(doors),
        }
    }
}
fn dwells(studio: &Studio, idx: &bve_core::RouteIndex) -> Vec<Dwell> {
    let mut out = vec![];
    if studio.manual {
        return out;
    }
    for station in &idx.stations {
        let dwell = station.stop_duration.map_or(15., |v| v.0);
        let dep = timetable::token(&station.departure_time).map(|v| v.0 as f64);
        let Some(a) = timetable::token(&station.arrival_time)
            .map(|v| v.0 as f64)
            .or_else(|| dep.map(|t| t - dwell))
        else {
            continue;
        };
        let end = dep.unwrap_or(a + dwell);
        let intervals = studio
            .table
            .services
            .iter()
            .filter(|(_, _, s)| s.mode != traffic::ServiceMode::Scripted)
            .map(|(_, _, s)| s.interval.0);
        for dt in std::iter::once(0.)
            .chain(studio.table.interval.iter().map(|v| *v as f64))
            .chain(intervals)
        {
            let t = studio.time + dt;
            if t >= a && t < end {
                out.push(Dwell::player(station.track_pos.0, &station.doors))
            }
        }
    }
    // Repeated waypoints at one mileage delimit a PreTrain stop.
    for pair in studio.table.pre.windows(2) {
        let [(a, start), (b, end)] = [pair[0], pair[1]];
        if start == end && studio.time >= a.0 as f64 && studio.time < (b.0 as f64) {
            if let Some(station) = idx
                .stations
                .iter()
                .rev()
                .find(|s| s.track_pos <= start && start.0 - s.track_pos.0 <= 325.)
            {
                out.push(Dwell::player(station.track_pos.0, &station.doors))
            }
        }
    }
    for (_, _, service) in &studio.table.services {
        if let Some((pos, rail, back)) = studio.table.sample_service(service, Seconds(studio.time))
        {
            if let Some(stop) = service
                .stops
                .iter()
                .find(|w| !w.point && w.pos == pos && w.rail == rail && w.dwell.0 > 0)
            {
                let mut d = match stop.doors.trim().to_ascii_lowercase().as_str() {
                    "l" | "left" => [1., 0.],
                    "r" | "right" => [0., 1.],
                    "b" | "both" => [1., 1.],
                    side => {
                        let side = side.parse::<i32>().unwrap_or_default();
                        [f64::from(side < 0), f64::from(side > 0)]
                    }
                };
                if back {
                    d.reverse()
                }
                out.push(Dwell {
                    at: pos.0,
                    rail,
                    doors: d,
                });
            }
        }
    }
    out
}
#[derive(PartialEq)]
struct Inputs {
    vars: [f64; 5],
    manual: bool,
    preview: Option<(bve_core::SectionIndex, u32)>,
    selected: Option<EntityId>,
    bench: Controls,
}

#[derive(Default)]
pub(super) struct Playback {
    inputs: Option<Inputs>,
    trains: Vec<timetable::Train>,
    dwell: Vec<Dwell>,
    consist: Vec<Extra>,
    animated: Option<Vec<usize>>,
    evaluated: HashMap<usize, Vec<Extra>>,

    pub controls: Controls,
    programs: HashMap<AssetKey, Program>,
    cars: HashMap<String, Vec<(Car, Option<AssetKey>)>>,
}
#[derive(Default)]
struct Program {
    names: std::collections::BTreeSet<String>,
    layers: Vec<LayerProgram>,
}

enum State {
    Mesh(AssetKey),
    Assembly(Vec<LayerProgram>),
}

#[derive(Default)]
struct LayerProgram {
    parent: DMat4,
    // A direct mesh in [Include] has no object or formulas.
    object: Option<Box<ObjectBlock>>,
    states: Vec<Option<State>>,
    previous: Controls,
    reads_time: bool,
    last: Option<[f64; 5]>,
    active: Option<(usize, DMat4, [f64; 2])>,
}
impl LayerProgram {
    fn eval(
        &mut self,
        mut vars: [f64; 5],
        controls: &Controls,
    ) -> Option<(usize, DMat4, [f64; 2])> {
        let Some(o) = &self.object else {
            return Some((0, self.parent, [0.; 2]));
        };
        if self.reads_time {
            vars[0] = sampled_time(
                controls.get("time").copied().unwrap_or(vars[0]),
                o.refresh_rate,
            );
        }
        if *controls == self.previous
            && self
                .last
                .is_some_and(|v| v[1..] == vars[1..] && (!self.reads_time || vars[0] == v[0]))
        {
            return self.active;
        }
        self.previous.clone_from(controls);
        self.last = Some(vars);
        self.active = None;
        let [time, distance, speed, doors, aspect] = vars;
        let mut ctx = FunctionContext::new()
            .with_variable("distance", distance)
            .with_variable("time", time)
            .with_variable("trackdistance", distance)
            .with_variable("speed", speed / 3.6)
            .with_variable("speedometer", speed / 3.6)
            .with_variable("doors", doors)
            .with_variable("leftdoors", doors)
            .with_variable("rightdoors", doors)
            .with_variable("section", aspect)
            .with_variable("distancenextstation", 100.);
        for (k, v) in controls {
            if k != "time" {
                ctx.set_variable(k, *v)
            }
        }
        ctx.set_variable("totalstates", o.states.len() as f64);
        let i = o
            .state_function
            .as_ref()
            .map_or(Some(0), |f| f.evaluate_state(&ctx, self.states.len()))?;
        self.states.get(i)?.as_ref()?;
        let (motion, shift) = local_motion(o, |key| {
            o.function(key).map_or(key.neutral(), |f| f.evaluate(&ctx))
        });
        let local = self.parent * motion;
        self.active =
            (local.is_finite() && shift.is_finite()).then_some((i, local, shift.to_array()));
        self.active
    }
}

// A state can itself contain several moving layers. Cache each local transform
// independently so a parent's RefreshRate never throttles its children.
fn emit_layers(
    layers: &mut [LayerProgram],
    vars: [f64; 5],
    controls: &Controls,
    world: DMat4,
    uv: DVec2,
    tint: [f32; 4],
    extras: &mut Vec<Extra>,
) {
    for layer in layers {
        let Some((i, m, shift)) = layer.eval(vars, controls) else {
            continue;
        };
        let world = world * m;
        let uv = uv + DVec2::from(shift);
        if !world.is_finite() || !uv.is_finite() {
            continue;
        }
        match &mut layer.states[i] {
            Some(State::Mesh(key)) => extras.push(Extra {
                key: Some(key.clone()),
                world,
                tint,
                uv: [uv.x.rem_euclid(1.), uv.y.rem_euclid(1.)],
            }),
            Some(State::Assembly(children)) => {
                emit_layers(children, vars, controls, world, uv, tint, extras)
            }
            None => {}
        }
    }
}

struct Compiler<'a> {
    ctx: &'a LoadContext,
    stack: Vec<PathBuf>,
    remaining: usize,
    meshes: Vec<AssetKey>,
    names: std::collections::BTreeSet<String>,
}
fn compile(path: &Path, ctx: &LoadContext) -> (Program, Vec<AssetKey>) {
    let mut compiler = Compiler {
        ctx,
        stack: vec![],
        remaining: 513,
        meshes: vec![],
        names: Default::default(),
    };
    let root = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let layers = compiler.layers(root, DMat4::IDENTITY);
    compiler.names.remove("totalstates");
    compiler.names.remove("pi");
    if compiler.names.is_empty() {
        return (Program::default(), vec![]);
    }
    (
        Program {
            names: compiler.names,
            layers,
        },
        compiler.meshes,
    )
}
impl Compiler<'_> {
    fn source(&mut self, path: PathBuf, parent: DMat4) -> State {
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("animated"))
        {
            State::Assembly(self.layers(path, parent))
        } else {
            let key = AssetKey::new(path);
            self.meshes.push(key.clone());
            State::Mesh(key)
        }
    }

    fn layers(&mut self, path: PathBuf, parent: DMat4) -> Vec<LayerProgram> {
        if self.stack.len() >= 12 || self.stack.contains(&path) || self.remaining == 0 {
            return vec![];
        }
        self.remaining -= 1;
        let Ok(blocks) = bve_formats::read_animated(&path).and_then(|d| d.blocks()) else {
            return vec![];
        };
        let dir = path.parent().unwrap_or(Path::new("."));
        self.stack.push(path.clone());
        let mut out = vec![];
        for b in blocks {
            match b {
                AnimatedBlock::Object(object) => {
                    let states = object
                        .states
                        .iter()
                        .map(|s| {
                            let resolved = self.ctx.resolve_reference(dir, s, MESH_EXTENSIONS)?;
                            Some(self.source(resolved, DMat4::IDENTITY))
                        })
                        .collect();
                    let mut reads_time = false;
                    for formula in FunctionKey::ALL
                        .into_iter()
                        .filter_map(|key| object.function(key))
                    {
                        let vars = formula.referenced_variables();
                        reads_time |= vars.contains("time");
                        self.names.extend(vars);
                    }
                    out.push(LayerProgram {
                        reads_time,
                        parent: parent * DMat4::from_translation(object.position.into()),
                        object: Some(object),
                        states,
                        ..Default::default()
                    })
                }
                AnimatedBlock::Include(inc) => {
                    let m = parent * DMat4::from_translation(inc.position.into());
                    for f in inc.files {
                        let Some(p) = self.ctx.resolve_reference(dir, &f, ANIMATED_EXTENSIONS)
                        else {
                            continue;
                        };
                        match self.source(p, m) {
                            State::Assembly(layers) => out.extend(layers),
                            mesh => out.push(LayerProgram {
                                parent: m,
                                states: vec![Some(mesh)],
                                ..Default::default()
                            }),
                        }
                    }
                }
                _ => {}
            }
        }
        self.stack.pop();
        out
    }
}
impl Playback {
    pub fn invalidate(&mut self) {
        self.inputs = None;
        self.animated = None;
        self.evaluated.clear();
    }
    pub fn reset_traffic(&mut self) {
        self.invalidate();
        self.cars.clear()
    }
    fn ensure(&mut self, r: &mut LoadedRoute, key: &AssetKey) {
        if self.programs.contains_key(key) {
            return;
        }
        let (program, children) = compile(key.path(), &LoadContext::from_document(&r.history.doc));
        if !children.is_empty() {
            r.load_missing(children);
        }
        self.programs.insert(key.clone(), program);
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
        if let Some(program) = self.programs.get_mut(key).filter(|v| !v.layers.is_empty()) {
            emit_layers(
                &mut program.layers,
                vars,
                &self.controls,
                world,
                DVec2::ZERO,
                tint,
                &mut renderer.extras,
            );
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
            let ai = read("train.ai");
            let dat = if ai.is_empty() { read("train.dat") } else { ai };
            for car in traffic::consist(&dat, &read("extensions.cfg")) {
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
        for (key, world) in pieces {
            renderer.extras.push(Extra {
                key: Some(key),
                world,
                uv: [0.; 2],
                tint: [1.; 4],
            });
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
        if !self.streaming {
            self.studio.bench.tick(self.last_dt);
            self.studio.turn.tick(self.last_dt);
        }
        self.scene_extras(rect, pose, 3);
    }
    pub(super) fn scene_extras(&mut self, rect: egui::Rect, pose: CameraPose, mut budget: usize) {
        let Some(r) = &mut self.route else { return };
        let vars = self.studio.vars();
        // Avoid racing the planned batch for ownership of shared decoded textures.
        // Its static state still draws while streaming.
        if self.streaming {
            return;
        }

        let inputs = Inputs {
            vars,
            manual: self.studio.manual,
            preview: self.work.preview,
            selected: self.selected,
            bench: self
                .studio
                .bench
                .key
                .as_ref()
                .map(|k| self.studio.bench.values(k, vars[0]))
                .unwrap_or_default(),
        };
        if self.studio.live.inputs.as_ref() != Some(&inputs) {
            let dwell = dwells(&self.studio, r.history.doc.index());
            let trains = self.studio.table.trains(Seconds(vars[0]));
            let live = &mut self.studio.live;
            let first = self.renderer.extras.len();
            for train in &trains {
                live.train(r, &mut self.renderer, train)
            }
            live.consist = self.renderer.extras.split_off(first);
            live.dwell = dwell;
            live.trains = trains;
            live.inputs = Some(inputs);
            live.evaluated.clear();
        }
        let live = &mut self.studio.live;
        let frustum = crate::culling::Frustum::from_camera(&pose, f64::from(rect.aspect_ratio()));
        let settings = crate::culling::CullSettings {
            draw_distance_m: self.settings.draw_distance_m,
            frustum_cull: true,
        };
        let visible = |bounds| crate::culling::is_aabb_visible(&bounds, &pose, &frustum, &settings);
        let consist = std::mem::take(&mut live.consist);
        for car in &consist {
            if let Some(key) = &car.key {
                if r.library
                    .get(key)
                    .is_some_and(|a| visible(a.local_bounds().transformed(car.world)))
                {
                    live.emit(&mut self.renderer, key, car.world, vars, 1.);
                }
            } else {
                self.renderer.extras.push(car.clone());
            }
        }
        live.consist = consist;
        let animated = live.animated.take().unwrap_or_else(|| {
            r.scene
                .placements
                .iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    r.library
                        .get(&p.asset)
                        .is_some_and(|a| a.stats.animated)
                        .then_some(i)
                })
                .collect()
        });

        for &i in &animated {
            let p = &r.scene.placements[i];
            let e = &r.scene.entities[p.entity];
            if !self.settings.visibility.layers.is_visible(e.layer) || !visible(e.bounds) {
                continue;
            }
            if !live.programs.contains_key(&p.asset) {
                if budget == 0 {
                    continue;
                }
                let key = p.asset.clone();
                live.ensure(r, &key);
                budget -= 1;
            }
            let p = &r.scene.placements[i];
            if live
                .programs
                .get(&p.asset)
                .is_none_or(|program| program.layers.is_empty())
            {
                continue;
            }
            self.renderer.hidden.insert(p.entity);
            if let Some(cached) = live.evaluated.get(&i) {
                self.renderer.extras.extend_from_slice(cached);
                continue;
            }
            let e = &r.scene.entities[p.entity];
            let idx = r.history.doc.index();
            let trains = &live.trains;
            let dwell = &live.dwell;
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
            if let Some(stop) = dwell
                .iter()
                .filter(|d| d.rail.0 == e.rail && (d.at - e.track_pos).abs() <= 325.)
                .min_by(|a, b| {
                    (a.at - e.track_pos)
                        .abs()
                        .total_cmp(&(b.at - e.track_pos).abs())
                })
            {
                let [left, right] = stop.doors;
                v[1] = 0.;
                v[2] = 0.;
                v[3] = left.max(right);
                live.controls.insert("leftdoors".into(), left);
                live.controls.insert("rightdoors".into(), right);
            }
            if self.selected == Some(p.entity) {
                live.controls
                    .extend(self.studio.bench.values(&p.asset, v[0]));
            }
            let start = self.renderer.extras.len();
            live.emit(&mut self.renderer, &p.asset, p.world, v, 1.);
            if !self.studio.play {
                live.evaluated
                    .insert(i, self.renderer.extras[start..].to_vec());
            }
            live.controls.clear();
        }
        live.animated = Some(animated);
        for (k, m) in &self.studio.objects.array {
            if !r
                .library
                .get(k)
                .is_some_and(|a| visible(a.local_bounds().transformed(*m)))
            {
                continue;
            }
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
            live.train(&mut r, &mut renderer, &trains[0]);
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
    fn door_bench_and_timetable() -> Result<()> {
        let d = RouteDocument::from_text(
            "route.csv",
            "With Track\n0,.Sta NHUH;10.3000;10.3030;0;R\n500,.Pitch 0",
        )?;
        let mut studio = Studio::default();
        studio.time = 37805.;
        assert_eq!(dwells(&studio, d.index()), vec![Dwell::player(0., "R")]);
        studio.time += 30.;
        assert!(dwells(&studio, d.index()).is_empty());
        studio.table.pre = vec![(Clock(37830), TrackPos(20.)), (Clock(37845), TrackPos(20.))];
        assert_eq!(dwells(&studio, d.index()), vec![Dwell::player(0., "R")]);
        studio.manual = true;
        assert!(dwells(&studio, d.index()).is_empty());
        let f=bve_formats::parse_function("If[distance < 40, (0.5 - 0.5 * Cos[Min[Max[(rightdoors - 0.12) / 0.68, 0], 1] * 3.14159265]) * 1.1, pluginstate[7]]")?;
        let key = AssetKey::new("door.animated");
        let mut b = Bench {
            cycle: true,
            key: Some(key.clone()),
            names: f.referenced_variables(),
            ..Default::default()
        };
        assert!(b.names.contains("pluginstate[7]"));
        for (t, want) in [(0., 0.), (4., 1.1), (9., 0.)] {
            b.elapsed = t;
            let mut ctx = FunctionContext::new();
            for (k, v) in b.values(&key, 0.) {
                ctx.set_variable(k, v)
            }
            assert!((f.evaluate(&ctx) - want).abs() < 1e-5)
        }
        Ok(())
    }
    #[test]
    fn clock_only_ticks_skip_non_time_layers_without_staling_controls() -> Result<()> {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("panel.csv"), "CreateMeshBuilder")?;
        let path = dir.path().join("doors.animated");
        std::fs::write(
            &path,
            concat!(
                "[Object]\nStates=panel.csv\nTranslateXFunction=doors\n",
                "[Object]\nStates=panel.csv\nTextureShiftXFunction=mod[Time/10,1]\n",
            ),
        )?;
        let mut layers = compile(&path, &LoadContext::default()).0.layers;
        let vars = |time, doors| [time, 0., 0., doors, 0.];
        let mut controls = Controls::new();
        let door = &mut layers[0];
        assert!(!door.reads_time);
        let initial = door.eval(vars(1., 0.), &controls).context("door")?;
        assert_eq!(door.eval(vars(100., 0.), &controls), Some(initial));
        assert_eq!(door.last, Some(vars(1., 0.)));
        let moved = door.eval(vars(100., 1.), &controls).context("moved")?;
        assert_eq!(moved.1.w_axis.x, 1.);
        controls.insert("doors".into(), 0.5);
        let manual = door.eval(vars(100., 1.), &controls).context("manual")?;
        assert_eq!(manual.1.w_axis.x, 0.5);
        let clock = &mut layers[1];
        assert!(clock.reads_time);
        let first = clock.eval(vars(1., 0.), &controls).context("clock")?;
        let second = clock.eval(vars(2., 0.), &controls).context("clock tick")?;
        assert_ne!(first.2, second.2);
        Ok(())
    }

    #[test]
    fn nested_layers_match_snapshot_and_sample_their_own_clocks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("root.animated");
        std::fs::write(dir.path().join("mesh.csv"), "CreateMeshBuilder")?;
        std::fs::write(&root, "[Include]\nPosition=1,2,3\nparent.animated\n")?;
        std::fs::write(
            dir.path().join("parent.animated"),
            concat!(
                "[Object]\nStates=child.animated\nRefreshRate=10\n",
                "TranslateXDirection=0,2,0\nTranslateXFunction=mod[time,100]\n",
                "RotateXDirection=0,2,0\nRotateXFunction=pi/2\n",
                "TextureShiftXDirection=0,1\nTextureShiftXFunction=-0.25\n",
            ),
        )?;
        std::fs::write(
            dir.path().join("child.animated"),
            concat!(
                "[Include]\nroot.animated\n",
                "[Object]\nStates=mesh.csv\nRefreshRate=0.5\n",
                "TrackFollowerFunction=mod[time,10]+doors\n",
                "TextureShiftYDirection=1,0\nTextureShiftYFunction=1.5\n",
            ),
        )?;
        let ctx = LoadContext::default();
        let snapshot =
            crate::assembly::assemble_animated(&root, &ctx).map_err(anyhow::Error::msg)?;
        let (mut program, meshes) = compile(&root, &ctx);
        assert_eq!(meshes.len(), 1);
        assert!(program.names.contains("doors"));
        assert!(!program.names.contains("pi"));
        let mut render = |time, controls: &Controls| -> Result<Extra> {
            let mut extras = vec![];
            emit_layers(
                &mut program.layers,
                [time, 0., 0., 0., 0.],
                controls,
                DMat4::IDENTITY,
                DVec2::ZERO,
                [1.; 4],
                &mut extras,
            );
            assert_eq!(extras.len(), 1);
            extras.pop().context("mesh")
        };
        let mut controls = Controls::new();
        let first = render(66428.49, &controls)?;
        assert_eq!(first.world, snapshot.parts[0].local_transform);
        assert_eq!(first.uv, snapshot.parts[0].uv_shift);
        assert_eq!(first.uv, [0.5, 0.75]);
        assert!(
            first
                .world
                .w_axis
                .truncate()
                .distance(DVec3::new(9., 42., 3.))
                < 1e-9
        );
        let next = render(66428.5, &controls)?;
        assert_eq!(next.world.w_axis.x, 9.5);
        assert_eq!(render(66428.1, &controls)?.world, first.world);
        controls.insert("time".into(), 66428.6);
        controls.insert("doors".into(), 1.);
        assert_eq!(render(0., &controls)?.world.w_axis.x, 10.5);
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
        let ctx = LoadContext {
            route_dir: dir.into(),
            object_roots: vec![],
            ..Default::default()
        };
        let mut layers = compile(&path, &ctx).0.layers;
        let p = &mut layers[0];
        let a = p.eval([0.; 5], &Controls::new()).context("first")?;
        let same = p
            .eval([0.2, 0., 0., 0., 0.], &Controls::new())
            .context("cache")?;
        assert_eq!(a, same);
        let b = p
            .eval([5., 0., 0., 1., 0.], &Controls::new())
            .context("second")?;
        assert_ne!(a.0, b.0);
        assert_eq!(b.2, [0.5, 0.]);
        assert_eq!(b.1.w_axis.y, 1.);
        assert_eq!(p.eval([0.; 5], &Controls::new()), Some(a));
        Ok(())
    }
}
