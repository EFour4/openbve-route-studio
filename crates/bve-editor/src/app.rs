//! `eframe`/`egui` workspace for the Milestone 3 3D viewport.
//!
//! Layout: top toolbar, left route outliner, center 3D viewport, right read-only
//! inspector. The viewport is rendered offscreen by [`RouteRenderer`] and
//! displayed as an `egui` native texture, so the main scene has a real
//! depth/stencil target independent of egui's own render pass.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context as _, Result};
use bve_core::{RailIndex, RouteDocument};
use eframe::egui;
use eframe::wgpu;
use glam::{DVec2, DVec3};

use crate::asset::{AssetLibrary, AssetStream, LoaderEvent};
use crate::camera::{
    free_fly_pose, move_free_fly, orbit_pose, track_follow_pose, CameraMode, CameraPose,
    FreeFlyState, OrbitState, TrackCameraState, TrackView, DEFAULT_FAR, DEFAULT_FOV_Y_RAD,
    DEFAULT_NEAR, MAX_PITCH_RAD,
};
use crate::headless;
use crate::paths::LoadContext;
use crate::picking::{hit_kind_label, PickIndex, PickResult};
use crate::renderer::{
    fps_from_history, FrameInput, FrameStats, RenderSettings, RouteRenderer,
    DEFAULT_DRAW_DISTANCE_M, MAX_DRAW_DISTANCE_M, MIN_DRAW_DISTANCE_M,
};
use crate::scene::{
    AssetRef, BeaconInfo, Entity, EntityId, EntityKind, Layer, RouteScene, SceneCounts,
    SectionInfo, StationInfo,
};

const FRAME_HISTORY: usize = 120;
const PICK_MAX_DISTANCE_M: f64 = 120_000.0;
const NEARBY_DEFAULT_M: f64 = 250.0;
const NEARBY_MAX_ROWS: usize = 350;
const OUTLINER_MAX_ROWS: usize = 400;
const UPLOAD_BUDGET_MS: f64 = 6.0;
const DEFAULT_FLY_SPEED: f64 = 30.0;

/// Outliner category tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutlinerTab {
    Stations,
    Sections,
    Signals,
    Beacons,
    Nearby,
}

impl OutlinerTab {
    const ALL: [Self; 5] = [
        Self::Stations,
        Self::Sections,
        Self::Signals,
        Self::Beacons,
        Self::Nearby,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Stations => "Stations",
            Self::Sections => "Sections",
            Self::Signals => "Signals",
            Self::Beacons => "Beacons",
            Self::Nearby => "Nearby",
        }
    }
}

struct LoadedRoute {
    scene: RouteScene,
    library: AssetLibrary,
}

/// Main editor application state.
pub struct EditorApp {
    route: Option<LoadedRoute>,
    route_path: Option<PathBuf>,
    renderer: RouteRenderer,
    wgpu_state: eframe::egui_wgpu::RenderState,
    texture_id: Option<egui::TextureId>,
    registered_generation: u64,

    mode: CameraMode,
    mode_before_ui: CameraMode,
    cached_pose: Option<CameraPose>,
    track_pos: f64,
    track_rail: u8,
    track_view: TrackView,
    reference_track_pos: f64,
    fly: FreeFlyState,
    fly_speed: f64,
    orbit: OrbitState,

    selected: Option<EntityId>,
    selected_hit: Option<PickResult>,
    selected_jump: Option<usize>,
    pick_index: Option<PickIndex>,
    pick_stale: bool,
    pick_build_ms: f64,
    last_pick_ms: f64,

    settings: RenderSettings,
    stream: Option<AssetStream>,
    streaming: bool,
    stream_started: Instant,
    stream_elapsed_ms: Option<f64>,
    asset_events: usize,
    upload_budget_ms: f64,

    open_dialog: bool,
    path_input: String,
    last_error: Option<String>,
    route_load_ms: f64,
    scene_build_ms: f64,
    last_upload_ms: f64,

    frame_times: VecDeque<f32>,
    fps: f32,
    last_frame: Instant,
    last_dt: f32,
    last_stats: FrameStats,

    outliner_tab: OutlinerTab,
    outliner_filter: String,
    nearby_radius: f64,
}

