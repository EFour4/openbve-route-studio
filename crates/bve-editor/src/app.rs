//! `eframe`/`egui` workspace for the Milestone 4 route editor.
//!
//! Layout: top toolbar, left route outliner, center 3D viewport, right editable
//! inspector. The viewport is rendered offscreen by [`RouteRenderer`] and
//! displayed as an `egui` native texture, so the main scene has a real
//! depth/stencil target independent of egui's own render pass.

use crate::logging::{self, Level};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{anyhow, Context as _, Result};
use bve_core::{RailIndex, RouteDocument};
use eframe::egui;
use eframe::wgpu;
use glam::{DVec2, DVec3};

use crate::asset::{AssetLibrary, AssetStream, LoaderEvent};
use crate::browser::{route_file, Browser};
use crate::camera::{
    free_fly_pose, move_free_fly, orbit_pose, track_follow_pose, CameraMode, CameraPose,
    FreeFlyState, OrbitState, TrackCameraState, TrackView, DEFAULT_FAR, DEFAULT_FOV_Y_RAD,
    DEFAULT_NEAR, MAX_PITCH_RAD,
};
use crate::headless;
use crate::locale::{install_cjk, Locale};

// Both branches are checked by format! at compile time.
macro_rules! local {
    ($lang:expr, $en:literal, $zh:literal $(, $arg:expr)* $(,)?) => {
        if $lang == Locale::En {
            format!($en $(, $arg)*)
        } else {
            format!($zh $(, $arg)*)
        }
    };
}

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

mod alignment;
#[cfg(test)]
mod captures;
mod commands;
mod console;
mod local;
#[path = "mcp.rs"]
pub mod mcp;
mod objects;
mod playback;
mod studio;
mod timetable;
mod workbench;
use crate::asset::AssetKey;
use bve_core::{
    traffic::{Clock, Patch},
    TrackPos,
};
use glam::DMat4;
use studio::{tr, Studio};

struct LoadedRoute {
    history: crate::edits::History,
    route_warnings: Vec<bve_core::RouteWarning>,
    scene: RouteScene,
    library: AssetLibrary,
}

// Unchanged panels should cost proportional to the visible rows, even
// when the route has tens of thousands of entities.
#[derive(PartialEq)]
struct OutlinerKey {
    tab: OutlinerTab,
    locale: Locale,
    filter: String,
    nearby: Option<(f64, f64)>,
}
struct OutlinerRows {
    key: OutlinerKey,
    rows: Vec<(EntityId, String, String)>,
}
struct HoverSample {
    ray: crate::geom::Ray,
    visibility: crate::scene::VisibilitySettings,
    cursor: Option<(f64, u32)>,
}
#[derive(Default)]
struct PanelCache {
    rail_ids: Vec<u32>,
    rows: Option<OutlinerRows>,
    hover: Option<HoverSample>,
}

impl PanelCache {
    fn rebuild(&mut self, scene: &RouteScene) {
        self.rail_ids = scene.rail_ids();
        self.rows = None;
        self.hover = None;
    }
}

/// Main editor application state.
pub struct EditorApp {
    local: Option<Box<local::Editor>>,
    edit_asset: Option<PathBuf>,
    reload_notice: serde_json::Value,
    panels: PanelCache,
    console: console::StudioConsole,
    bridge: Option<mcp::Bridge>,
    offscreen: bool,
    studio: Studio,
    work: workbench::Workspace,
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
    track_rail: u32,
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
    planned_jobs: usize,
    asset_events: usize,
    upload_budget_ms: f64,

