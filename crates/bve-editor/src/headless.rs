//! Headless GPU context creation, offscreen smoke checks, and frame pixel
//! analysis shared by the integration test and `--headless-check` CLI.

use crate::logging::{self, Level};
use std::path::Path;
use std::time::Instant;

use anyhow::{anyhow, Context as _, Result};
use bve_core::{RailIndex, RouteDocument, TrackPos};
use eframe::wgpu;

use crate::asset::{load_assets_blocking, AssetLibrary};
use crate::camera::{track_follow_pose, TrackCameraState, TrackView};
use crate::paths::LoadContext;
use crate::picking::PickIndex;
use crate::renderer::{
    FrameInput, RenderSettings, RouteRenderer, DEFAULT_DRAW_DISTANCE_M, MIN_DRAW_DISTANCE_M,
};
use crate::scene::RouteScene;

/// A headless `wgpu` instance/adapter/device/queue.
pub struct GpuContext {
    /// Instance (kept for diagnostics/adapter enumeration).
    pub instance: wgpu::Instance,
    /// Chosen adapter.
    pub adapter: wgpu::Adapter,
    /// Logical device.
    pub device: wgpu::Device,
    /// Command queue.
    pub queue: wgpu::Queue,
    /// Adapter name/backend/driver summary.
    pub adapter_summary: String,
    /// Whether this adapter is a fallback/software adapter.
    pub is_fallback: bool,
}

/// Creates an offscreen `wgpu` device without any window/surface. Tries the
/// high-performance adapter first, then any adapter, then a fallback adapter.
pub fn create_gpu_context() -> Result<GpuContext> {
    let descriptor = wgpu::InstanceDescriptor {
        backends: wgpu::Backends::from_env().unwrap_or_else(wgpu::Backends::all),
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    };
    let instance = wgpu::Instance::new(descriptor);
    let options = [
        wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        },
        wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
        },
        wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::None,
            compatible_surface: None,
            force_fallback_adapter: true,
        },
    ];
    let mut adapter = None;
    let mut last_error = String::new();
    for option in options {
        match pollster::block_on(instance.request_adapter(&option)) {
            Ok(found) => {
                adapter = Some(found);
                break;
            }
            Err(error) => last_error = error.to_string(),
        }
    }
    let adapter = adapter.ok_or_else(|| {
        anyhow!("no usable wgpu adapter found for headless rendering: {last_error}")
    })?;
    let info = adapter.get_info();
    let mut device_descriptor = wgpu::DeviceDescriptor {
        label: Some("bve-headless-device"),
        required_features: wgpu::Features::empty(),
        required_limits: wgpu::Limits {
            max_texture_dimension_2d: adapter.limits().max_texture_dimension_2d,
            ..Default::default()
        },
        ..wgpu::DeviceDescriptor::default()
    };
    bve_fidelity::configure(&adapter, &mut device_descriptor);
    let (device, queue) = pollster::block_on(adapter.request_device(&device_descriptor))
        .map_err(|error| anyhow!("failed to create headless wgpu device: {error}"))?;
    let is_fallback = info.device_type == wgpu::DeviceType::Cpu;
    let adapter_summary = format!(
        "{} ({:?}, {:?}{})",
        info.name,
        info.backend,
        info.device_type,
        if is_fallback { ", fallback" } else { "" }
    );
    logging::record(Level::Info, "gpu", &adapter_summary);
    Ok(GpuContext {
        instance,
        adapter,
        device,
        queue,
        adapter_summary,
        is_fallback,
    })
}

/// Summary statistics of one rendered RGBA8 frame.
#[derive(Clone, Debug, Default)]
pub struct PixelStats {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Pixels differing noticeably from the expected clear color.
    pub non_background_pixels: usize,
    /// Fraction of pixels that differ from the clear color.
    pub coverage: f32,
    /// Number of unique RGB colors sampled with a coarse bucket (diagnostic).
    pub distinct_buckets: usize,
    /// Top-left pixel as RGBA (diagnostic).
    pub corner_pixel: [u8; 4],
}