impl EditorApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        wgpu_state: eframe::egui_wgpu::RenderState,
        initial_route: Option<PathBuf>,
    ) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let renderer = RouteRenderer::new(&wgpu_state.device, &wgpu_state.queue);
        let mut app = Self {
            route: None,
            route_path: None,
            renderer,
            wgpu_state,
            texture_id: None,
            registered_generation: 0,
            mode: CameraMode::TrackFollow,
            mode_before_ui: CameraMode::TrackFollow,
            cached_pose: None,
            track_pos: 0.0,
            track_rail: 0,
            track_view: TrackView::Cab,
            reference_track_pos: 0.0,
            fly: FreeFlyState {
                position: DVec3::new(0.0, 4.0, 0.0),
                yaw: 0.0,
                pitch: 0.0,
            },
            fly_speed: DEFAULT_FLY_SPEED,
            orbit: OrbitState {
                target: DVec3::new(0.0, 1.5, 20.0),
                distance: 20.0,
                yaw: 0.0,
                pitch: 0.2,
            },
            selected: None,
            selected_hit: None,
            selected_jump: None,
            pick_index: None,
            pick_stale: true,
            pick_build_ms: 0.0,
            last_pick_ms: 0.0,
            settings: RenderSettings::default(),
            stream: None,
            streaming: false,
            stream_started: Instant::now(),
            stream_elapsed_ms: None,
            asset_events: 0,
            upload_budget_ms: UPLOAD_BUDGET_MS,
            open_dialog: initial_route.is_none(),
            path_input: String::new(),
            last_error: None,
            route_load_ms: 0.0,
            scene_build_ms: 0.0,
            last_upload_ms: 0.0,
            frame_times: VecDeque::with_capacity(FRAME_HISTORY),
            fps: 0.0,
            last_frame: Instant::now(),
            last_dt: 0.016,
            last_stats: FrameStats::default(),
            outliner_tab: OutlinerTab::Stations,
            outliner_filter: String::new(),
            nearby_radius: NEARBY_DEFAULT_M,
        };
        if let Some(route) = initial_route {
            if let Err(error) = app.load_route(&route, false) {
                app.last_error = Some(format!("{error:#}"));
                app.path_input = route.display().to_string();
                app.open_dialog = true;
            }
        }
        app
    }

    /// Loads a route, builds its scene, resets streamed state, and starts
    /// non-blocking asset streaming. On failure the previous route is kept.
    fn load_route(&mut self, path: &Path, preserve_view: bool) -> Result<()> {
        let load_started = Instant::now();
        let document = RouteDocument::load(path)
            .with_context(|| format!("failed to load route {}", path.display()))?;
        let route_load_ms = load_started.elapsed().as_secs_f64() * 1000.0;
        let scene_started = Instant::now();
        let scene = RouteScene::build(&document).context("failed to plan route scene")?;
        let scene_build_ms = scene_started.elapsed().as_secs_f64() * 1000.0;
        let context = LoadContext::from_document(&document);
        let asset_keys = scene.asset_keys.clone();
        let stream = AssetStream::spawn(asset_keys, context).map_err(|error| anyhow!(error))?;
        let initial_track_pos = scene.initial_track_pos();
        let extent = scene.extent;
        let max_rail = scene
            .entities
            .iter()
            .map(|entity| entity.rail)
            .max()
            .unwrap_or(0);

        // Commit point: everything below cannot fail.
        self.renderer.reset_assets();
        self.pick_index = None;
        self.pick_stale = true;
        self.selected = None;
        self.selected_hit = None;
        self.selected_jump = None;
        self.last_pick_ms = 0.0;
        self.stream = Some(stream);
        self.streaming = true;
        self.stream_started = Instant::now();
        self.stream_elapsed_ms = None;
        self.asset_events = 0;
        self.route_load_ms = route_load_ms;
        self.scene_build_ms = scene_build_ms;
        self.route_path = Some(path.to_path_buf());
        self.path_input = path.display().to_string();
        self.last_error = None;
        self.open_dialog = false;
        self.last_stats = FrameStats::default();
        self.cached_pose = None;

        if preserve_view {
            self.track_pos = self.track_pos.clamp(0.0, extent);
            self.track_rail = self.track_rail.min(max_rail);
            self.reference_track_pos = self.track_pos;
        } else {
            self.mode = CameraMode::TrackFollow;
            self.mode_before_ui = CameraMode::TrackFollow;
            self.track_pos = initial_track_pos;
            self.track_rail = 0;
            self.track_view = TrackView::Cab;
            self.reference_track_pos = initial_track_pos;
            self.settings = RenderSettings::default();
            self.fly_speed = DEFAULT_FLY_SPEED;
            self.outliner_tab = OutlinerTab::Stations;
            self.outliner_filter.clear();
            self.nearby_radius = NEARBY_DEFAULT_M;
        }
        self.route = Some(LoadedRoute {
            scene,
            library: AssetLibrary::new(),
        });
        Ok(())
    }

    fn poll_stream(&mut self) {
        let Some(stream) = self.stream.as_ref() else {
            return;
        };
        let events = stream.drain();
        if events.is_empty() {
            return;
        }
        let mut finished = false;
        let mut changed = false;
        let mut failed_assets = 0_usize;
        for event in events {
            match event {
                LoaderEvent::Asset(result) => {
                    self.asset_events += 1;
                    if result.result.is_err() {
                        failed_assets += 1;
                    }
                    if let Some(route) = self.route.as_mut() {
                        route.library.insert(result);
                        changed = true;
                    }
                }
                LoaderEvent::Finished { elapsed_ms } => {
                    finished = true;
                    self.stream_elapsed_ms = Some(elapsed_ms);
                }
            }
        }
        if changed {
            if let Some(route) = self.route.as_mut() {
                route.scene.refresh_bounds(&route.library);
            }
            self.pick_stale = true;
        }
        if failed_assets > 0 {
            self.last_error = Some(format!(
                "{failed_assets} asset(s) failed to parse; see inspector route summary/checkerboard fallbacks"
            ));
        }
        if finished {
            self.streaming = false;
            self.stream = None;
        }
    }

    fn upload_pending(&mut self) {
        let Some(route) = self.route.as_ref() else {
            return;
        };
        let stats = self
            .renderer
            .upload_pending(&route.library, self.upload_budget_ms);
        self.last_upload_ms = stats.elapsed_ms;
    }

    fn current_pose(&self) -> Option<CameraPose> {
        let route = self.route.as_ref()?;
        match self.mode {
            CameraMode::TrackFollow => {
                let state = TrackCameraState {
                    track_pos: self.track_pos,
                    rail: RailIndex(self.track_rail),
                    view: self.track_view,
                };
                track_follow_pose(
                    &route.scene.spline,
                    &state,
                    DEFAULT_FOV_Y_RAD,
                    DEFAULT_NEAR,
                    DEFAULT_FAR,
                )
                .or_else(|| {
                    track_follow_pose(
                        &route.scene.spline,
                        &TrackCameraState {
                            track_pos: self.track_pos,
                            rail: RailIndex(0),
                            view: self.track_view,
                        },
                        DEFAULT_FOV_Y_RAD,
                        DEFAULT_NEAR,
                        DEFAULT_FAR,
                    )
                })
            }
            CameraMode::FreeFly => Some(free_fly_pose(
                &self.fly,
                DEFAULT_FOV_Y_RAD,
                DEFAULT_NEAR,
                DEFAULT_FAR,
            )),
            CameraMode::Orbit => {
                orbit_pose(&self.orbit, DEFAULT_FOV_Y_RAD, DEFAULT_NEAR, DEFAULT_FAR)
            }
        }
    }

    fn sync_mode(&mut self, previous: CameraMode) {
        if self.mode == previous {
            return;
        }
        let pose = self.cached_pose;
        match self.mode {
            CameraMode::FreeFly => {
                if let Some(pose) = pose {
                    self.fly = free_from_pose(&pose);
                } else {
                    self.fly = FreeFlyState {
                        position: DVec3::new(0.0, 4.0, self.track_pos),
                        yaw: 0.0,
                        pitch: 0.0,
                    };
                }
            }
            CameraMode::Orbit => {
                if let Some(pose) = pose {
                    self.init_orbit_from_pose(&pose);
                } else {
                    self.orbit = OrbitState {
                        target: DVec3::new(0.0, 1.5, self.track_pos + 20.0),
                        distance: 20.0,
                        yaw: 0.0,
                        pitch: 0.2,
                    };
                }
            }
            CameraMode::TrackFollow => {
                self.reference_track_pos = self.track_pos;
            }
        }
    }

    fn init_orbit_from_pose(&mut self, pose: &CameraPose) {
        let selected_bounds = self
            .selected
            .and_then(|selected| {
                self.route
                    .as_ref()
                    .and_then(|route| route.scene.entity(selected))
            })
            .map(|entity| entity.bounds)
            .filter(|bounds| bounds.is_valid());
        let (target, distance) = if let Some(bounds) = selected_bounds {
            let size = bounds.size().length();
            (bounds.center(), (size * 1.15).clamp(3.0, 800.0))
        } else {
            (pose.position + pose.forward * 30.0, 30.0_f64)
        };
        let dir = target - pose.position;
        let dir = if dir.length_squared() > 1.0e-9 {
            dir.normalize()
        } else {
            pose.forward
        };
        let yaw = (-dir.x).atan2(-dir.z);
        let pitch = (-dir.y).clamp(-1.3, 1.3).asin();
        self.orbit = OrbitState {
            target,
            distance: distance.max(0.5),
            yaw,
            pitch,
        };
    }

    fn frame_entity(&mut self, entity_id: EntityId) {
        let Some(route) = self.route.as_ref() else {
            return;
        };
        let Some(entity) = route.scene.entity(entity_id) else {
            return;
        };
        let bounds = entity.bounds;
        if !bounds.is_valid() {
            return;
        }
        let center = bounds.center();
        let size = bounds.size().length();
        let pose = self.cached_pose.or_else(|| self.current_pose());
        let (yaw, pitch) = if let Some(pose) = pose {
            let dir = center - pose.position;
            let dir = if dir.length_squared() > 1.0e-9 {
                dir.normalize()
            } else {
                pose.forward
            };
            ((-dir.x).atan2(-dir.z), (-dir.y).clamp(-1.25, 1.25).asin())
        } else {
            (0.0, 0.25)
        };
        self.orbit = OrbitState {
            target: center,
            distance: (size * 1.25).clamp(2.5, 900.0),
            yaw,
            pitch,
        };
        self.mode = CameraMode::Orbit;
        self.selected = Some(entity_id);
        self.selected_hit = None;
    }

    fn jump_to_station(&mut self, station_index: usize) {
        let Some(route) = self.route.as_ref() else {
            return;
        };
        let Some(station) = route.scene.station_jumps.get(station_index) else {
            return;
        };
        let target = station.track_pos;
        let entity = station.entity;
        self.mode = CameraMode::TrackFollow;
        self.track_rail = 0;
        self.track_pos = target;
        self.reference_track_pos = target;
        self.selected = Some(entity);
        self.selected_hit = None;
        self.selected_jump = Some(station_index);
    }

    fn update_fps(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;
        let dt = if dt.is_finite() {
            dt.clamp(0.000_5, 0.5)
        } else {
            0.016
        };
        self.last_dt = dt;
        if self.frame_times.len() >= FRAME_HISTORY {
            self.frame_times.pop_front();
        }
        self.frame_times.push_back(dt);
        let history: Vec<f32> = self.frame_times.iter().copied().collect();
        self.fps = fps_from_history(&history, history.len());
    }

    fn ensure_pick_index(&mut self) {
        if !self.pick_stale && self.pick_index.is_some() {
            return;
        }
        let started = Instant::now();
        self.pick_index = self
            .route
            .as_ref()
            .map(|route| PickIndex::build(&route.scene, &route.library));
        self.pick_build_ms = started.elapsed().as_secs_f64() * 1000.0;
        self.pick_stale = false;
    }

    fn pick_at(&mut self, ray: &crate::geom::Ray) {
        self.ensure_pick_index();
        let pick_started = Instant::now();
        let hit = {
            let Some(route) = self.route.as_ref() else {
                return;
            };
            self.pick_index.as_ref().and_then(|index| {
                index.pick(
                    ray,
                    &route.scene,
                    &route.library,
                    &self.settings.visibility,
                    PICK_MAX_DISTANCE_M,
                )
            })
        };
        self.last_pick_ms = pick_started.elapsed().as_secs_f64() * 1000.0;
        match hit {
            Some(hit) => {
                let entity_id = hit.entity;
                let should_frame = self.mode == CameraMode::Orbit;
                self.selected = Some(entity_id);
                if should_frame {
                    self.frame_entity(entity_id);
                }
                self.selected_hit = Some(hit);
            }
            None => {
                self.selected = None;
                self.selected_hit = None;
            }
        }
    }

    fn on_primary_click(
        &mut self,
        response: &egui::Response,
        rect: egui::Rect,
        pixels_per_point: f32,
        pose: &CameraPose,
    ) {
        let Some(position) = response.interact_pointer_pos() else {
            return;
        };
        let viewport = DVec2::new(
            f64::from(rect.width()) * f64::from(pixels_per_point),
            f64::from(rect.height()) * f64::from(pixels_per_point),
        );
        let pixel = DVec2::new(
            f64::from(position.x - rect.left()) * f64::from(pixels_per_point),
            f64::from(position.y - rect.top()) * f64::from(pixels_per_point),
        );
        let Some(ray) = pose.pixel_ray(pixel, viewport) else {
            return;
        };
        self.pick_at(&ray);
    }

    fn handle_viewport_input(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        rect: egui::Rect,
        pixels_per_point: f32,
    ) {
        let alt = ui.input(|input| input.modifiers.alt);
        let shift = ui.input(|input| input.modifiers.shift);
        let wants_keyboard = ui.ctx().egui_wants_keyboard_input();
        let scroll = if response.hovered() {
            ui.input(|input| input.smooth_scroll_delta.y)
        } else {
            0.0
        };
        if scroll.abs() > 0.01 {
            match self.mode {
                CameraMode::Orbit => {
                    let factor = (-f64::from(scroll) * 0.0015).exp();
                    self.orbit.distance = (self.orbit.distance * factor).clamp(0.5, 5_000.0);
                }
                CameraMode::FreeFly => {
                    let factor = (f64::from(scroll) * 0.0025).exp();
                    self.fly_speed = (self.fly_speed * factor).clamp(5.0, 500.0);
                }
                CameraMode::TrackFollow => {}
            }
        }

        // Free-fly right-mouse look.
        if self.mode == CameraMode::FreeFly {
            // Right-mouse drag is the primary look gesture. Left-drag is also
            // accepted as a trackpad-friendly fallback (a plain click still
            // picks, because egui only reports clicks when the pointer did not
            // move past the drag threshold).
            let left_look_drag = response.dragged_by(egui::PointerButton::Primary) && !alt;
            let (look_down, delta) = ui.input(|input| {
                (
                    input.pointer.button_down(egui::PointerButton::Secondary) || left_look_drag,
                    input.pointer.delta(),
                )
            });
            if look_down && delta != egui::Vec2::ZERO {
                self.fly.yaw += f64::from(delta.x) * 0.0035;
                self.fly.pitch = (self.fly.pitch - f64::from(delta.y) * 0.0035)
                    .clamp(-MAX_PITCH_RAD, MAX_PITCH_RAD);
            }
        }

        // Orbit: Alt + left drag rotates around the target. Plain left-drag is
        // also accepted in Orbit mode (a click still picks; a drag orbits).
        let _ = alt;
        if self.mode == CameraMode::Orbit && response.dragged_by(egui::PointerButton::Primary) {
            let delta = ui.input(|input| input.pointer.delta());
            if delta != egui::Vec2::ZERO {
                self.orbit.yaw += f64::from(delta.x) * 0.007;
                self.orbit.pitch =
                    (self.orbit.pitch - f64::from(delta.y) * 0.007).clamp(-1.35, 1.35);
            }
        }

        // Free-fly WASD/QE movement.
        if self.mode == CameraMode::FreeFly && !wants_keyboard {
            let (forward, right, up) = ui.input(|input| {
                let forward = axis(input.key_down(egui::Key::W), input.key_down(egui::Key::S));
                let right = axis(input.key_down(egui::Key::D), input.key_down(egui::Key::A));
                let up = axis(input.key_down(egui::Key::E), input.key_down(egui::Key::Q));
                (forward, right, up)
            });
            if forward != 0.0 || right != 0.0 || up != 0.0 {
                let boost = if shift { 4.0 } else { 1.0 };
                move_free_fly(
                    &mut self.fly,
                    forward,
                    right,
                    up,
                    f64::from(self.last_dt.clamp(0.001, 0.05)),
                    self.fly_speed,
                    boost,
                );
            }
        }

        // F frames the selected entity (or marker) and switches to Orbit.
        if !wants_keyboard && ui.input(|input| input.key_pressed(egui::Key::F)) {
            if let Some(selected) = self.selected {
                self.frame_entity(selected);
                ui.ctx().request_repaint();
            }
        }

        let _ = (rect, pixels_per_point);
    }

    fn draw_toolbar(&mut self, ui: &mut egui::Ui) {
        let route_info = self.route.as_ref().map(|route| {
            (
                route.scene.extent,
                route.scene.station_jumps.clone(),
                route
                    .scene
                    .entities
                    .iter()
                    .map(|entity| entity.rail)
                    .max()
                    .unwrap_or(0),
                route.scene.asset_keys.len(),
                route.library.loaded_count(),
                route.library.failed_count(),
                route.scene.entities.len(),
            )
        });
        let uploaded = self.renderer.uploaded_asset_count();
        let mode_before = self.mode;
        egui::Panel::top("bve-top-toolbar")
            .resizable(false)
            .show(ui, |ui| {
                ui.add_space(3.0);
                ui.horizontal_wrapped(|ui| {
                    ui.strong("openBVE Route Studio");
                    ui.label(egui::RichText::new("M3 viewport").small().weak());
                    ui.separator();
                    if ui.button("📂 Open Route…").clicked() {
                        self.open_dialog = true;
                    }
                    let can_reload = self.route_path.is_some();
                    if ui
                        .add_enabled(can_reload, egui::Button::new("⟳ Reload"))
                        .clicked()
                    {
                        if let Some(path) = self.route_path.clone() {
                            if let Err(error) = self.load_route(&path, true) {
                                self.last_error = Some(format!("{error:#}"));
                            }
                        }
                    }
                    ui.separator();
                    ui.label("Camera:");
                    ui.selectable_value(&mut self.mode, CameraMode::TrackFollow, "Track-Follow");
                    ui.selectable_value(&mut self.mode, CameraMode::FreeFly, "Free-Fly");
                    ui.selectable_value(&mut self.mode, CameraMode::Orbit, "Orbit");
                    ui.separator();
                    if let Some((extent, stations, max_rail, queued, loaded, failed, _)) = &route_info
                    {
                        let selected_text = self
                            .selected_jump
                            .and_then(|index| stations.get(index))
                            .map(|station| format!("{} @ {:.2} km", station.name, station.track_pos / 1000.0))
                            .unwrap_or_else(|| "Jump to station…".to_owned());
                        let mut chosen: Option<usize> = None;
                        egui::ComboBox::from_id_salt("station-jump")
                            .selected_text(selected_text)
                            .width(190.0)
                            .show_ui(ui, |ui| {
                                for (index, station) in stations.iter().enumerate() {
                                    let label = format!(
                                        "{}  ·  {:.3} km",
                                        station.name,
                                        station.track_pos / 1000.0
                                    );
                                    if ui
                                        .selectable_label(self.selected_jump == Some(index), label)
                                        .clicked()
                                    {
                                        chosen = Some(index);
                                    }
                                }
                            });
                        if let Some(index) = chosen {
                            self.jump_to_station(index);
                        }
                        ui.separator();
                        ui.label(format!("TrackPos {:.3} km", self.track_pos / 1000.0));
                        ui.separator();
                        let (loaded_total, failed_total) = (*loaded, *failed);
                        let progress = if *queued == 0 {
                            1.0
                        } else {
                            (uploaded as f32 / *queued as f32).clamp(0.0, 1.0)
                        };
                        let text = if self.streaming {
                            format!("decoded {}/{} · uploaded {}/{}", loaded_total + failed_total, queued, uploaded, queued)
                        } else if uploaded < *queued {
                            format!("uploading GPU {}/{}", uploaded, queued)
                        } else {
                            format!("{} assets ready", queued)
                        };
                        ui.add(
                            egui::ProgressBar::new(progress)
                                .desired_width(190.0)
                                .text(text),
                        );
                        if failed_total > 0 {
                            ui.colored_label(
                                egui::Color32::from_rgb(255, 160, 90),
                                format!("{failed_total} failed"),
                            );
                        }
                        ui.separator();
                        ui.label(format!(
                            "FPS {:.0} · vis {} · draws {}",
                            self.fps, self.last_stats.visible_instances, self.last_stats.draw_calls
                        ))
                        .on_hover_text(format!(
                            "Last frame CPU {:.2} ms\nVisible placements {} + markers {}\nFrustum culled {}, distance culled {}, hidden layer {}, empty {}\nTriangles submitted {}",
                            self.last_stats.total_ms,
                            self.last_stats.visible_placements,
                            self.last_stats.visible_procedural,
                            self.last_stats.frustum_culled,
                            self.last_stats.distance_culled,
                            self.last_stats.layer_hidden,
                            self.last_stats.empty_culled,
                            self.last_stats.triangles_submitted,
                        ));
                        let _ = (extent, max_rail);
                    } else {
                        ui.weak("No route loaded");
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    if let Some((extent, _stations, max_rail, _queued, _loaded, _failed, _)) =
                        route_info.as_ref()
                    {
                        let mode = self.mode;
                        if mode == CameraMode::TrackFollow {
                            let mut km = self.track_pos / 1000.0;
                            let response = ui.add(
                                egui::Slider::new(&mut km, 0.0..=(*extent / 1000.0).max(0.001))
                                    .text("TrackPos (km)")
                                    .fixed_decimals(3),
                            );
                            if response.changed() {
                                self.track_pos = (km * 1000.0).clamp(0.0, *extent);
                                self.reference_track_pos = self.track_pos;
                            }
                            ui.separator();
                            ui.label("Rail");
                            egui::ComboBox::from_id_salt("track-rail")
                                .selected_text(format!("{}", self.track_rail))
                                .width(52.0)
                                .show_ui(ui, |ui| {
                                    for rail in 0..=*max_rail {
                                        if ui
                                            .selectable_value(
                                                &mut self.track_rail,
                                                rail,
                                                format!("{rail}"),
                                            )
                                            .changed()
                                        {
                                            self.reference_track_pos = self.track_pos;
                                        }
                                    }
                                });
                            ui.separator();
                            ui.selectable_value(&mut self.track_view, TrackView::Cab, "Cab");
                            ui.selectable_value(&mut self.track_view, TrackView::Chase, "Chase");
                            ui.separator();
                        } else if mode == CameraMode::FreeFly {
                            ui.label(format!(
                                "Fly speed {:.0} m/s (wheel, Shift ×4)",
                                self.fly_speed
                            ));
                            ui.separator();
                            ui.small("WASD move · Q/E down/up · right-drag look");
                            ui.separator();
                        } else {
                            ui.label(format!(
                                "Orbit target ({:.1}, {:.1}, {:.1}) · {:.1} m",
                                self.orbit.target.x,
                                self.orbit.target.y,
                                self.orbit.target.z,
                                self.orbit.distance
                            ));
                            ui.separator();
                            ui.small("Alt+left drag orbit · wheel zoom · F frame selected");
                            ui.separator();
                        }
                    }
                    ui.label("Draw distance");
                    ui.add(
                        egui::Slider::new(
                            &mut self.settings.draw_distance_m,
                            MIN_DRAW_DISTANCE_M..=MAX_DRAW_DISTANCE_M,
                        )
                        .logarithmic(true)
                        .suffix(" m")
                        .fixed_decimals(0),
                    );
                    ui.separator();
                    for layer in Layer::ALL {
                        let mut visible = self.settings.visibility.layers.is_visible(layer);
                        ui.checkbox(&mut visible, layer.label());
                        self.set_layer_visible(layer, visible);
                    }
                    ui.separator();
                    ui.checkbox(&mut self.settings.visibility.show_grid, "Grid");
                    ui.checkbox(
                        &mut self.settings.visibility.procedural_rails_overlay,
                        "Procedural rails overlay",
                    );
                });
                if let Some(error) = self.last_error.clone() {
                    ui.horizontal(|ui| {
                        ui.colored_label(egui::Color32::from_rgb(255, 150, 100), "Notice:");
                        ui.label(&error);
                        if ui.small_button("Dismiss").clicked() {
                            self.last_error = None;
                        }
                    });
                }
                ui.add_space(3.0);
            });
        if self.mode != mode_before {
            self.sync_mode(mode_before);
        }
    }

    fn set_layer_visible(&mut self, layer: Layer, visible: bool) {
        match layer {
            Layer::Rails => self.settings.visibility.layers.rails = visible,
            Layer::FreeObjects => self.settings.visibility.layers.free_objects = visible,
            Layer::Scenery => self.settings.visibility.layers.scenery = visible,
            Layer::Beacons => self.settings.visibility.layers.beacons = visible,
            Layer::SignalsSections => self.settings.visibility.layers.signals_sections = visible,
            Layer::Stations => self.settings.visibility.layers.stations = visible,
        }
    }

    fn outliner_rows(&self) -> Vec<(EntityId, String, String)> {
        let Some(route) = self.route.as_ref() else {
            return Vec::new();
        };
        let needle = self.outliner_filter.trim().to_lowercase();
        let matches = |entity: &Entity| -> bool {
            if needle.is_empty() {
                return true;
            }
            entity.label.to_lowercase().contains(&needle)
                || entity.provenance.raw.to_lowercase().contains(&needle)
                || entity
                    .asset
                    .as_ref()
                    .is_some_and(|asset| asset.display_path().to_lowercase().contains(&needle))
        };
        let tooltip = |entity: &Entity| -> String {
            if entity.provenance.is_present() {
                format!(
                    "{}:{}\n{}",
                    entity.provenance.file.display(),
                    entity.provenance.line,
                    entity.provenance.raw
                )
            } else {
                entity.provenance.canonical.clone()
            }
        };
        let mut rows: Vec<(EntityId, String, String, f64)> = Vec::new();
        match self.outliner_tab {
            OutlinerTab::Stations => {
                for entity in route.scene.entities_of_kind(EntityKind::Station) {
                    if matches(entity) {
                        rows.push((
                            entity.id,
                            entity.label.clone(),
                            tooltip(entity),
                            entity.track_pos,
                        ));
                    }
                }
            }
            OutlinerTab::Sections => {
                for entity in route.scene.entities_of_kind(EntityKind::Section) {
                    if matches(entity) {
                        rows.push((
                            entity.id,
                            entity.label.clone(),
                            tooltip(entity),
                            entity.track_pos,
                        ));
                    }
                }
            }
            OutlinerTab::Signals => {
                for entity in route.scene.entities.iter().filter(|entity| {
                    entity.kind == EntityKind::SigF || entity.kind == EntityKind::FunctionalSignal
                }) {
                    if matches(entity) {
                        rows.push((
                            entity.id,
                            entity.label.clone(),
                            tooltip(entity),
                            entity.track_pos,
                        ));
                    }
                }
            }
            OutlinerTab::Beacons => {
                for entity in route.scene.entities_of_kind(EntityKind::Beacon) {
                    if matches(entity) {
                        rows.push((
                            entity.id,
                            entity.label.clone(),
                            tooltip(entity),
                            entity.track_pos,
                        ));
                    }
                }
            }
            OutlinerTab::Nearby => {
                let reference = self.reference_track_pos;
                for entity in &route.scene.entities {
                    if matches!(
                        entity.kind,
                        EntityKind::Station
                            | EntityKind::Section
                            | EntityKind::SigF
                            | EntityKind::FunctionalSignal
                            | EntityKind::Beacon
                    ) {
                        continue;
                    }
                    let distance = (entity.track_pos - reference).abs();
                    if distance <= self.nearby_radius && matches(entity) {
                        rows.push((entity.id, entity.label.clone(), tooltip(entity), distance));
                    }
                }
                rows.sort_by(|left, right| {
                    left.3
                        .total_cmp(&right.3)
                        .then_with(|| left.0.cmp(&right.0))
                });
            }
        }
        rows.truncate(if self.outliner_tab == OutlinerTab::Nearby {
            NEARBY_MAX_ROWS
        } else {
            OUTLINER_MAX_ROWS
        });
        rows.into_iter()
            .map(|(id, label, tooltip, _)| (id, label, tooltip))
            .collect()
    }

    fn draw_outliner(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("bve-outliner")
            .resizable(true)
            .default_size(275.0)
            .size_range(220.0..=420.0)
            .show(ui, |ui| {
                ui.add_space(4.0);
                ui.heading("Route Outliner");
                ui.add(
                    egui::TextEdit::singleline(&mut self.outliner_filter)
                        .hint_text("Filter label, raw command, asset path…")
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal_wrapped(|ui| {
                    for tab in OutlinerTab::ALL {
                        ui.selectable_value(&mut self.outliner_tab, tab, tab.label());
                    }
                });
                if self.outliner_tab == OutlinerTab::Nearby {
                    ui.horizontal(|ui| {
                        ui.label("Radius");
                        ui.add(
                            egui::Slider::new(&mut self.nearby_radius, 25.0..=2000.0)
                                .suffix(" m")
                                .fixed_decimals(0),
                        );
                    });
                    ui.small(format!(
                        "Around TrackPos {:.3} km (last Track-Follow position)",
                        self.reference_track_pos / 1000.0
                    ));
                }
                let rows = self.outliner_rows();
                ui.separator();
                ui.small(format!("{} item(s) · click to select", rows.len()));
                let mut clicked: Option<EntityId> = None;
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for (id, label, tooltip) in rows {
                            let selected = self.selected == Some(id);
                            let response = ui
                                .push_id(id, |ui| ui.selectable_label(selected, label))
                                .inner;
                            let response = response.on_hover_text(tooltip);
                            if response.clicked() {
                                clicked = Some(id);
                            }
                        }
                    });
                if let Some(id) = clicked {
                    self.selected = Some(id);
                    self.selected_hit = None;
                    let station_index = self.route.as_ref().and_then(|route| {
                        route
                            .scene
                            .station_jumps
                            .iter()
                            .position(|station| station.entity == id)
                    });
                    self.selected_jump = station_index;
                }
            });
    }

    fn draw_inspector(&mut self, ui: &mut egui::Ui) {
        egui::Panel::right("bve-inspector")
            .resizable(true)
            .default_size(380.0)
            .size_range(300.0..=560.0)
            .show(ui, |ui| {
                ui.add_space(4.0);
                ui.heading("Inspector");
                ui.label(
                    egui::RichText::new("READ-ONLY · domain + lossless CST provenance")
                        .small()
                        .weak(),
                );
                ui.separator();
                let Some(route) = self.route.as_ref() else {
                    ui.label("Open a route to inspect its stations, sections, signals, beacons and placed objects.");
                    return;
                };
                if let Some(selected) = self.selected {
                    if let Some(entity) = route.scene.entity(selected) {
                        let stats = entity
                            .asset
                            .as_ref()
                            .and_then(|asset| asset.key.as_ref())
                            .and_then(|key| route.library.stats(key));
                        let failure = entity
                            .asset
                            .as_ref()
                            .and_then(|asset| asset.key.as_ref())
                            .and_then(|key| route.library.failure(key));
                        let asset_loaded = entity
                            .asset
                            .as_ref()
                            .and_then(|asset| asset.key.as_ref())
                            .is_some_and(|key| route.library.get(key).is_some());
                        inspector_entity(
                            ui,
                            entity,
                            stats,
                            failure,
                            asset_loaded,
                            self.selected_hit.as_ref(),
                            self.pick_build_ms,
                        );
                    } else {
                        ui.label("Selected entity no longer exists.");
                    }
                } else {
                    route_summary(ui, route, self);
                }
            });
    }

    fn draw_viewport(
        &mut self,
        ui: &mut egui::Ui,
        frame: &mut eframe::Frame,
        pending_drop: &mut Option<PathBuf>,
    ) {
        let _ = frame;
        let ppp = ui.ctx().pixels_per_point();
        let viewport_rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(viewport_rect, egui::Sense::click_and_drag());
        let rect = response.rect;
        if rect.width() < 8.0 || rect.height() < 8.0 {
            return;
        }
        let width = (rect.width() * ppp).round().max(1.0) as u32;
        let height = (rect.height() * ppp).round().max(1.0) as u32;
        let recreated = self.renderer.ensure_target(width, height);
        if recreated || self.texture_id.is_none() {
            let generation = self.renderer.target_generation();
            if let Some(target) = self.renderer.target() {
                let view = target.color_view().clone();
                let mut renderer = self.wgpu_state.renderer.write();
                if let Some(id) = self.texture_id {
                    renderer.update_egui_texture_from_wgpu_texture(
                        &self.wgpu_state.device,
                        &view,
                        wgpu::FilterMode::Linear,
                        id,
                    );
                } else {
                    self.texture_id = Some(renderer.register_native_texture(
                        &self.wgpu_state.device,
                        &view,
                        wgpu::FilterMode::Linear,
                    ));
                }
            }
            self.registered_generation = generation;
        }

        if self.route.is_none() {
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(14, 20, 30));
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Open a .csv route to begin\n\nFile Open (toolbar) or drop a route.csv onto this window.\nThe full-route alignment, stations, sections and beacons\nappear immediately while meshes stream in the background.",
                egui::FontId::proportional(17.0),
                egui::Color32::from_gray(215),
            );
            return;
        }

        // Camera pose for this frame (before input) is used for picking; after
        // input we recompute it so the rendered image responds immediately.
        let Some(pose_before) = self.current_pose() else {
            ui.centered_and_justified(|ui| ui.label("No camera pose available."));
            return;
        };
        self.cached_pose = Some(pose_before);

        let alt = ui.input(|input| input.modifiers.alt);
        if response.hovered() && !alt {
            let wants_click = response.clicked_by(egui::PointerButton::Primary);
            if wants_click {
                self.on_primary_click(&response, rect, ppp, &pose_before);
            }
        }
        self.handle_viewport_input(ui, &response, rect, ppp);

        // Recompute the final pose for rendering after input/state changes.
        let pose = self.current_pose().unwrap_or(pose_before);
        self.cached_pose = Some(pose);

        let Some(route) = self.route.as_ref() else {
            return;
        };
        let input = FrameInput {
            scene: &route.scene,
            library: &route.library,
            pose: &pose,
            settings: &self.settings,
            selected_entity: self.selected,
        };
        let stats = self.renderer.render(&input);
        self.last_stats = stats;

        if let Some(texture_id) = self.texture_id {
            let painter = ui.painter_at(rect);
            painter.image(
                texture_id,
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
            let hud = match self.mode {
                CameraMode::TrackFollow => {
                    "Track-Follow · drag slider / Station Jump · click 3D objects to inspect · F frame selection"
                }
                CameraMode::FreeFly => {
                    "Free-Fly · WASD move · Q/E down/up · right-drag look · wheel / Shift speed (5–500 m/s)"
                }
                CameraMode::Orbit => {
                    "Orbit · Alt+left drag rotate · wheel zoom · click object to re-target · F frame selection"
                }
            };
            painter.text(
                egui::pos2(rect.left() + 10.0, rect.top() + 8.0),
                egui::Align2::LEFT_TOP,
                hud,
                egui::FontId::monospace(11.0),
                egui::Color32::from_white_alpha(210),
            );
            if let Some(selected) = self.selected {
                let label = self
                    .route
                    .as_ref()
                    .and_then(|route| route.scene.entity(selected))
                    .map(|entity| entity.label.clone())
                    .unwrap_or_default();
                if !label.is_empty() {
                    painter.text(
                        egui::pos2(rect.left() + 10.0, rect.bottom() - 8.0),
                        egui::Align2::LEFT_BOTTOM,
                        format!("Selected: {label}  (yellow wireframe AABB)"),
                        egui::FontId::monospace(11.0),
                        egui::Color32::from_rgb(255, 230, 120),
                    );
                }
            }
        } else {
            ui.painter_at(rect)
                .rect_filled(rect, 0.0, egui::Color32::from_rgb(14, 20, 30));
        }
        let _ = pending_drop;
    }

    fn draw_open_dialog(&mut self, ctx: &egui::Context) {
        if !self.open_dialog {
            return;
        }
        let mut open = self.open_dialog;
        let mut path = self.path_input.clone();
        let mut action = false;
        let error = self.last_error.clone();
        egui::Window::new("Open Route")
            .collapsible(false)
            .resizable(false)
            .default_width(620.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("Paste a route .csv path (UTF-8, Big5-HKSCS or Shift-JIS). Includes, legacy encodings and assets resolve relative to it.");
                ui.add_space(6.0);
                let response = ui.add(
                    egui::TextEdit::singleline(&mut path)
                        .hint_text(r"F:\...\Route\your_route.csv")
                        .desired_width(f32::INFINITY),
                );
                if response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                    action = true;
                }
                if let Some(error) = &error {
                    ui.add_space(4.0);
                    ui.colored_label(egui::Color32::from_rgb(255, 160, 110), error);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Open this route").clicked() {
                        action = true;
                    }
                    if ui.button("Cancel").clicked() {
                        self.open_dialog = false;
                    }
                    ui.small("You can also drop a .csv file onto the window.");
                });
                ui.add_space(2.0);
                ui.small("Tip: the supplied MTR East Rail Line route has 15 stations and 2,275 referenced mesh/animated assets; opening it shows the full-route alignment and markers immediately while assets stream in.");
            });
        if action && !path.trim().is_empty() {
            let path_buf = PathBuf::from(path.trim().trim_matches('"'));
            self.path_input = path_buf.display().to_string();
            if let Err(error) = self.load_route(&path_buf, false) {
                self.last_error = Some(format!("{error:#}"));
                self.open_dialog = true;
            }
        } else if !open {
            self.open_dialog = false;
        } else if action {
            self.last_error = Some("Enter a route .csv path first.".to_owned());
        }
    }
}