    browser: Browser,
    locale: Locale,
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
        let has_cjk = install_cjk(&cc.egui_ctx);
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let mut app = Self::with_renderer(wgpu_state);
        app.restore_prefs(&cc.egui_ctx);
        if !has_cjk && app.locale != Locale::En {
            // Minimal Linux desktops may only ship Latin fonts. Keep the
            // controls readable without changing the saved language on disk.
            app.locale = Locale::En;
            app.studio.prefs.english = true;
            app.locale.select(&cc.egui_ctx);
            logging::record(
                Level::Warn,
                "fonts",
                "No supported CJK font found. Using English. Install Noto Sans CJK to display Chinese.",
            );
        }
        if let Some(route) = initial_route {
            if let Err(error) = app.load_route(&route, false) {
                app.last_error = Some(format!("{error:#}"));
                app.browser.input = route.display().to_string();
                app.browser.show();
            }
        } else {
            app.browser.show();
        }
        app
    }
    fn with_renderer(wgpu_state: eframe::egui_wgpu::RenderState) -> Self {
        logging::record(
            Level::Info,
            "gpu",
            format!("{:?}", wgpu_state.adapter.get_info()),
        );
        let scope = wgpu_state
            .device
            .push_error_scope(wgpu::ErrorFilter::Validation);
        let renderer = RouteRenderer::new(&wgpu_state.device, &wgpu_state.queue);
        let error = pollster::block_on(scope.pop()).map(|e| e.to_string());
        logging::validation(error.as_deref());
        Self {
            local: None,
            edit_asset: None,
            reload_notice: serde_json::json!({"revision":0}),
            panels: Default::default(),
            console: Default::default(),
            bridge: None,
            offscreen: false,
            studio: Studio::default(),
            work: Default::default(),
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
            planned_jobs: 0,
            asset_events: 0,
            upload_budget_ms: UPLOAD_BUDGET_MS,
            browser: Browser::new(),
            locale: Locale::default(),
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
        }
    }

    /// Loads a route, builds its scene, resets streamed state, and starts
    /// non-blocking asset streaming. On failure the previous route is kept.
    fn load_route(&mut self, path: &Path, preserve_view: bool) -> Result<()> {
        if self.is_dirty() {
            self.work.discard = Some((path.to_owned(), preserve_view));
            return Ok(());
        }
        let result = self.read_route(path, preserve_view);
        if let Err(error) = &result {
            logging::record(
                Level::Error,
                "route",
                format!("{}: {error:#}", path.display()),
            );
        }
        result
    }
    fn read_route(&mut self, path: &Path, preserve_view: bool) -> Result<()> {
        logging::record(Level::Debug, "route", format!("loading {}", path.display()));
        let load_started = Instant::now();
        let mut options = bve_core::RouteLoadOptions::default();
        if let Some(root) = self
            .studio
            .copy_root
            .as_ref()
            .filter(|(dst, _)| dst == path)
            .map(|(_, root)| root.clone())
            .or_else(|| {
                (!self.studio.prefs.home.is_empty()).then(|| PathBuf::from(&self.studio.prefs.home))
            })
        {
            options = options.with_object_root(root);
        }
        let document = RouteDocument::load_with_options(path, options)
            .with_context(|| format!("failed to load route {}", path.display()))?;
        let route_load_ms = load_started.elapsed().as_secs_f64() * 1000.0;
        let scene_started = Instant::now();
        let scene = RouteScene::build(&document).context("failed to plan route scene")?;
        let scene_build_ms = scene_started.elapsed().as_secs_f64() * 1000.0;
        logging::loaded(&document, route_load_ms, scene_build_ms);
        let context = LoadContext::from_document(&document);
        let asset_keys = scene.asset_keys.clone();
        let stream = AssetStream::spawn(asset_keys, context).map_err(|error| anyhow!(error))?;
        let initial_track_pos = scene.initial_track_pos();
        let extent = scene.extent;
        self.panels.rebuild(&scene);

        // Commit point: everything below cannot fail.
        self.renderer.reset_assets();
        self.renderer.original_curves = crate::bend::OriginalCurves::capture(&scene);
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
        self.planned_jobs = scene.asset_keys.len();
        self.asset_events = 0;
        self.route_load_ms = route_load_ms;
        self.scene_build_ms = scene_build_ms;
        self.console.location = None;
        self.route_path = Some(path.to_path_buf());
        #[cfg(not(test))]
        if !self.offscreen {
            self.browser.remember(path);
        }
        self.last_error = None;
        self.last_stats = FrameStats::default();
        self.cached_pose = None;

        if preserve_view {
            self.track_pos = self.track_pos.clamp(0.0, extent);
            if !self.panels.rail_ids.contains(&self.track_rail) {
                self.track_rail = 0;
            }
            self.reference_track_pos = self.track_pos;
        } else {
            self.mode = CameraMode::TrackFollow;
            self.mode_before_ui = CameraMode::TrackFollow;
            self.track_pos = initial_track_pos;
            self.track_rail = 0;
            self.track_view = TrackView::Cab;
            self.reference_track_pos = initial_track_pos;
            self.viewport_defaults();
            self.outliner_tab = OutlinerTab::Stations;
            self.outliner_filter.clear();
            self.nearby_radius = NEARBY_DEFAULT_M;
        }
        // Put actionable recoveries before unimplemented simulation commands.
        let mut route_warnings = document.index().warnings.clone();
        route_warnings.sort_by_key(|w| w.message.ends_with("preserved in CST"));
        self.work = Default::default();
        self.work.no_backup = !self.studio.prefs.backup;
        self.work.gizmo.snap = self.studio.prefs.snap;
        self.studio.open_route(&document, &scene);
        self.route = Some(LoadedRoute {
            history: crate::edits::History::new(document),
            route_warnings,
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
        logging::record(
            Level::Trace,
            "asset",
            format!("processing {} stream events", events.len()),
        );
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
            logging::record(
                Level::Info,
                "asset",
                format!(
                    "stream completed {}/{} jobs in {:.1} ms",
                    self.asset_events,
                    self.planned_jobs,
                    self.stream_elapsed_ms.unwrap_or_default()
                ),
            );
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
        self.select_entity();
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
        self.select_entity();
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
        let history = self.frame_times.make_contiguous();
        self.fps = fps_from_history(history, history.len());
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
        self.panels.hover = None;
        self.pick_stale = false;
    }

    fn pick_at(&mut self, ray: &crate::geom::Ray) {
        self.ensure_pick_index();
        let pick_started = Instant::now();
        let hit = {
            let Some(route) = self.route.as_ref() else {
                return;
            };
            let mut visible = self.settings.visibility;
            if self.studio.align.crossing()
                || self.studio.objects.spline
                || self.work.placing == Some(-1)
                || self.studio.pick_stop
            {
                for layer in Layer::ALL {
                    if layer != Layer::Rails {
                        *visible.layers.toggle_mut(layer) = false;
                    }
                }
            }
            self.pick_index.as_ref().and_then(|index| {
                index.pick(
                    ray,
                    &route.scene,
                    &route.library,
                    &visible,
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
                self.select_entity();
                if should_frame {
                    self.frame_entity(entity_id);
                }
                self.selected_hit = Some(hit);
            }
            None => {
                self.selected = None;
                self.select_entity();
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
        self.studio_pick();
        self.place_at_hit();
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
        if self.browser.open {
            return;
        }
        let wants_keyboard = ui.ctx().egui_wants_keyboard_input();
        let scroll = if response.hovered() {
            ui.input(|input| input.smooth_scroll_delta.y)
        } else {
            0.0
        };
        if scroll.abs() > 0.01 && !self.work.placing.is_some_and(|id| id >= 0) {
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
        if self.mode == CameraMode::Orbit
            && !(shift && self.work.placing.is_some())
            && response.dragged_by(egui::PointerButton::Primary)
        {
            let delta = ui.input(|input| input.pointer.delta());
            if delta != egui::Vec2::ZERO {
                self.orbit.yaw += f64::from(delta.x) * 0.007;
                self.orbit.pitch =
                    (self.orbit.pitch - f64::from(delta.y) * 0.007).clamp(-1.35, 1.35);
            }
        }

        // Free-fly WASD/QE movement.
        if self.mode == CameraMode::FreeFly
            && !wants_keyboard
            && !ui.input(|i| i.modifiers.command)
            && ui.input(|i| i.pointer.secondary_down())
        {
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
        if self.local.is_none()
            && !wants_keyboard
            && ui.input(|input| input.key_pressed(egui::Key::F))
        {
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
                self.panels.rail_ids.clone(),
                self.planned_jobs,
                route.library.loaded_count(),
                route.library.failed_count(),
                route.scene.entities.len(),
            )
        });
        let uploaded = self.renderer.uploaded_asset_count();
        let mode_before = self.mode;
        let lang = self.locale;
        egui::Panel::top("bve-top-toolbar")
            .resizable(false)
            .show(ui, |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt("context-header")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.set_min_height(30.);
                            ui.spacing_mut().item_spacing.x = 6.;
                            ui.label(lang.tr("Camera:"));
                            ui.selectable_value(
                                &mut self.mode,
                                CameraMode::TrackFollow,
                                lang.tr("Track-Follow"),
                            );
                            ui.selectable_value(
                                &mut self.mode,
                                CameraMode::FreeFly,
                                lang.tr("Free-Fly"),
                            );
                            ui.selectable_value(
                                &mut self.mode,
                                CameraMode::Orbit,
                                lang.tr("Orbit"),
                            );
                            ui.separator();
                            if let Some((extent, stations, rail_ids, queued, loaded, failed, _)) =
                                &route_info
                            {
                                let selected_text = self
                                    .selected_jump
                                    .and_then(|index| stations.get(index))
                                    .map(|station| {
                                        format!(
                                            "{} @ {:.2} km",
                                            station.name,
                                            station.track_pos / 1000.0
                                        )
                                    })
                                    .unwrap_or_else(|| lang.tr("Jump to station…").to_owned());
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
                                                .selectable_label(
                                                    self.selected_jump == Some(index),
                                                    label,
                                                )
                                                .clicked()
                                            {
                                                chosen = Some(index);
                                            }
                                        }
                                    });
                                if let Some(index) = chosen {
                                    self.jump_to_station(index);
                                }
                                ui.label(tr(lang, "Mileage", "里程"));
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut self.track_pos)
                                            .speed(1.)
                                            .suffix(" m")
                                            .range(0.0..=*extent),
                                    )
                                    .changed()
                                {
                                    self.reference_track_pos = self.track_pos
                                }
                                if self.mode == CameraMode::TrackFollow {
                                    ui.label(lang.tr("Rail"));
                                    egui::ComboBox::from_id_salt("track-rail")
                                        .selected_text(format!("{}", self.track_rail))
                                        .width(52.0)
                                        .show_ui(ui, |ui| {
                                            for &rail in rail_ids {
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
                                    ui.selectable_value(
                                        &mut self.track_view,
                                        TrackView::Cab,
                                        lang.tr("Cab"),
                                    );
                                    ui.selectable_value(
                                        &mut self.track_view,
                                        TrackView::Chase,
                                        lang.tr("Chase"),
                                    );
                                    ui.separator();
                                } else if self.mode == CameraMode::FreeFly {
                                    ui.label(format!("{} m/s", self.fly_speed));
                                }
                                if self.streaming || uploaded < *loaded {
                                    ui.spinner();
                                }
                                ui.label(format!("{} / {queued}", self.asset_events))
                                    .on_hover_text(format!("GPU {uploaded} / {loaded}"));
                                if *failed > 0 {
                                    ui.colored_label(
                                        egui::Color32::GOLD,
                                        local!(lang, "{failed} failed", "{failed} 項失敗"),
                                    );
                                }
                            }
                            ui.separator();
                            ui.menu_button(
                                tr(lang, "Transform & snap ▼", "變換與吸附 ▼"),
                                |ui| {
                                    let g = &mut self.work.gizmo;

                                    ui.selectable_value(
                                        &mut g.local,
                                        false,
                                        lang.tr("Track chord"),
                                    );
                                    ui.selectable_value(&mut g.local, true, lang.tr("Local"));
                                    ui.checkbox(&mut g.snap, lang.tr("Snap"));
                                    egui::ComboBox::from_id_salt("metres")
                                        .width(60.)
                                        .selected_text(format!("{} m", g.step))
                                        .show_ui(ui, |ui| {
                                            for step in [0.01, 0.1, 0.5, 1.] {
                                                ui.selectable_value(
                                                    &mut g.step,
                                                    step,
                                                    format!("{step} m"),
                                                );
                                            }
                                        });
                                    egui::ComboBox::from_id_salt("degrees")
                                        .width(48.)
                                        .selected_text(format!("{}°", g.angle))
                                        .show_ui(ui, |ui| {
                                            for angle in [1., 5., 15.] {
                                                ui.selectable_value(
                                                    &mut g.angle,
                                                    angle,
                                                    format!("{angle}°"),
                                                );
                                            }
                                        });
                                    ui.separator();
                                    ui.checkbox(&mut g.handles, lang.tr("Track handles"));
                                    ui.checkbox(&mut self.work.colors, lang.tr("Section colors"));
                                },
                            );
                            ui.menu_button(tr(lang, "Overlays ▼", "疊加層 ▼"), |ui| {
                                ui.set_min_width(238.);
                                ui.label(lang.tr("Draw distance"));
                                if ui.small_button(lang.tr("Reset")).clicked() {
                                    self.settings.draw_distance_m = DEFAULT_DRAW_DISTANCE_M;
                                }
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
                                    let mut visible =
                                        self.settings.visibility.layers.is_visible(layer);
                                    ui.checkbox(&mut visible, lang.tr(layer.label()));
                                    self.set_layer_visible(layer, visible);
                                }
                                ui.separator();
                                ui.checkbox(
                                    &mut self.settings.visibility.show_grid,
                                    lang.tr("Grid"),
                                );
                                ui.checkbox(
                                    &mut self.settings.visibility.procedural_rails_overlay,
                                    lang.tr("Procedural rails overlay"),
                                );
                                ui.label(lang.tr("Brightness"));
                                ui.add(
                                    egui::Slider::new(&mut self.settings.exposure, 0.5..=2.5)
                                        .fixed_decimals(2)
                                        .suffix("×"),
                                );
                                if ui.small_button(lang.tr("Reset")).clicked() {
                                    self.settings.exposure = 1.0;
                                }
                                ui.toggle_value(
                                    &mut self.settings.fullbright,
                                    lang.tr("Fullbright"),
                                );
                                ui.separator();
                                ui.checkbox(&mut self.settings.sky, lang.tr("Sky"));
                                ui.add_enabled_ui(self.settings.sky, |ui| {
                                    ui.checkbox(
                                        &mut self.settings.gradient_only,
                                        lang.tr("Gradient"),
                                    );
                                });
                                ui.checkbox(&mut self.settings.alignment, lang.tr("Alignment"));
                                ui.checkbox(&mut self.settings.smooth_straight, tr(lang, "Preview smooth straight rails", "平滑直軌彎度預覽"))
                                    .on_hover_text(tr(lang,"Bend existing vertices on edited straight Rail 0 blocks only. Picking stays on the chord.","只彎曲已編輯的 0 號直軌現有頂點，點選仍沿直弦。"));
                            });

                            self.dirty_label(ui);
                        })
                    });
            });
        if let Some(error) = self.last_error.clone() {
            egui::Window::new(lang.tr("Notice:"))
                .collapsible(false)
                .show(ui.ctx(), |ui| {
                    ui.label(error);
                    if ui.button(lang.tr("Dismiss")).clicked() {
                        self.last_error = None;
                    }
                });
        }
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
            self.locale
                .entity(&entity.label)
                .to_lowercase()
                .contains(&needle)
                || entity.label.to_lowercase().contains(&needle)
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
                            self.locale.entity(&entity.label),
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
                            self.locale.entity(&entity.label),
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
                            self.locale.entity(&entity.label),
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
                            self.locale.entity(&entity.label),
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
                        rows.push((
                            entity.id,
                            self.locale.entity(&entity.label),
                            tooltip(entity),
                            distance,
                        ));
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
        let lang = Locale::current(ui);
        egui::Panel::left("bve-outliner")
            .resizable(true)
            .default_size(275.0)
            .size_range(220.0..=420.0)
            .show(ui, |ui| {
                ui.add_space(4.0);
                ui.heading(lang.tr("Route Outliner"));
                self.dirty_label(ui);
                ui.add(
                    egui::TextEdit::singleline(&mut self.outliner_filter)
                        .hint_text(lang.tr("Filter label, raw command, asset path…"))
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal_wrapped(|ui| {
                    for tab in OutlinerTab::ALL {
                        ui.selectable_value(&mut self.outliner_tab, tab, lang.tr(tab.label()));
                    }
                });
                if self.outliner_tab == OutlinerTab::Nearby {
                    ui.horizontal(|ui| {
                        ui.label(lang.tr("Radius"));
                        if ui.small_button(lang.tr("Reset")).clicked() {
                            self.nearby_radius = NEARBY_DEFAULT_M;
                        }
                        ui.add(
                            egui::Slider::new(&mut self.nearby_radius, 25.0..=2000.0)
                                .suffix(" m")
                                .fixed_decimals(0),
                        );
                    });
                    ui.small(local!(
                        lang,
                        "Around TrackPos {:.3} km (last Track-Follow position)",
                        "里程 {:.3} km 附近（上次跟隨位置）",
                        self.reference_track_pos / 1000.0
                    ));
                }
                let key = OutlinerKey {
                    tab: self.outliner_tab,
                    locale: self.locale,
                    filter: self.outliner_filter.clone(),
                    nearby: (self.outliner_tab == OutlinerTab::Nearby)
                        .then_some((self.reference_track_pos, self.nearby_radius)),
                };
                if self
                    .panels
                    .rows
                    .as_ref()
                    .is_none_or(|cached| cached.key != key)
                {
                    self.panels.rows = Some(OutlinerRows {
                        key,
                        rows: self.outliner_rows(),
                    });
                }
                let Some(OutlinerRows { rows, .. }) = &self.panels.rows else {
                    return;
                };
                ui.separator();
                ui.small(local!(
                    lang,
                    "{} item(s) · click to select",
                    "共 {} 項 · 按一下選取",
                    rows.len()
                ));
                let mut clicked: Option<EntityId> = None;
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show_rows(ui, ui.spacing().interact_size.y, rows.len(), |ui, range| {
                        for (id, label, tooltip) in &rows[range] {
                            let selected = self.selected == Some(*id);
                            let response = ui
                                .push_id(*id, |ui| {
                                    ui.add(
                                        egui::Button::selectable(selected, label.as_str())
                                            .truncate(),
                                    )
                                })
                                .inner;
                            if response.on_hover_text(tooltip.as_str()).clicked() {
                                clicked = Some(*id)
                            }
                        }
                    });
                if let Some(id) = clicked {
                    self.selected = Some(id);
                    self.select_entity();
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
        let lang = Locale::current(ui);
        egui::Panel::right("bve-inspector")
            .resizable(true)
            .default_size(380.0)
            .size_range(300.0..=560.0)
            .show(ui, |ui| {
                ui.add_space(4.0);
                ui.heading(lang.tr("Inspector"));
                let can_edit = self.selected.and_then(|id|self.route.as_ref()?.scene.entity(id))
                    .and_then(|e|e.asset.as_ref()?.key.as_ref()).is_some();
                if can_edit && ui.button(tr(lang,"Enter mesh editing (Tab)","進入網格編輯 (Tab)")).on_hover_text(tr(lang,"Edit the source mesh or animated assembly in place. Tab returns to the route.","直接編輯網格或動畫組件，再按 Tab 返回路線。")).clicked(){
                    self.edit_asset=self.selected.and_then(|id|self.route.as_ref()?.scene.entity(id)?.asset.as_ref()?.key.as_ref()).map(|key|key.path().to_owned());
                }
                self.log_inspector(ui);
                self.block_inspector(ui);
                let key=self.route.as_ref().and_then(|r| {
                    r.scene.entity(self.selected?)?.asset.as_ref()?.key.as_ref()
                });
                if let Some(key)=key{
                    let vars=self.studio.vars();
                    self.studio.bench.ui(ui,lang,key,&self.studio.live,vars);
                }
                self.edit_inspector(ui);
                let Some(route) = self.route.as_ref() else {
                    ui.label(lang.tr("Open a route to inspect its stations, sections, signals, beacons and placed objects."));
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
                        ui.label(lang.tr("Selected entity no longer exists."));
                    }
                } else {
                    if self.work.current.is_none(){route_summary(ui, route, self);}
                }
            });
    }

    fn draw_viewport(&mut self, ui: &mut egui::Ui) {
        let lang = Locale::current(ui);
        let ppp = ui.ctx().pixels_per_point();
        if self.local.is_none() {
            self.guide(ui);
        }
        let viewport_rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(viewport_rect, egui::Sense::click_and_drag());
        let rect = response.rect;
        if rect.width() < 8.0 || rect.height() < 8.0 {
            return;
        }
        let width = (rect.width() * ppp).round().max(1.0) as u32;
        let height = (rect.height() * ppp).round().max(1.0) as u32;
        let recreated = self.renderer.ensure_target(width, height);
        if recreated
            || self.texture_id.is_none()
            || self.registered_generation != self.renderer.target_generation()
        {
            let generation = self.renderer.target_generation();
            if let Some(target) = self.renderer.target() {
                // egui samples gamma bytes. A second sRGB decode here darkens the viewport.
                let view =
                    target
                        .color_texture()
                        .create_view(&eframe::wgpu::TextureViewDescriptor {
                            format: Some(eframe::wgpu::TextureFormat::Rgba8Unorm),
                            ..Default::default()
                        });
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
                if lang == Locale::En {
                    "Open a CSV or RW route, or drop it here."
                } else {
                    "請開啟 CSV 或 RW 路線，或將檔案拖放至此。"
                },
                egui::FontId::proportional(17.0),
                egui::Color32::from_gray(215),
            );
            return;
        }

        // Camera pose for this frame (before input) is used for picking; after
        // input we recompute it so the rendered image responds immediately.
        let Some(pose_before) = self.current_pose() else {
            ui.centered_and_justified(|ui| ui.label(lang.tr("No camera pose available.")));
            return;
        };
        self.cached_pose = Some(pose_before);
        if self.local.is_some() {
            self.draw_local_scene(ui, &response, rect, pose_before);
            return;
        }
        self.studio.cursor = response.hover_pos().and_then(|pt| {
            let r = self.route.as_ref()?;
            let ray = pose_before.pixel_ray(
                DVec2::new((pt.x - rect.left()).into(), (pt.y - rect.top()).into()),
                DVec2::new(rect.width().into(), rect.height().into()),
            )?;
            if self.pick_stale {
                return None;
            }
            if let Some(cached) = self
                .panels
                .hover
                .as_ref()
                .filter(|h| h.ray == ray && h.visibility == self.settings.visibility)
            {
                return cached.cursor;
            }
            let cursor = (|| {
                let hit = self.pick_index.as_ref()?.pick(
                    &ray,
                    &r.scene,
                    &r.library,
                    &self.settings.visibility,
                    PICK_MAX_DISTANCE_M,
                )?;
                let e = r.scene.entity(hit.entity)?;
                let frame = r
                    .scene
                    .spline
                    .attachment_frame(RailIndex(e.rail), TrackPos(e.track_pos))?;
                Some((
                    e.track_pos + frame.inverse().transform_point3(hit.point).z,
                    e.rail,
                ))
            })();
            self.panels.hover = Some(HoverSample {
                ray,
                visibility: self.settings.visibility,
                cursor,
            });
            cursor
        });

        let alt = ui.input(|input| input.modifiers.alt);
        let captured = self.edit_viewport(ui, &response, rect, pose_before);
        if !captured && response.hovered() && !alt {
            let wants_click = response.clicked_by(egui::PointerButton::Primary);
            if wants_click {
                self.on_primary_click(&response, rect, ppp, &pose_before);
            }
        }
        if !captured && self.work.placing.is_none() {
            self.handle_viewport_input(ui, &response, rect, ppp);
        }

        // Recompute the final pose for rendering after input/state changes.
        let pose = self.current_pose().unwrap_or(pose_before);
        self.cached_pose = Some(pose);
        self.update_extras(ui, &response, rect, pose);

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
        if self.studio.play || self.streaming {
            self.last_stats = self.renderer.render(&input);
        } else if let Some(stats) = self.renderer.paused_frame(&input) {
            self.last_stats = stats;
        }

        if let Some(texture_id) = self.texture_id {
            let painter = ui.painter_at(rect);
            painter.image(
                texture_id,
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
            if self.studio.prefs.compass {
                studio::compass(&painter, rect, pose)
            }
            if let Some(selected) = self.selected {
                let label = self
                    .route
                    .as_ref()
                    .and_then(|route| route.scene.entity(selected))
                    .map(|entity| self.locale.entity(&entity.label))
                    .unwrap_or_default();
                if !label.is_empty() {
                    painter.text(
                        egui::pos2(rect.left() + 10.0, rect.bottom() - 8.0),
                        egui::Align2::LEFT_BOTTOM,
                        local!(
                            lang,
                            "Selected: {label}  (yellow wireframe AABB)",
                            "已選取 {label}（黃色包圍盒）"
                        ),
                        egui::FontId::monospace(13.0),
                        egui::Color32::from_rgb(255, 230, 120),
                    );
                }
            }
        } else {
            ui.painter_at(rect)
                .rect_filled(rect, 0.0, egui::Color32::from_rgb(14, 20, 30));
        }
    }

    fn draw_open_dialog(&mut self, ctx: &egui::Context) {
        if let Some(path) = self
            .browser
            .draw(ctx, self.locale, self.last_error.as_deref())
        {
            if let Err(error) = self.load_route(&path, false) {
                self.last_error = Some(format!("{error:#}"));
            }
        }
    }
}

impl eframe::App for EditorApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.workspace_ui(ui);
    }
}