impl PixelStats {
    /// Returns whether the frame contains meaningful non-background content.
    #[must_use]
    pub fn has_content(&self) -> bool {
        self.non_background_pixels >= 64 && self.coverage >= 0.0005
    }
}

/// Converts a linear channel value to an sRGB byte (the render target is
/// `Rgba8UnormSrgb`, so readback bytes are sRGB-encoded).
#[must_use]
pub fn linear_to_srgb_byte(linear: f64) -> u8 {
    let value = linear.clamp(0.0, 1.0);
    let encoded = if value <= 0.003_130_8 {
        12.92 * value
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Computes expected sRGB readback bytes for a linear clear color.
#[must_use]
pub fn expected_clear_bytes(clear: [f32; 4]) -> [u8; 4] {
    [
        linear_to_srgb_byte(f64::from(clear[0])),
        linear_to_srgb_byte(f64::from(clear[1])),
        linear_to_srgb_byte(f64::from(clear[2])),
        linear_to_srgb_byte(f64::from(clear[3])),
    ]
}

/// Analyzes a tightly packed RGBA8 frame against the expected clear color.
#[must_use]
pub fn analyze_frame(rgba: &[u8], width: u32, height: u32, clear_linear: [f32; 4]) -> PixelStats {
    let mut stats = PixelStats {
        width,
        height,
        ..PixelStats::default()
    };
    let expected = expected_clear_bytes(clear_linear);
    let pixel_count = width as usize * height as usize;
    if pixel_count == 0 || rgba.len() < pixel_count * 4 {
        return stats;
    }
    stats.corner_pixel = [rgba[0], rgba[1], rgba[2], rgba[3]];
    let mut buckets = std::collections::HashSet::new();
    for pixel in rgba.chunks_exact(4).take(pixel_count) {
        let diff = pixel[0].abs_diff(expected[0]).max(
            pixel[1]
                .abs_diff(expected[1])
                .max(pixel[2].abs_diff(expected[2])),
        );
        if diff > 10 {
            stats.non_background_pixels += 1;
        }
        if buckets.len() < 4096 {
            buckets.insert((pixel[0] >> 4, pixel[1] >> 4, pixel[2] >> 4));
        }
    }
    stats.coverage = stats.non_background_pixels as f32 / pixel_count as f32;
    stats.distinct_buckets = buckets.len();
    stats
}

/// Detailed report produced by a real-route headless smoke check.
#[derive(Clone, Debug)]
pub struct HeadlessReport {
    /// Route path tested.
    pub route_path: std::path::PathBuf,
    /// Adapter summary.
    pub adapter: String,
    /// Root route encoding.
    pub root_encoding: String,
    /// Route load time in ms.
    pub route_load_ms: f64,
    /// Scene planning time in ms.
    pub scene_build_ms: f64,
    /// GPU context + renderer creation time in ms.
    pub gpu_init_ms: f64,
    /// Time from start until the first skeleton frame was submitted/read back.
    pub first_skeleton_total_ms: f64,
    /// Skeleton-frame CPU render time.
    pub skeleton_frame_ms: f64,
    /// Skeleton-frame pixel statistics.
    pub skeleton_pixels: PixelStats,
    /// Asset loading time (background decoder, run synchronously in the check).
    pub asset_load_ms: f64,
    /// GPU upload time for all loaded assets.
    pub gpu_upload_ms: f64,
    /// Number of unique asset keys queued.
    pub assets_queued: usize,
    /// Number of successfully parsed assets.
    pub assets_loaded: usize,
    /// Number of failed asset loads.
    pub asset_failures: usize,
    /// Total decoded textures uploaded (including first-claim duplicates).
    pub textures_uploaded: usize,
    /// Number of textures that failed to decode/upload.
    pub texture_failures: usize,
    /// Semantic route diagnostics, counted separately from asset failures.
    pub route_warnings: usize,
    /// Asset warnings collected.
    pub warnings: usize,
    /// First few non-fatal decoder warnings (texture misses, failed states, ...).
    pub warning_samples: Vec<String>,
    /// Failed asset summary lines, if any.
    pub failed_asset_samples: Vec<String>,
    /// Loaded mesh triangles (CPU count).
    pub mesh_triangles: usize,
    /// GPU mesh count after upload.
    pub gpu_meshes: usize,
    /// Last rendered frame statistics.
    pub last_frame: crate::renderer::FrameStats,
    /// Pixel statistics for the last rendered frame.
    pub last_pixels: PixelStats,
    /// Pick index build time in ms.
    pub pick_build_ms: f64,
    /// Pick index shape count.
    pub pick_shapes: usize,
    /// Pick index BVH stats summary.
    pub pick_bvh: String,
    /// Optional summary of a center-screen pick.
    pub center_pick: Option<String>,
    /// Any wgpu validation error captured (must be None for a clean pass).
    pub validation_error: Option<String>,
    /// Scene counts.
    pub scene_counts: crate::scene::SceneCounts,
}

impl HeadlessReport {
    /// Returns whether every hard correctness gate passed.
    #[must_use]
    pub fn passed(&self) -> bool {
        self.validation_error.is_none()
            && self.asset_failures == 0
            && self.last_pixels.has_content()
            && self.skeleton_pixels.has_content()
            && self.last_frame.visible_instances > 0
            && self.gpu_meshes > 0
    }
}

/// Runs the full real-route headless smoke check:
///
/// 1. load route + plan scene + render an asset-free skeleton frame (procedural
///    rails/markers + full-route alignment) and measure time-to-first-frame;
/// 2. load every referenced asset in parallel and upload all GPU resources;
/// 3. render additional frames and read back pixels;
/// 4. build the CPU picking index and attempt a center-screen pick;
/// 5. assert zero captured wgpu validation errors.
pub fn run_headless_real_route(
    route_path: &Path,
    width: u32,
    height: u32,
    draw_distance_m: f64,
) -> Result<HeadlessReport> {
    let total_start = Instant::now();
    let route_start = Instant::now();
    let document = RouteDocument::load(route_path)
        .with_context(|| format!("failed to load route {}", route_path.display()))?;
    let route_load_ms = route_start.elapsed().as_secs_f64() * 1000.0;
    let scene_start = Instant::now();
    let mut scene = RouteScene::build(&document).context("failed to plan route scene")?;
    let scene_build_ms = scene_start.elapsed().as_secs_f64() * 1000.0;

    logging::loaded(&document, route_load_ms, scene_build_ms);
    let gpu_start = Instant::now();
    let gpu = create_gpu_context().context("failed to create headless GPU context")?;
    let gpu = gpu;
    let validation_scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut renderer = RouteRenderer::new(&gpu.device, &gpu.queue);
    renderer.ensure_target(width.max(1), height.max(1));
    let gpu_init_ms = gpu_start.elapsed().as_secs_f64() * 1000.0;

    // A full-screen sky would make the clear-colour coverage test pass
    // even for an empty scene. Keep both measured frames geometry-only.
    let mut settings = RenderSettings {
        sky: false,
        draw_distance_m: draw_distance_m.clamp(MIN_DRAW_DISTANCE_M, 15_000.0),
        ..RenderSettings::default()
    };
    let initial_track_pos = scene.initial_track_pos();
    let initial_pose = track_follow_pose(
        &scene.spline,
        &TrackCameraState {
            track_pos: initial_track_pos,
            rail: RailIndex(0),
            view: TrackView::Cab,
        },
        60.0_f64.to_radians(),
        0.15,
        120_000.0,
    )
    .ok_or_else(|| anyhow!("failed to evaluate initial Track-Follow camera pose"))?;

    // --- 1. Skeleton frame: no assets needed (procedural rails, markers and
    // full-route alignment lines are already present).
    let empty_library = AssetLibrary::new();
    let skeleton_input = FrameInput {
        scene: &scene,
        library: &empty_library,
        pose: &initial_pose,
        settings: &settings,
        selected_entity: None,
    };
    let skeleton_frame_start = Instant::now();
    let skeleton_stats = renderer.render(&skeleton_input);
    let skeleton_rgba = renderer
        .read_target_rgba()
        .map_err(|error| anyhow!("skeleton readback failed: {error}"))?;
    let skeleton_frame_ms = skeleton_frame_start.elapsed().as_secs_f64() * 1000.0;
    let skeleton_pixels = analyze_frame(&skeleton_rgba, width, height, settings.clear_color);
    let first_skeleton_total_ms = total_start.elapsed().as_secs_f64() * 1000.0;
    let _ = skeleton_stats;

    // --- 2. Load all assets in parallel on the CPU decoder pool.
    let context = LoadContext::from_document(&document);
    let asset_start = Instant::now();
    let results = load_assets_blocking(&scene.asset_keys, &context);
    let asset_load_ms = asset_start.elapsed().as_secs_f64() * 1000.0;
    let mut library = AssetLibrary::new();
    for result in results {
        library.insert(result);
    }
    let assets_queued = scene.asset_keys.len();
    let assets_loaded = library.loaded_count();
    let asset_failures = library.failed_count();
    let warnings = library.warnings().count();
    let warning_samples: Vec<String> = library.warnings().take(6).cloned().collect();
    let failed_asset_samples: Vec<String> = library
        .failed
        .iter()
        .take(5)
        .map(|(key, error)| format!("{}: {error}", key.path().display()))
        .collect();
    let mesh_triangles = library.total_triangles();
    scene.refresh_bounds(&library);

    let upload_start = Instant::now();
    let upload_stats = renderer.upload_all(&library);
    let gpu_upload_ms = upload_start.elapsed().as_secs_f64() * 1000.0;

    // --- 3. Render a few frames at distinct route positions.
    let extent = scene.extent;
    let positions = [
        initial_track_pos,
        (extent * 0.34).clamp(0.0, extent),
        (extent * 0.55).clamp(0.0, extent),
        (extent - 300.0).max(0.0),
    ];
    let mut last_frame = skeleton_stats;
    let mut last_pixels = skeleton_pixels.clone();
    for (index, track_pos) in positions.iter().enumerate() {
        let Some(pose) = track_follow_pose(
            &scene.spline,
            &TrackCameraState {
                track_pos: *track_pos,
                rail: RailIndex(0),
                view: if index % 2 == 0 {
                    TrackView::Cab
                } else {
                    TrackView::Chase
                },
            },
            60.0_f64.to_radians(),
            0.15,
            120_000.0,
        ) else {
            continue;
        };
        // Exercise the sky pipeline on intermediate views under validation.
        settings.sky = index + 1 < positions.len();
        let input = FrameInput {
            scene: &scene,
            library: &library,
            pose: &pose,
            settings: &settings,
            selected_entity: None,
        };
        last_frame = renderer.render(&input);
        let rgba = renderer
            .read_target_rgba()
            .map_err(|error| anyhow!("frame {index} readback failed: {error}"))?;
        last_pixels = analyze_frame(&rgba, width, height, settings.clear_color);
    }

    // --- 4. Pick index + center-screen pick.
    let pick_start = Instant::now();
    let pick_index = PickIndex::build(&scene, &library);
    let pick_build_ms = pick_start.elapsed().as_secs_f64() * 1000.0;
    let center_pick = initial_pose
        .pixel_ray(
            glam::DVec2::new(f64::from(width) * 0.5, f64::from(height) * 0.5),
            glam::DVec2::new(f64::from(width), f64::from(height)),
        )
        .and_then(|ray| pick_index.pick(&ray, &scene, &library, &settings.visibility, 120_000.0))
        .map(|hit| {
            let label = scene
                .entity(hit.entity)
                .map(|entity| entity.label.clone())
                .unwrap_or_else(|| "<missing>".to_owned());
            format!(
                "{} ({}) at {:.2} m: {}",
                label,
                super::picking::hit_kind_label(hit.hit_kind),
                hit.distance,
                hit.source.as_deref().unwrap_or("-")
            )
        });
    // --- 5. Pop validation scope and read any captured error.
    let validation_error =
        pollster::block_on(validation_scope.pop()).map(|error| format!("{error:?}"));
    logging::validation(validation_error.as_deref());
    let pick_bvh = format!(
        "{} items / {} nodes / {} leaves / depth {}",
        pick_index.stats().items,
        pick_index.stats().nodes,
        pick_index.stats().leaves,
        pick_index.stats().max_depth
    );

    Ok(HeadlessReport {
        route_path: route_path.to_path_buf(),
        adapter: gpu.adapter_summary.clone(),
        root_encoding: scene.root_encoding.clone(),
        route_load_ms,
        scene_build_ms,
        gpu_init_ms,
        first_skeleton_total_ms,
        skeleton_frame_ms,
        skeleton_pixels,
        asset_load_ms,
        gpu_upload_ms,
        assets_queued,
        assets_loaded,
        asset_failures,
        textures_uploaded: upload_stats.textures_uploaded,
        texture_failures: renderer.failed_texture_count(),
        route_warnings: document.index().warnings.len(),
        warnings,
        warning_samples,
        failed_asset_samples,
        mesh_triangles,
        gpu_meshes: renderer.gpu_mesh_count(),
        last_frame,
        last_pixels,
        pick_build_ms,
        pick_shapes: pick_index.len(),
        pick_bvh,
        center_pick,
        validation_error,
        scene_counts: scene.counts.clone(),
    })
}

/// Formats a human-readable report for `--headless-check`.
#[must_use]
pub fn format_report(report: &HeadlessReport) -> String {
    let mut out = String::new();
    let push = |out: &mut String, line: &str| {
        out.push_str(line);
        out.push('\n');
    };
    push(&mut out, "bve-editor real-route headless wgpu smoke check");
    push(
        &mut out,
        &format!("  route: {}", report.route_path.display()),
    );
    push(&mut out, &format!("  adapter: {}", report.adapter));
    push(
        &mut out,
        &format!("  root encoding: {}", report.root_encoding),
    );
    push(
        &mut out,
        &format!("  route warnings: {}", report.route_warnings),
    );
    push(
        &mut out,
        &format!(
            "  scene: {} entities, {} placements, {} unique assets, {} procedural instances",
            report.scene_counts.entities,
            report.scene_counts.placements,
            report.scene_counts.unique_assets,
            report.scene_counts.procedural_instances,
        ),
    );
    push(
        &mut out,
        &format!(
            "  composition: rails={} walls={} dikes={} poles={} forms={} roofs={} cracks={} grounds={} freeobjs={} beacons={} sigf={} sections={} limits={} stops={} stations={}",
            report.scene_counts.rails,
            report.scene_counts.walls,
            report.scene_counts.dikes,
            report.scene_counts.poles,
            report.scene_counts.forms,
            report.scene_counts.roofs,
            report.scene_counts.cracks,
            report.scene_counts.grounds,
            report.scene_counts.free_objects,
            report.scene_counts.beacons,
            report.scene_counts.sigfs,
            report.scene_counts.sections,
            report.scene_counts.limits,
            report.scene_counts.stops,
            report.scene_counts.stations,
        ),
    );
    push(
        &mut out,
        &format!(
            "  startup: route_load={:.1} ms, scene_plan={:.1} ms, skeleton_frame_cpu={:.1} ms, route_open_total={:.1} ms (GUI-equivalent, GPU already initialized; target < 200 ms)",
            report.route_load_ms,
            report.scene_build_ms,
            report.skeleton_frame_ms,
            report.route_load_ms + report.scene_build_ms + report.skeleton_frame_ms,
        ),
    );
    push(
        &mut out,
        &format!(
            "  headless harness: gpu_init={:.1} ms, time_to_skeleton_frame={:.1} ms (includes one-time adapter/device creation)",
            report.gpu_init_ms,
            report.first_skeleton_total_ms,
        ),
    );
    push(
        &mut out,
        &format!(
            "  skeleton pixels: {}/{} non-background ({:.3}% coverage), {} color buckets",
            report.skeleton_pixels.non_background_pixels,
            report.skeleton_pixels.width as usize * report.skeleton_pixels.height as usize,
            report.skeleton_pixels.coverage * 100.0,
            report.skeleton_pixels.distinct_buckets,
        ),
    );
    push(
        &mut out,
        &format!(
            "  assets: queued={} loaded={} failed={} triangles={} warnings={}",
            report.assets_queued,
            report.assets_loaded,
            report.asset_failures,
            report.mesh_triangles,
            report.warnings,
        ),
    );
    push(
        &mut out,
        &format!(
            "  asset load: {:.1} ms; GPU upload: {:.1} ms; textures uploaded={} failed={}; GPU meshes={}",
            report.asset_load_ms,
            report.gpu_upload_ms,
            report.textures_uploaded,
            report.texture_failures,
            report.gpu_meshes,
        ),
    );
    push(
        &mut out,
        &format!(
            "  last frame: {}x{}, {} visible instances ({} placements + {} markers), {} draw calls, {} triangles, cull {:.1} ms, total CPU {:.2} ms",
            report.last_frame.width,
            report.last_frame.height,
            report.last_frame.visible_instances,
            report.last_frame.visible_placements,
            report.last_frame.visible_procedural,
            report.last_frame.draw_calls,
            report.last_frame.triangles_submitted,
            report.last_frame.cull_ms,
            report.last_frame.total_ms,
        ),
    );
    push(
        &mut out,
        &format!(
            "  culling: frustum={} distance={} hidden_layer={} empty={} pending_upload={}",
            report.last_frame.frustum_culled,
            report.last_frame.distance_culled,
            report.last_frame.layer_hidden,
            report.last_frame.empty_culled,
            report.last_frame.pending_upload,
        ),
    );
    push(
        &mut out,
        &format!(
            "  last pixels: {}/{} non-background ({:.3}% coverage), {} color buckets",
            report.last_pixels.non_background_pixels,
            report.last_pixels.width as usize * report.last_pixels.height as usize,
            report.last_pixels.coverage * 100.0,
            report.last_pixels.distinct_buckets,
        ),
    );
    push(
        &mut out,
        &format!(
            "  picking: {} shapes, build {:.1} ms, BVH {}; center pick: {}",
            report.pick_shapes,
            report.pick_build_ms,
            report.pick_bvh,
            report.center_pick.as_deref().unwrap_or("(none)")
        ),
    );
    push(
        &mut out,
        &format!(
            "  wgpu validation errors: {}",
            if report.validation_error.is_some() {
                "CAPTURED"
            } else {
                "0"
            }
        ),
    );
    if let Some(error) = &report.validation_error {
        push(&mut out, &format!("  validation error detail: {error}"));
    }
    if !report.warning_samples.is_empty() {
        push(
            &mut out,
            &format!(
                "  decoder warnings (first {}):",
                report.warning_samples.len()
            ),
        );
        for warning in &report.warning_samples {
            push(&mut out, &format!("    - {warning}"));
        }
    }
    if !report.failed_asset_samples.is_empty() {
        push(
            &mut out,
            &format!(
                "  failed assets (first {}):",
                report.failed_asset_samples.len()
            ),
        );
        for failure in &report.failed_asset_samples {
            push(&mut out, &format!("    - {failure}"));
        }
    }
    push(
        &mut out,
        &format!(
            "  RESULT: {}",
            if report.passed() { "PASS" } else { "FAIL" }
        ),
    );
    out
}

/// Default draw distance used by the headless check when none is supplied.
#[must_use]
pub fn default_draw_distance() -> f64 {
    DEFAULT_DRAW_DISTANCE_M
}

/// Convenience: route path + track position formatted for logs.
#[must_use]
pub fn describe_position(path: &Path, track_pos: TrackPos) -> String {
    format!("{} @ {:.1} m", path.display(), track_pos.0)
}