impl eframe::App for EditorApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.update_fps();
        self.mode_before_ui = self.mode;
        self.poll_stream();
        self.upload_pending();

        // Accept drag-and-dropped route files.
        let mut pending_drop: Option<PathBuf> = None;
        let dropped = ctx.input(|input| input.raw.dropped_files.clone());
        for file in dropped {
            if let Some(path) = file.path {
                if path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("csv"))
                {
                    pending_drop = Some(path);
                    break;
                }
            }
        }

        if let Some(path) = pending_drop {
            if let Err(error) = self.load_route(&path, false) {
                self.last_error = Some(format!("{error:#}"));
            }
        }

        // Detect mode changes caused in the previous frame's toolbar (e.g.
        // after a route load) and initialize the new camera state.
        if self.mode != self.mode_before_ui {
            self.sync_mode(self.mode_before_ui);
        }

        self.draw_toolbar(ui);
        self.draw_outliner(ui);
        self.draw_inspector(ui);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let mut pending_drop = None;
                self.draw_viewport(ui, frame, &mut pending_drop);
            });
        self.draw_open_dialog(&ctx);
        // Continuous repaint for FPS, streaming progress and camera animation.
        ctx.request_repaint_after(Duration::from_millis(8));
    }
}

fn axis(positive: bool, negative: bool) -> f64 {
    f64::from(positive) - f64::from(negative)
}