impl EditorApp {
    fn workspace_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.update_fps();
        self.process_bridge();
        #[cfg(not(test))]
        self.poll_terminal(&ctx);
        if console::terminal_key(&ctx) {
            self.open_terminal();
        }
        self.console.hotkeys(&ctx);
        self.mode_before_ui = self.mode;
        self.poll_stream();
        self.upload_pending();

        if self.local.is_none() {
            if let Some(path) = self.edit_asset.take() {
                self.open_local(Some(path));
            } else if !ctx.text_edit_focused()
                && !self.browser.open
                && self.selected.is_some()
                && ctx.input_mut(|i| {
                    local::consume_shortcut(i, egui::Modifiers::NONE, egui::Key::Tab)
                })
            {
                self.open_local(None);
            }
        }
        if self.local.is_some() {
            self.local_ui(ui);
            // Pointer and keyboard events request immediate frames. Idle
            // local views need only service the bridge and stream progress.
            if self.streaming || ctx.input(|i| i.pointer.any_down()) || self.local.is_none() {
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
            return;
        }

        // Accept drag-and-dropped route files.
        let mut pending_drop: Option<PathBuf> = None;
        let dropped = ctx.input(|input| input.raw.dropped_files.clone());
        for file in dropped {
            if let Some(path) = file.path {
                if route_file(&path) {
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

        self.shell(ui);
        self.console_panel(ui);
        self.history_keys(ui);
        let docked = self.route.is_some() && self.studio.table.open && !self.studio.table.floating;
        if docked {
            egui::CentralPanel::default().show(ui, |ui| self.timetable(ui));
        } else {
            self.draw_toolbar(ui);
            self.edit_toolbar(ui);
            self.shelf(ui);
            self.draw_outliner(ui);
            self.draw_inspector(ui);
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    self.draw_viewport(ui);
                    if self.studio.table.floating {
                        self.timetable(ui);
                    }
                });
        }
        self.draw_open_dialog(&ctx);
        self.studio_windows(&ctx);
        self.edit_dialogs(&ctx);
        // Continuous repaint for FPS, streaming progress and camera animation.
        ctx.request_repaint();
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
    ui.label(egui::RichText::new(Locale::current(ui).tr(key)).weak());
    let raw = value.into();
    let display = if matches!(key, "Asset.Resolved" | "File" | "Route") {
        raw.split_once("Railway")
            .map_or(raw.as_str(), |(_, v)| v.trim_start_matches(['/', '\\']))
    } else {
        &raw
    };
    let response = ui.add(
        egui::Label::new(egui::RichText::new(display).monospace())
            .wrap()
            .selectable(true),
    );
    if display != raw {
        response.on_hover_text(raw);
    }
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

fn pose_string(lang: Locale, pose: Option<crate::scene::PoseDisplay>) -> Option<String> {
    pose.map(|pose| {
        local!(
            lang,
            "X {:.3}  Y {:.3}  Yaw {:.3}°  Pitch {:.3}°  Roll {:.3}°",
            "X {:.3}  Y {:.3}  偏航 {:.3}°  俯仰 {:.3}°  翻滾 {:.3}°",
            pose.x,
            pose.y,
            pose.yaw,
            pose.pitch,
            pose.roll
        )
    })
}

fn beacon_lines(ui: &mut egui::Ui, beacon: &BeaconInfo) {
    let lang = Locale::current(ui);
    let type_hex = format!("0x{:08x}", beacon.beacon_type as u32);
    let section = match (beacon.resolved_section, beacon.linked_section) {
        (Some(resolved), Some(linked)) if resolved == linked => {
            format!("#{resolved}")
        }
        (resolved, linked) => local!(
            lang,
            "resolved {}, linked {}",
            "解析為 {}，連接至 {}",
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
        local!(
            lang,
            "offset {} · anchor #{} · {section}",
            "偏移 {} · 基準 #{} · {section}",
            beacon.section_offset,
            beacon.section_anchor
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
    let lang = Locale::current(ui);
    kv(ui, "Section.Index", section.block_index.to_string());
    kv(
        ui,
        "Section.Aspects",
        local!(
            lang,
            "{} aspect(s): {}",
            "{} 種信號顯示 · {}",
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
    let lang = Locale::current(ui);
    kv(ui, "Asset.Declared", asset.declared.clone());
    kv(ui, "Asset.Resolved", asset.display_path());
    kv(
        ui,
        "Asset.Exists",
        local!(
            lang,
            "{} · table {} · index {}",
            "{} · 資產表 {} · 編號 {}",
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
            local!(
                lang,
                "{} vertices · {} triangles · {} submeshes · {} parts{}",
                "{} 頂點 · {} 三角形 · {} 子網格 · {} 組件{}",
                stats.vertices,
                stats.triangles,
                stats.submeshes,
                stats.parts,
                if stats.animated {
                    lang.tr(" · animated")
                } else {
                    ""
                }
            ),
        );
        kv(
            ui,
            "Mesh load",
            local!(
                lang,
                "loaded · {} warning(s)",
                "已載入 · {} 項警告",
                stats.warnings
            ),
        );
    } else if let Some(error) = failure {
        kv(
            ui,
            "Mesh load",
            local!(lang, "FAILED: {error}", "失敗 · {error}"),
        );
    } else if loaded {
        kv(ui, "Mesh load", lang.tr("loaded (empty geometry)"));
    } else if asset.key.is_some() {
        kv(ui, "Mesh load", lang.tr("pending streaming / upload"));
    } else {
        kv(ui, "Mesh load", lang.tr("unresolved (no asset file)"));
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
    let lang = Locale::current(ui);
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.heading(lang.entity(&entity.label));
        ui.label(egui::RichText::new(format!("· {}", lang.tr(entity.kind.label()))).weak());
        ui.label(
            egui::RichText::new(local!(lang, "entity #{}", "物件 #{}", entity.id))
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
                        pose_string(lang, entity.pose)
                            .unwrap_or_else(|| lang.tr("— (not pose-placed)").to_owned()),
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
                        kv(ui, "Asset", lang.tr("— (procedural marker)"));
                    }
                    if let Some(hit) = hit {
                        kv(
                            ui,
                            "Picked hit",
                            local!(
                                lang,
                                "{} · {:.3} m · ({:.2}, {:.2}, {:.2}) · {} · {} shapes / {:.1} ms",
                                "{} · {:.3} m · ({:.2}, {:.2}, {:.2}) · {} · {} 個形狀 / {:.1} ms",
                                lang.tr(hit_kind_label(hit.hit_kind)),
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
            ui.strong(lang.tr("CST provenance"));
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
            ui.label(egui::RichText::new(lang.tr("Raw CST expression")).weak());
            raw_command(ui, &entity.provenance.raw);
            if !entity.details.is_empty() {
                ui.add_space(6.0);
                ui.separator();
                ui.strong(lang.tr("Command details"));
                egui::Grid::new("bve-details-grid")
                    .num_columns(2)
                    .striped(true)
                    .spacing([10.0, 4.0])
                    .show(ui, |ui| {
                        for (key, value) in &entity.details {
                            kv(ui, key, lang.tr(value));
                        }
                    });
            }
        });
}

fn route_diagnostics(ui: &mut egui::Ui, lang: Locale, notes: &[bve_core::RouteWarning]) {
    if notes.is_empty() {
        return;
    }
    ui.label(local!(
        lang,
        "Route warnings ({})",
        "路線警告（{}）",
        notes.len()
    ));
    // Virtual rows keep large routes responsive. Hover for untruncated source details.
    let height = ui.text_style_height(&egui::TextStyle::Small);
    egui::ScrollArea::vertical()
        .id_salt("route-warnings")
        .max_height(180.)
        .show_rows(ui, height, notes.len(), |ui, rows| {
            for w in &notes[rows] {
                let file = w.file.file_name().unwrap_or_default().to_string_lossy();
                let label = format!("{} · {} · {}:{}", w.command, w.message, file, w.line);
                ui.add(egui::Label::new(egui::RichText::new(label).small()).truncate())
                    .on_hover_text(format!(
                        "{}:{}\n{}\n{}",
                        w.file.display(),
                        w.line,
                        w.command,
                        w.message
                    ));
            }
        });
}

fn route_summary(ui: &mut egui::Ui, route: &LoadedRoute, app: &EditorApp) {
    let lang = Locale::current(ui);
    let counts: &SceneCounts = &route.scene.counts;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.label(lang.tr("Nothing selected. Click any placed object, block structure, beacon, signal, section gate, stop or station marker in the 3D viewport, or pick an entry from the outliner."));
            ui.add_space(6.0);
            ui.separator();
            ui.strong(lang.tr("Route summary"));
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
                        local!(
                            lang,
                            "{:.3} km · block length {:.1} m · {} CST file(s)",
                            "{:.3} km · 區塊長度 {:.1} m · {} 個語法樹檔案",
                            route.scene.extent / 1000.0,
                            route.scene.block_length,
                            route.scene.source_files
                        ),
                    );
                    kv(
                        ui,
                        "Entities",
                        local!(
                            lang,
                            "{} ({} placements · {} procedural instances · {} unique assets)",
                            "{}（{} 個放置物件 · {} 個程序實例 · {} 項相異資產）",
                            counts.entities,
                            counts.placements,
                            counts.procedural_instances,
                            counts.unique_assets
                        ),
                    );
                    kv(
                        ui,
                        "Composition",
                        local!(
                            lang,
                            "{} rail · {} wall · {} dike · {} crack · {} pole\n{} ground · {} freeobj\n{} beacon · {} SigF · {} section · {} stop · {} station",
                            "{} 軌道 · {} 牆身 · {} 路基 · {} 軌道間填補物 · {} 架空電纜支柱\n{} 地面 · {} 自由物件\n{} 應答器 · {} 自訂信號機 · {} 閉塞區間 · {} 停車位置 · {} 車站",
                            counts.rails,
                            counts.walls,
                            counts.dikes,
                            counts.cracks,
                            counts.poles,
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
                        local!(
                            lang,
                            "{} loaded · {} failed · {} triangles · {} GPU meshes · {} textures",
                            "{} 已載入 · {} 失敗 · {} 三角形 · {} GPU 網格 · {} 紋理",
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
                        local!(
                            lang,
                            "route load {:.1} ms · scene plan {:.1} ms · first skeleton frame budget < 200 ms (release)",
                            "載入路線 {:.1} ms · 建立場景 {:.1} ms · 首幀目標少於 200 ms",
                            app.route_load_ms, app.scene_build_ms
                        ),
                    );
                    kv(
                        ui,
                        "Camera",
                        local!(
                            lang,
                            "{} · FPS {:.0} · last frame CPU {:.2} ms",
                            "{} · FPS {:.0} · 上一幀 CPU {:.2} ms",
                            lang.tr(match app.mode {
                                CameraMode::TrackFollow => "Track-Follow",
                                CameraMode::FreeFly => "Free-Fly",
                                CameraMode::Orbit => "Orbit",
                            }),
                            app.fps,
                            app.last_stats.total_ms
                        ),
                    );
                });
            if let Some(elapsed) = app.stream_elapsed_ms {
                ui.small(local!(
                    lang,
                    "Background decode batch: {:.0} ms; progressive GPU upload budget {:.0} ms/frame.",
                    "背景解碼 {:.0} ms，GPU 上傳每幀預算 {:.0} ms。",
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
            if !failed.is_empty() || !warnings.is_empty() || !route.route_warnings.is_empty() {
                ui.add_space(6.0);
                ui.separator();
                ui.strong(lang.tr("Decoder diagnostics"));
                route_diagnostics(ui,lang,&route.route_warnings);
                for line in failed {
                    ui.colored_label(egui::Color32::from_rgb(255, 160, 110), line);
                }
                for line in warnings {
                    ui.label(egui::RichText::new(line).small());
                }
            }
            ui.add_space(8.0);
            ui.separator();
            ui.strong(lang.tr("Controls"));
            ui.label(if lang == Locale::En {
                "Track-Follow uses the mileage control and station list.\nFree-Fly uses WASD, Q/E and right-drag. Scroll to adjust speed.\nOrbit with Alt and left-drag. Scroll to zoom.\nClick to inspect. Press F to frame the selection."
            } else {
                "軌道跟隨可用里程滑桿及車站清單定位。\n自由飛行使用 WASD 和 Q/E 移動，按住右鍵環視，滾輪調速。\n環繞時按住 Alt 及左鍵拖曳，滾輪縮放。\n點選物件檢視屬性，按 F 聚焦。"
            });
        });
}

/// Launches the native editor window. `route` is optionally loaded at startup.
pub fn run_gui(route: Option<PathBuf>) -> Result<()> {
    let mut native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1600.0, 900.0])
            .with_min_inner_size([1080.0, 680.0])
            .with_title("openBVE 3D 路線及資產工作室"),
        ..eframe::NativeOptions::default()
    };
    // Some panoramic skies exceed wgpu's 8192 default.
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) =
        &mut native_options.wgpu_options.wgpu_setup
    {
        let original = setup.device_descriptor.clone();
        setup.device_descriptor = std::sync::Arc::new(move |adapter| {
            let mut desc = original(adapter);
            desc.required_limits.max_texture_dimension_2d =
                adapter.limits().max_texture_dimension_2d;
            desc
        });
    }
    let result = eframe::run_native(
        "openBVE 3D 路線及資產工作室",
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