fn free_from_pose(pose: &CameraPose) -> FreeFlyState {
    let yaw = pose.forward.x.atan2(pose.forward.z);
    let pitch = pose.forward.y.clamp(-MAX_PITCH_RAD, MAX_PITCH_RAD).asin();
    FreeFlyState {
        position: pose.position,
        yaw,
        pitch,
    }
}

fn kv(ui: &mut egui::Ui, key: &str, value: impl Into<String>) {
    ui.label(egui::RichText::new(key).weak());
    ui.add(
        egui::Label::new(egui::RichText::new(value.into()).monospace())
            .wrap()
            .selectable(true),
    );
    ui.end_row();
}

fn raw_command(ui: &mut egui::Ui, raw: &str) {
    let mut copy = raw.to_owned();
    ui.add(
        egui::TextEdit::multiline(&mut copy)
            .font(egui::TextStyle::Monospace)
            .desired_width(f32::INFINITY)
            .desired_rows(1)
            .interactive(false),
    );
}

fn pose_string(pose: Option<crate::scene::PoseDisplay>) -> Option<String> {
    pose.map(|pose| {
        format!(
            "X {:.3}  Y {:.3}  Yaw {:.3}°  Pitch {:.3}°  Roll {:.3}°",
            pose.x, pose.y, pose.yaw, pose.pitch, pose.roll
        )
    })
}

fn beacon_lines(ui: &mut egui::Ui, beacon: &BeaconInfo) {
    let type_hex = format!("0x{:08x}", beacon.beacon_type as u32);
    let section = match (beacon.resolved_section, beacon.linked_section) {
        (Some(resolved), Some(linked)) if resolved == linked => {
            format!("#{resolved}")
        }
        (resolved, linked) => format!(
            "resolved {}, linked {}",
            resolved
                .map(|value| format!("#{value}"))
                .unwrap_or_else(|| "—".to_owned()),
            linked
                .map(|value| format!("#{value}"))
                .unwrap_or_else(|| "—".to_owned())
        ),
    };
    kv(
        ui,
        "Beacon.Type",
        format!("{} ({type_hex})", beacon.beacon_type),
    );
    kv(
        ui,
        "Beacon.Section",
        format!(
            "offset {} · anchor #{} · {section}",
            beacon.section_offset, beacon.section_anchor
        ),
    );
    kv(
        ui,
        "Beacon.Data",
        format!("{} ({})", beacon.payload, beacon.payload_hex),
    );
    kv(ui, "Beacon.Structure", beacon.structure.to_string());
}

fn section_lines(ui: &mut egui::Ui, section: &SectionInfo) {
    kv(ui, "Section.Index", section.block_index.to_string());
    kv(
        ui,
        "Section.Aspects",
        format!(
            "{} aspect(s): {}",
            section.aspects.len(),
            section
                .aspects
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ),
    );
    kv(ui, "Section.Source", section.source.clone());
}

fn station_lines(ui: &mut egui::Ui, station: &StationInfo) {
    kv(ui, "Station.Name", station.name.clone());
    kv(ui, "Station.Arrival", station.arrival_time.clone());
    kv(ui, "Station.Departure", station.departure_time.clone());
    kv(ui, "Station.Doors", station.doors.clone());
    kv(ui, "Station.System", station.system.clone());
    if let Some(duration) = station.stop_duration {
        kv(ui, "Station.StopDuration", format!("{duration:.1} s"));
    }
}

fn asset_lines(
    ui: &mut egui::Ui,
    asset: &AssetRef,
    stats: Option<&crate::asset::AssetStats>,
    failure: Option<&str>,
    loaded: bool,
) {
    kv(ui, "Asset.Declared", asset.declared.clone());
    kv(ui, "Asset.Resolved", asset.display_path());
    kv(
        ui,
        "Asset.Exists",
        format!(
            "{} · table {} · index {}",
            asset.exists,
            asset.table.as_deref().unwrap_or("—"),
            asset
                .index
                .map(|value| value.to_string())
                .unwrap_or_else(|| "—".to_owned())
        ),
    );
    if let Some(stats) = stats {
        kv(
            ui,
            "Mesh counts",
            format!(
                "{} vertices · {} triangles · {} submeshes · {} parts{}",
                stats.vertices,
                stats.triangles,
                stats.submeshes,
                stats.parts,
                if stats.animated { " · animated" } else { "" }
            ),
        );
        kv(
            ui,
            "Mesh load",
            format!("loaded · {} warning(s)", stats.warnings),
        );
    } else if let Some(error) = failure {
        kv(ui, "Mesh load", format!("FAILED: {error}"));
    } else if loaded {
        kv(ui, "Mesh load", "loaded (empty geometry)");
    } else if asset.key.is_some() {
        kv(ui, "Mesh load", "pending streaming / upload");
    } else {
        kv(ui, "Mesh load", "unresolved (no asset file)");
    }
}

fn inspector_entity(
    ui: &mut egui::Ui,
    entity: &Entity,
    stats: Option<&crate::asset::AssetStats>,
    failure: Option<&str>,
    asset_loaded: bool,
    hit: Option<&PickResult>,
    pick_build_ms: f64,
) {
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.heading(&entity.label);
        ui.label(egui::RichText::new(format!("· {}", entity.kind.label())).weak());
        ui.label(
            egui::RichText::new(format!("entity #{}", entity.id))
                .small()
                .weak(),
        );
    });
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new("bve-inspector-grid")
                .num_columns(2)
                .striped(true)
                .spacing([10.0, 4.0])
                .show(ui, |ui| {
                    kv(
                        ui,
                        "TrackPos",
                        format!(
                            "{:.3} m  ({:.3} km)",
                            entity.track_pos,
                            entity.track_pos / 1000.0
                        ),
                    );
                    if (entity.source_track_pos - entity.track_pos).abs() > 1.0e-6 {
                        kv(
                            ui,
                            "TrackPos (authored)",
                            format!("{:.3} m", entity.source_track_pos),
                        );
                    }
                    kv(ui, "RailIndex", entity.rail.to_string());
                    kv(
                        ui,
                        "Pose",
                        pose_string(entity.pose)
                            .unwrap_or_else(|| "— (not pose-placed)".to_owned()),
                    );
                    if let Some(beacon) = &entity.beacon {
                        beacon_lines(ui, beacon);
                    }
                    if let Some(section) = &entity.section {
                        section_lines(ui, section);
                    }
                    if let Some(station) = &entity.station {
                        station_lines(ui, station);
                    }
                    if let Some(asset) = &entity.asset {
                        asset_lines(ui, asset, stats, failure, asset_loaded);
                    } else {
                        kv(ui, "Asset", "— (procedural marker)");
                    }
                    if let Some(hit) = hit {
                        kv(
                            ui,
                            "Picked hit",
                            format!(
                                "{} · {:.3} m · ({:.2}, {:.2}, {:.2}) · {} · {} shapes / {:.1} ms",
                                hit_kind_label(hit.hit_kind),
                                hit.distance,
                                hit.point.x,
                                hit.point.y,
                                hit.point.z,
                                hit.source.as_deref().unwrap_or("—"),
                                entity.id,
                                pick_build_ms
                            ),
                        );
                    } else if let Some(hit) = entity.details.iter().find(|(key, _)| key == "Pick") {
                        let _ = hit;
                    }
                });
            ui.add_space(6.0);
            ui.separator();
            ui.strong("CST provenance");
            egui::Grid::new("bve-provenance-grid")
                .num_columns(2)
                .striped(true)
                .spacing([10.0, 4.0])
                .show(ui, |ui| {
                    kv(ui, "File", entity.provenance.file.display().to_string());
                    kv(
                        ui,
                        "Line (1-based)",
                        if entity.provenance.line == 0 {
                            "—".to_owned()
                        } else {
                            entity.provenance.line.to_string()
                        },
                    );
                    kv(ui, "Command", entity.provenance.canonical.clone());
                });
            ui.label(egui::RichText::new("Raw CST expression").weak());
            raw_command(ui, &entity.provenance.raw);
            if !entity.details.is_empty() {
                ui.add_space(6.0);
                ui.separator();
                ui.strong("Command details");
                egui::Grid::new("bve-details-grid")
                    .num_columns(2)
                    .striped(true)
                    .spacing([10.0, 4.0])
                    .show(ui, |ui| {
                        for (key, value) in &entity.details {
                            kv(ui, key, value.clone());
                        }
                    });
            }
        });
}

fn route_summary(ui: &mut egui::Ui, route: &LoadedRoute, app: &EditorApp) {
    let counts: &SceneCounts = &route.scene.counts;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.label("Nothing selected. Click any placed object, block structure, beacon, signal, section gate, stop or station marker in the 3D viewport, or pick an entry from the outliner.");
            ui.add_space(6.0);
            ui.separator();
            ui.strong("Route summary");
            egui::Grid::new("bve-route-summary")
                .num_columns(2)
                .striped(true)
                .spacing([10.0, 4.0])
                .show(ui, |ui| {
                    kv(ui, "Route", route.scene.route_path.display().to_string());
                    kv(ui, "Root encoding", route.scene.root_encoding.clone());
                    kv(
                        ui,
                        "Extent",
                        format!(
                            "{:.3} km · block length {:.1} m · {} CST file(s)",
                            route.scene.extent / 1000.0,
                            route.scene.block_length,
                            route.scene.source_files
                        ),
                    );
                    kv(
                        ui,
                        "Entities",
                        format!(
                            "{} ({} placements · {} procedural instances · {} unique assets)",
                            counts.entities,
                            counts.placements,
                            counts.procedural_instances,
                            counts.unique_assets
                        ),
                    );
                    kv(
                        ui,
                        "Composition",
                        format!(
                            "{} rail · {} wall · {} dike · {} ground · {} freeobj\n{} beacon · {} SigF · {} section · {} stop · {} station",
                            counts.rails,
                            counts.walls,
                            counts.dikes,
                            counts.grounds,
                            counts.free_objects,
                            counts.beacons,
                            counts.sigfs,
                            counts.sections,
                            counts.stops,
                            counts.stations
                        ),
                    );
                    kv(
                        ui,
                        "Assets",
                        format!(
                            "{} loaded · {} failed · {} triangles · {} GPU meshes · {} textures",
                            route.library.loaded_count(),
                            route.library.failed_count(),
                            route.library.total_triangles(),
                            app.renderer.gpu_mesh_count(),
                            app.renderer.uploaded_texture_count(),
                        ),
                    );
                    kv(
                        ui,
                        "Startup",
                        format!(
                            "route load {:.1} ms · scene plan {:.1} ms · first skeleton frame budget < 200 ms (release)",
                            app.route_load_ms, app.scene_build_ms
                        ),
                    );
                    kv(
                        ui,
                        "Camera",
                        format!(
                            "{:?} · FPS {:.0} · last frame CPU {:.2} ms",
                            app.mode, app.fps, app.last_stats.total_ms
                        ),
                    );
                });
            if let Some(elapsed) = app.stream_elapsed_ms {
                ui.small(format!(
                    "Background decode batch: {:.0} ms; progressive GPU upload budget {:.0} ms/frame.",
                    elapsed, app.upload_budget_ms
                ));
            }
            let failed: Vec<String> = route
                .library
                .failed
                .iter()
                .take(6)
                .map(|(key, error)| format!("{}: {error}", key.path().display()))
                .collect();
            let warnings: Vec<String> = route.library.warnings().take(6).cloned().collect();
            if !failed.is_empty() || !warnings.is_empty() {
                ui.add_space(6.0);
                ui.separator();
                ui.strong("Decoder diagnostics");
                for line in failed {
                    ui.colored_label(egui::Color32::from_rgb(255, 160, 110), line);
                }
                for line in warnings {
                    ui.label(egui::RichText::new(line).small());
                }
            }
            ui.add_space(8.0);
            ui.separator();
            ui.strong("Controls");
            ui.label("Track-Follow: TrackPos slider, Rail selector, Cab/Chase, Station Jump dropdown.\nFree-Fly: W/A/S/D + Q/E, right-mouse look, wheel or Shift speed (5–500 m/s).\nOrbit: select an object/marker, press F (or Alt+left drag) to orbit; wheel zooms.\nPicking: left-click the 3D viewport for a two-level f64 BVH + triangle hit.\nLayers: toolbar checkboxes hide/show Rails, FreeObjs, Walls/Forms, Beacons, Signals/Sections, Stations, Grid and the procedural rail overlay.");
        });
}

/// Launches the native editor window. `route` is optionally loaded at startup.
pub fn run_gui(route: Option<PathBuf>) -> Result<()> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1480.0, 920.0])
            .with_min_inner_size([1080.0, 680.0])
            .with_title("openBVE 3D Route & Asset Studio — Milestone 3"),
        ..eframe::NativeOptions::default()
    };
    let result = eframe::run_native(
        "openBVE 3D Route & Asset Studio — Milestone 3",
        native_options,
        Box::new(move |cc| {
            let wgpu_state = cc
                .wgpu_render_state
                .clone()
                .ok_or_else(|| anyhow!("eframe did not create a wgpu render state"))?;
            let app = EditorApp::new(cc, wgpu_state, route.clone());
            Ok(Box::new(app))
        }),
    );
    result.map_err(|error| anyhow!("eframe exited with an error: {error}"))
}

/// Convenience for tests/tools: headless analysis helper re-export.
#[must_use]
pub fn analyze_frame_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
    clear: [f32; 4],
) -> headless::PixelStats {
    headless::analyze_frame(rgba, width, height, clear)
}

/// Default draw distance used by the app.
#[must_use]
pub fn default_draw_distance() -> f64 {
    DEFAULT_DRAW_DISTANCE_M
}
