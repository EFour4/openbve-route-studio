//! CPU mesh preparation, texture decoding, and non-blocking background asset
//! streaming.
//!
//! The loader turns `bve-formats` meshes and preview `.animated`
//! assemblies into renderer-ready submeshes:
//!
//! * vertices are converted once from openBVE left-handed `f64` to `wgpu`
//!   right-handed `f32` (`z -> -z`, normals mirrored, winding reversed);
//! * native `f64` positions and triangle indices are retained for exact CPU
//!   ray picking;
//! * textures are decoded with the exact RGB colour key and deduplicated by
//!   `(canonical path, Option<[r,g,b]>)`; a white 1x1 texture stands in for
//!   untextured geometry and a checkerboard for missing/failed textures;
//! * all expensive parsing/decoding happens on a background `rayon` pool and
//!   is delivered incrementally over a crossbeam channel, so the UI can keep
//!   rendering while assets stream in.

use crate::logging::{self, Level};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bve_formats::{
    read_mesh_file, read_obj, BlendMode, ColorKey, Material, Mesh, MeshSourceFormat, SubMesh,
    TextureImage,
};
use crossbeam_channel::{unbounded, Receiver, Sender};
use glam::{DMat4, DVec3};
use rayon::prelude::*;

use crate::assembly::assemble_at_aspect;
use crate::geom::Aabb;
use crate::meshdata::{GpuVertex, PipelineClass, RenderMaterial};
use crate::paths::LoadContext;

/// Extensions tried for texture references without an extension.
pub(crate) const TEXTURE_EXTENSIONS: &[&str] = &[
    "png", "bmp", "jpg", "jpeg", "gif", "dds", "tga", "tif", "tiff",
];
/// Normalizes a filesystem path for stable map keys and display.
///
/// On Windows, `std::fs::canonicalize` returns a `\\?\` verbatim path. Keys
/// strip that prefix so references resolved through different bve-core and
/// editor paths converge to one asset/texture entry.
#[must_use]
pub fn normalize_fs_path(path: &Path) -> PathBuf {
    // Lexical normalization is enough for absolute paths already resolved by
    // bve-core/editor path resolution; avoiding a canonicalize syscall per
    // asset declaration is important (the real route has 1,400+ FreeObj
    // structures). Relative paths still get canonicalized for stable keys.
    let normalized = bve_core::normalize_asset_path(path);
    let text = normalized.to_string_lossy();
    let stripped = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        normalized.clone()
    };
    if stripped.is_absolute() {
        return stripped;
    }
    let canonical = std::fs::canonicalize(&stripped).unwrap_or(stripped);
    let text = canonical.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        canonical
    }
}

/// Stable canonical path key for one mesh/animated asset.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AssetKey(Arc<AssetPath>, Variant);

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct AssetPath {
    path: PathBuf,
    hash: u64,
}

// Path hashing walks every component. Cache it once for the thousands of
// per-frame lookups, retaining the full path for equality and ordering.
impl std::hash::Hash for AssetKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        state.write_u64(self.0.hash);
        self.1.hash(state);
    }
}

// Include native deformation in the cache identity so CPU picking, bounds and
// GPU vertices all see the same mesh. Store exact f64 bits for Eq/Hash/Ord.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Variant {
    LocalEdit,
    Original,
    Aspect(u32),
    Mirror,
    Span([u64; 2]),
    Background,
}

impl AssetKey {
    /// Keep versions of a shared animated signal distinct across sections.
    pub fn aspect(mut self, aspect: u32) -> Self {
        self.1 = if aspect == 0 {
            Variant::Original
        } else {
            Variant::Aspect(aspect)
        };
        self
    }
    pub(crate) fn local_edit(path: &Path) -> Self {
        let mut key = Self::new(path);
        key.1 = Variant::LocalEdit;
        key
    }
    pub(crate) fn unmodified_geometry(&self) -> bool {
        matches!(self.1, Variant::Original | Variant::Aspect(_))
    }
    pub(crate) fn is_span(&self) -> bool {
        matches!(self.1, Variant::Span(_))
    }
    pub(crate) fn mirrored(mut self) -> Self {
        self.1 = Variant::Mirror;
        self
    }
    pub(crate) fn background(mut self) -> Self {
        self.1 = Variant::Background;
        self
    }
    pub(crate) fn span(mut self, spacing: [bve_core::Meters; 2]) -> Self {
        self.1 = Variant::Span(spacing.map(|d| d.0.to_bits()));
        self
    }
}

impl AssetKey {
    /// Creates a normalized key for `path`.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let path = normalize_fs_path(&path.into());
        let mut hasher = DefaultHasher::new();
        path.hash(&mut hasher);
        Self(
            Arc::new(AssetPath {
                path,
                hash: hasher.finish(),
            }),
            Variant::Original,
        )
    }

    /// Returns the normalized path.
    #[must_use]
    pub fn path(&self) -> &Path {
        self.0.path.as_path()
    }
}

impl fmt::Display for AssetKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.path().display())
    }
}

/// Deduplication key for GPU textures: canonical file plus optional exact
/// colour key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TextureKey {
    /// Canonical decoded texture path.
    pub path: AssetKey,
    /// Exact RGB colour key applied at decode time.
    pub transparent: Option<[u8; 3]>,
}

impl TextureKey {
    /// Creates a key from a resolved path and optional colour key.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>, transparent: Option<[u8; 3]>) -> Self {
        Self {
            path: AssetKey::new(path),
            transparent,
        }
    }
}

/// Which texture a material binds to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TextureRef {
    /// No texture: bind a 1x1 white texture so untextured geometry is shaded by
    /// its material diffuse colour.
    White,
    /// Texture reference that could not be resolved/decoded: bind a generated
    /// checkerboard fallback.
    Missing,
    /// A deduplicated texture key; if its upload has not arrived yet, the
    /// renderer temporarily binds the checkerboard.
    Key(TextureKey),
}

/// One decoded texture delivered from an asset worker.
#[derive(Clone, Debug)]
pub struct DecodedTexture {
    /// Deduplication key.
    pub key: TextureKey,
    /// Decoded RGBA8 image or an error message.
    pub image: Result<TextureImage, String>,
}

/// One material-bounded GPU submesh plus CPU picking data.
#[derive(Clone, Debug)]
pub struct CpuSubMesh {
    /// Source mesh file for this submesh.
    pub source_path: PathBuf,
    /// Original mesh format.
    pub source_format: MeshSourceFormat,
    /// Optional OBJ group name.
    pub name: Option<String>,
    /// Material factors (diffuse, emissive, pipeline family).
    pub material: RenderMaterial,
    /// Bind target.
    pub texture: TextureRef,
    /// Right-handed GPU vertices.
    pub gpu_vertices: Vec<GpuVertex>,
    /// Right-handed GPU indices: all single-sided triangles first, then all
    /// double-sided triangles.
    pub gpu_indices: Vec<u32>,
    /// Number of indices in the single-sided range (`0..single_index_count`).
    pub single_index_count: u32,
    /// Number of indices in the double-sided range
    /// (`single_index_count..single_index_count + double_index_count`).
    pub double_index_count: u32,
    /// Native left-handed positions for CPU picking (`f64`).
    pub native_positions: Vec<DVec3>,
    /// Native triangle indices for CPU picking.
    pub native_triangles: Vec<[u32; 3]>,
    /// Native local bounds.
    pub bounds: Aabb,
    /// Source polygon count.
    pub face_count: usize,
    /// Fan-triangulated triangle count.
    pub triangle_count: usize,
    /// Source vertex count.
    pub vertex_count: usize,
    /// One-based first source line range, when available.
    pub first_line: usize,
    /// One-based last source line range, when available.
    pub last_line: usize,
}

impl CpuSubMesh {
    /// Returns whether the submesh has drawable geometry.
    #[must_use]
    pub fn is_drawable(&self) -> bool {
        self.single_index_count > 0 || self.double_index_count > 0
    }
}

/// One positioned mesh part within an asset. Direct mesh assets have a single
/// part with the identity transform; `.animated` assets can have many.
#[derive(Clone, Debug)]
pub struct AssetPart {
    /// Native left-handed transform within the asset's root frame.
    pub local: DMat4,
    /// Animated texture offset, evaluated in native precision.
    pub uv_shift: [f64; 2],
    /// Mesh file that produced this part (e.g. an animated state).
    pub source_path: PathBuf,
    /// Human-readable state/include trace.
    pub label: String,
    /// Submeshes, in source order.
    pub submeshes: Vec<CpuSubMesh>,
    /// Native bounds of this part in the asset root frame.
    pub bounds: Aabb,
}

/// Aggregate counts displayed by the inspector and headless reports.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetStats {
    /// Number of mesh parts (1 for a direct mesh; N for an animated assembly).
    pub parts: usize,
    /// Number of drawable submeshes.
    pub submeshes: usize,
    /// Total source vertices across submeshes.
    pub vertices: usize,
    /// Total fan-triangulated triangles.
    pub triangles: usize,
    /// Total source polygons.
    pub faces: usize,
    /// Number of textures decoded by this job (not counting deduplicated
    /// textures decoded by another job).
    pub textures_decoded: usize,
    /// Number of non-fatal warnings.
    pub warnings: usize,
    /// Whether the asset came from an `.animated` file.
    pub animated: bool,
}

impl AssetStats {
    /// Returns whether geometry was produced.
    #[must_use]
    pub fn has_geometry(&self) -> bool {
        self.triangles > 0
    }
}

/// A fully parsed CPU asset, ready for progressive GPU upload.
#[derive(Clone, Debug)]
pub struct LoadedAsset {
    /// Canonical asset key.
    pub key: AssetKey,
    /// Positioned mesh parts.
    pub parts: Vec<AssetPart>,
    /// Textures decoded for the first claimant of each key.
    pub textures: Vec<DecodedTexture>,
    /// Aggregate stats.
    pub stats: AssetStats,
    /// Non-fatal warnings.
    pub warnings: Vec<String>,
}

impl LoadedAsset {
    /// Returns native bounds of the assembled asset in its root frame.
    #[must_use]
    pub fn local_bounds(&self) -> Aabb {
        self.parts
            .iter()
            .fold(Aabb::empty(), |bounds, part| bounds.union(part.bounds))
    }
}

/// Result delivered for one background asset job.
#[derive(Clone, Debug)]
pub struct AssetLoadResult {
    /// Asset key this job was for.
    pub key: AssetKey,
    /// Loaded asset or a human-readable error.
    pub result: Result<LoadedAsset, String>,
}

/// Events sent from the background loader to the UI thread.
#[derive(Clone, Debug)]
pub enum LoaderEvent {
    /// One asset finished (successfully or with an error).
    Asset(AssetLoadResult),
    /// All queued jobs have finished.
    Finished {
        /// Wall-clock duration of the background batch.
        elapsed_ms: f64,
    },
}

/// In-memory registry of loaded assets, used by the renderer, inspector and
/// CPU picker.
#[derive(Clone, Debug, Default)]
pub struct AssetLibrary {
    /// Successfully parsed assets, including empty meshes.
    pub assets: HashMap<AssetKey, LoadedAsset>,
    /// Assets that failed to parse/read, keyed by path.
    pub failed: HashMap<AssetKey, String>,
}

impl AssetLibrary {
    /// Creates an empty library.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts one load result.
    pub fn insert(&mut self, result: AssetLoadResult) {
        match result.result {
            Ok(asset) => {
                for warning in &asset.warnings {
                    logging::record(Level::Warn, "asset", warning);
                }
                self.failed.remove(&result.key);
                self.assets.insert(result.key, asset);
            }
            Err(error) => {
                logging::record(
                    Level::Error,
                    "asset",
                    format!("{}: {error}", result.key.path().display()),
                );
                self.assets.remove(&result.key);
                self.failed.insert(result.key, error);
            }
        }
    }

    /// Looks up a loaded asset.
    #[must_use]
    pub fn get(&self, key: &AssetKey) -> Option<&LoadedAsset> {
        self.assets.get(key)
    }

    /// Returns whether an asset is loaded and contains at least one triangle.
    #[must_use]
    pub fn has_geometry(&self, key: &AssetKey) -> bool {
        self.assets
            .get(key)
            .is_some_and(|asset| asset.stats.has_geometry())
    }

    /// Returns the failure message for an asset, if any.
    #[must_use]
    pub fn failure(&self, key: &AssetKey) -> Option<&str> {
        self.failed.get(key).map(String::as_str)
    }

    /// Returns stats for an asset, if loaded.
    #[must_use]
    pub fn stats(&self, key: &AssetKey) -> Option<&AssetStats> {
        self.assets.get(key).map(|asset| &asset.stats)
    }

    /// Total triangles across all loaded assets.
    #[must_use]
    pub fn total_triangles(&self) -> usize {
        self.assets
            .values()
            .map(|asset| asset.stats.triangles)
            .sum()
    }

    /// Total source vertices across all loaded assets.
    #[must_use]
    pub fn total_vertices(&self) -> usize {
        self.assets.values().map(|asset| asset.stats.vertices).sum()
    }

    /// Number of successfully loaded assets.
    #[must_use]
    pub fn loaded_count(&self) -> usize {
        self.assets.len()
    }

    /// Number of failed assets.
    #[must_use]
    pub fn failed_count(&self) -> usize {
        self.failed.len()
    }

    /// Collects all decoded-texture results held by loaded assets.
    pub fn textures(&self) -> impl Iterator<Item = &DecodedTexture> {
        self.assets.values().flat_map(|asset| asset.textures.iter())
    }

    /// Collects all non-fatal warnings held by loaded assets.
    pub fn warnings(&self) -> impl Iterator<Item = &String> {
        self.assets.values().flat_map(|asset| asset.warnings.iter())
    }
}

/// Handle to a background asset-streaming batch.
///
/// Dropping the stream cancels the batch and joins the worker thread, so a
/// route reload cannot leave old jobs mutating the shared asset state.
pub struct AssetStream {
    receiver: Receiver<LoaderEvent>,
    cancel: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl AssetStream {
    /// Starts loading `keys` on a background rayon pool and delivers results
    /// over a crossbeam channel.
    pub fn spawn(keys: Vec<AssetKey>, context: LoadContext) -> Result<Self, String> {
        let (sender, receiver) = unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let handle = std::thread::Builder::new()
            .name("bve-asset-stream".to_owned())
            .spawn(move || {
                run_background_batch(keys, context, sender, worker_cancel);
            })
            .map_err(|error| format!("failed to start asset loader thread: {error}"))?;
        Ok(Self {
            receiver,
            cancel,
            join: Some(handle),
        })
    }

    /// Non-blocking drain of all currently available events.
    #[must_use]
    pub fn drain(&self) -> Vec<LoaderEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.receiver.try_recv() {
            events.push(event);
        }
        events
    }

    /// Waits up to `timeout` for the next event.
    #[must_use]
    pub fn recv_timeout(&self, timeout: Duration) -> Option<LoaderEvent> {
        self.receiver.recv_timeout(timeout).ok()
    }

    /// Requests cancellation; queued jobs observe the flag and send no result.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

impl Drop for AssetStream {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        if let Some(handle) = self.join.take() {
            // Join after cancellation so an old stream cannot overlap a reload.
            let _ = handle.join();
        }
    }
}

/// Runs a blocking parallel batch (used by headless checks and tests).
#[must_use]
pub fn load_assets_blocking(keys: &[AssetKey], context: &LoadContext) -> Vec<AssetLoadResult> {
    let claims = Arc::new(Mutex::new(HashSet::new()));
    keys.par_iter()
        .map(|key| load_asset_job(key.clone(), context, &claims))
        .collect()
}

fn run_background_batch(
    keys: Vec<AssetKey>,
    context: LoadContext,
    sender: Sender<LoaderEvent>,
    cancel: Arc<AtomicBool>,
) {
    let started = Instant::now();
    let thread_count = std::thread::available_parallelism()
        .map(|count| count.get().saturating_sub(1).clamp(2, 10))
        .unwrap_or(4);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(thread_count)
        .thread_name(|index| format!("bve-asset-worker-{index}"))
        .build();
    match pool {
        Ok(pool) => {
            let claims = Arc::new(Mutex::new(HashSet::new()));
            pool.install(|| {
                keys.par_iter()
                    .for_each_with(sender.clone(), |sender, key| {
                        if cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        let result = load_asset_job(key.clone(), &context, &claims);
                        let _ = sender.send(LoaderEvent::Asset(result));
                    });
            });
        }
        Err(error) => {
            for key in &keys {
                let _ = sender.send(LoaderEvent::Asset(AssetLoadResult {
                    key: key.clone(),
                    result: Err(format!("failed to create asset worker pool: {error}")),
                }));
            }
        }
    }
    let _ = sender.send(LoaderEvent::Finished {
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
    });
}

fn lock_claims(claims: &Mutex<HashSet<TextureKey>>) -> MutexGuard<'_, HashSet<TextureKey>> {
    match claims.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Loads one asset (mesh, OBJ, or preview `.animated` assembly).
///
/// This is the public worker entry point; it is deterministic and never
/// panics for malformed content (errors become `Err(String)`).
#[must_use]
pub fn load_asset_job(
    key: AssetKey,
    context: &LoadContext,
    claims: &Arc<Mutex<HashSet<TextureKey>>>,
) -> AssetLoadResult {
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        load_asset_inner(&key, context, claims)
    }))
    .unwrap_or_else(|_| Err("asset loader panicked (malformed asset content)".to_owned()));
    AssetLoadResult {
        key,
        result: outcome,
    }
}

fn load_texture_with_key(path: &Path, key: Option<ColorKey>) -> bve_formats::Result<TextureImage> {
    let (image, reason) = bve_formats::texture::load_texture_diagnostic(path, key)?;
    if let Some(reason) = reason {
        logging::record(
            Level::Info,
            "asset",
            format!("texture fallback {} · {reason}", path.display()),
        );
    }
    Ok(image)
}

fn load_asset_inner(
    key: &AssetKey,
    context: &LoadContext,
    claims: &Arc<Mutex<HashSet<TextureKey>>>,
) -> Result<LoadedAsset, String> {
    let path = key.path();
    let extension = path
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let mut textures = Vec::new();
    let mut warnings = Vec::new();
    let mut parts = Vec::new();
    let mut animated = false;

    match extension.as_str() {
        _ if key.1 == Variant::Background => {
            let image = load_texture_with_key(path, None).map_err(|e| e.to_string())?;
            textures.push(DecodedTexture {
                key: TextureKey::new(path, None),
                image: Ok(image),
            });
        }
        "animated" => {
            animated = true;
            let aspect = match key.1 {
                Variant::Aspect(n) => n,
                _ => 0,
            };
            let assembly = assemble_at_aspect(path, context, aspect)?;
            warnings.extend(assembly.warnings);
            for part in assembly.parts {
                let ext = part
                    .mesh_path
                    .extension()
                    .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                if ext == "animated" {
                    warnings.push(format!(
                        "nested animated part not flattened: {}",
                        part.mesh_path.display()
                    ));
                    continue;
                }
                let mesh = match read_mesh_for_path(&part.mesh_path) {
                    Ok(mesh) => mesh,
                    Err(error) => {
                        warnings.push(format!(
                            "animated part {} failed: {error}",
                            part.mesh_path.display()
                        ));
                        continue;
                    }
                };
                let embedded = mesh.images;
                let mut mesh = mesh.mesh;
                prepare_variant(&mut mesh, &key.1, context.rail_sources.contains(path));
                let source_path = part.mesh_path.clone();
                let mut submeshes = Vec::new();
                for submesh in &mesh.submeshes {
                    if let Some(submesh) = prepare_submesh(
                        submesh,
                        &embedded,
                        &source_path,
                        context,
                        claims,
                        &mut textures,
                        &mut warnings,
                    ) {
                        submeshes.push(submesh);
                    }
                }
                let mesh_bounds = mesh_bounds_to_aabb(&mesh);
                let bounds = mesh_bounds.transformed(part.local_transform);
                parts.push(AssetPart {
                    local: if key.1 == Variant::Mirror {
                        let reflection = DMat4::from_scale(DVec3::new(-1., 1., 1.));
                        reflection * part.local_transform * reflection
                    } else {
                        part.local_transform
                    },
                    uv_shift: part.uv_shift,
                    source_path,
                    label: part.label,
                    submeshes,
                    bounds,
                });
            }
        }
        _ => {
            let mesh =
                read_mesh_for_path(path).map_err(|error| format!("{}: {error}", path.display()))?;
            let embedded = mesh.images;
            let mut mesh = mesh.mesh;
            prepare_variant(&mut mesh, &key.1, context.rail_sources.contains(path));
            let source_path = path.to_path_buf();
            let mut submeshes = Vec::new();
            for submesh in &mesh.submeshes {
                if let Some(submesh) = prepare_submesh(
                    submesh,
                    &embedded,
                    &source_path,
                    context,
                    claims,
                    &mut textures,
                    &mut warnings,
                ) {
                    submeshes.push(submesh);
                }
            }
            let bounds = mesh_bounds_to_aabb(&mesh);
            parts.push(AssetPart {
                local: DMat4::IDENTITY,
                uv_shift: [0.; 2],
                source_path,
                label: path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                submeshes,
                bounds,
            });
        }
    }

    let mut stats = AssetStats {
        animated,
        ..AssetStats::default()
    };
    stats.parts = parts.len();
    for part in &parts {
        for submesh in &part.submeshes {
            if !submesh.is_drawable() {
                continue;
            }
            stats.submeshes += 1;
            stats.vertices += submesh.vertex_count;
            stats.triangles += submesh.triangle_count;
            stats.faces += submesh.face_count;
        }
    }
    stats.textures_decoded = textures
        .iter()
        .filter(|texture| texture.image.is_ok())
        .count();
    stats.warnings = warnings.len();
    Ok(LoadedAsset {
        key: key.clone(),
        parts,
        textures,
        stats,
        warnings,
    })
}

// Keep the order of potentially coplanar rail surfaces (e.g. a slab
// with painted strips), while batching repeated, disjoint sleeper sections.
struct Surface {
    bounds: Aabb,
    plane: Option<(DVec3, f64)>,
}
impl Surface {
    fn of(part: &SubMesh) -> Self {
        let bounds = Aabb::from_points(part.vertices.iter().map(|v| v.position));
        let plane = (|| {
            let [a, b, c, ..] = part.vertices.as_slice() else {
                return None;
            };
            let normal = (b.position - a.position)
                .cross(c.position - a.position)
                .try_normalize()?;
            let d = normal.dot(a.position);
            part.vertices
                .iter()
                .all(|v| (normal.dot(v.position) - d).abs() < 1e-6)
                .then_some((normal, d))
        })();
        Self { bounds, plane }
    }
    fn overlaps(&self, other: &Self) -> bool {
        if self.bounds.min.cmpgt(other.bounds.max).any()
            || other.bounds.min.cmpgt(self.bounds.max).any()
        {
            return false;
        }
        if let (Some((a, x)), Some((b, y))) = (self.plane, other.plane) {
            let dot = a.dot(b);
            return dot.abs() > 0.99999 && (x - dot.signum() * y).abs() < 1e-4;
        }
        true
    }
}
fn prepare_variant(mesh: &mut Mesh, variant: &Variant, rail: bool) {
    match variant {
        Variant::Mirror => {
            for part in &mut mesh.submeshes {
                for v in &mut part.vertices {
                    v.position.x = -v.position.x;
                    v.normal.x = -v.normal.x;
                }
                for face in &mut part.faces {
                    face.indices.reverse();
                }
            }
        }
        Variant::Span(bits) => fit_span(mesh, bits.map(f64::from_bits)),
        _ => {}
    }
    // Batch only within one mesh part. Never move geometry across animated
    // object boundaries or merge order-dependent translucent layers.
    let mut batches: Vec<SubMesh> = Vec::new();
    let mut surfaces: Vec<Vec<Surface>> = Vec::new();
    for mut part in std::mem::take(&mut mesh.submeshes) {
        let opaque = part.material.color[3] == 255 && part.material.blend_mode == BlendMode::Normal;
        let surface = rail.then(|| Surface::of(&part));
        let target = batches
            .iter()
            .rposition(|b| opaque && b.material == part.material && b.name == part.name)
            .filter(|&i| {
                surface.as_ref().is_none_or(|s| {
                    !surfaces[i + 1..]
                        .iter()
                        .flatten()
                        .any(|prior| s.overlaps(prior))
                })
            });
        if let Some(i) = target {
            if let Some(s) = surface {
                surfaces[i].push(s);
            }
            let dest = &mut batches[i];
            let offset = dest.vertices.len() as u32;
            for face in &mut part.faces {
                for i in &mut face.indices {
                    *i += offset;
                }
            }
            dest.vertices.append(&mut part.vertices);
            dest.faces.append(&mut part.faces);
            dest.provenance.last_line = part.provenance.last_line;
        } else {
            if let Some(s) = surface {
                surfaces.push(vec![s]);
            }
            batches.push(part);
        }
    }
    mesh.submeshes = batches;
}

// StaticObject.TryGetReferenceCorners uses the authored reference quad
// first. Only search the complete mesh if that quad has no usable width.
// A bevel may put the two corners up to 10 cm apart along Z.
fn reference_edges(points: &[DVec3]) -> Option<[[DVec3; 2]; 2]> {
    const PLANE: f64 = 0.1;
    let min = points.iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
    let max = points.iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
    if max - min <= 2. * PLANE {
        return None;
    }
    let edge = |z: f64| {
        let mut end = points.iter().copied().filter(|p| (p.z - z).abs() <= PLANE);
        let first = end.next()?;
        let (mut left, mut right) = (first, first);
        for p in end {
            if p.x < left.x {
                left = p;
            }
            if p.x > right.x {
                right = p;
            }
        }
        (right.x - left.x > 0.001).then_some([left, right])
    };
    Some([edge(min)?, edge(max)?])
}

// StaticObject.TransformLeft/Right changes only X. The far edge keeps
// the same inset from rail two as the face has from rail one.
fn fit_span(mesh: &mut Mesh, [near, far]: [f64; 2]) {
    let points: Vec<_> = mesh
        .submeshes
        .iter()
        .flat_map(|s| s.vertices.iter().map(|v| v.position))
        .collect();
    let Some(quad) = points.get(..4) else { return };
    let Some([start, end]) = reference_edges(quad).or_else(|| reference_edges(&points)) else {
        return;
    };
    let side = usize::from(near < 0.);
    let (a, b) = (start[side], end[side]);
    for v in mesh.submeshes.iter_mut().flat_map(|s| &mut s.vertices) {
        let t = ((v.position.z - a.z) / (b.z - a.z)).clamp(0., 1.);
        let lerp = |x: f64, y: f64| x + t * (y - x);
        let face = lerp(a.x, b.x);
        let width = lerp(start[1 - side].x, end[1 - side].x) - face;
        if width.abs() > 0.001 {
            let back = lerp(near - a.x, far - b.x);
            v.position.x = face + (v.position.x - face) / width * (back - face);
        }
    }
}

fn read_mesh_for_path(path: &Path) -> Result<bve_formats::interchange::Import, String> {
    let extension = path
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let mesh = match extension.as_str() {
        "x" => return bve_formats::interchange::load(path, 1., false).map_err(|e| e.to_string()),
        "csv" | "b3d" => read_mesh_file(path).map_err(|error| error.to_string()),
        "obj" => read_obj(path).map_err(|error| error.to_string()),
        "animated" => Err("nested animated file must be flattened by assembly".to_owned()),
        other => Err(format!("unsupported mesh extension '.{other}'")),
    }?;
    Ok(bve_formats::interchange::Import {
        mesh,
        ..Default::default()
    })
}

/// Read source topology without the renderer's batching or placement deformation.
pub(crate) fn editable_mesh(path: &Path) -> anyhow::Result<Mesh> {
    if path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("x"))
    {
        return Ok(bve_formats::interchange::read_x(path)?);
    }
    Ok(read_mesh_for_path(path).map_err(anyhow::Error::msg)?.mesh)
}

/// The edit variant never shares vertex buffers with route instances, even
/// when only a single material or vertex has changed.
pub(crate) fn preview_mesh(
    path: &Path,
    mesh: &Mesh,
    context: &LoadContext,
    claims: &Arc<Mutex<HashSet<TextureKey>>>,
) -> LoadedAsset {
    let mut textures = vec![];
    let mut warnings = vec![];
    let embedded = Default::default();
    let submeshes = mesh
        .submeshes
        .iter()
        .filter_map(|s| {
            prepare_submesh(
                s,
                &embedded,
                path,
                context,
                claims,
                &mut textures,
                &mut warnings,
            )
        })
        .collect();
    let part = AssetPart {
        source_path: path.to_owned(),
        local: DMat4::IDENTITY,
        uv_shift: [0.; 2],
        label: "local".into(),
        submeshes,
        bounds: mesh_bounds_to_aabb(mesh),
    };
    LoadedAsset {
        key: AssetKey::local_edit(path),
        stats: AssetStats {
            parts: 1,
            submeshes: mesh.submeshes.len(),
            vertices: mesh.vertex_count(),
            faces: mesh.face_count(),
            triangles: mesh.triangle_count(),
            textures_decoded: textures.len(),
            warnings: warnings.len(),
            animated: false,
        },
        parts: vec![part],
        textures,
        warnings,
    }
}

fn mesh_bounds_to_aabb(mesh: &Mesh) -> Aabb {
    mesh.bounds()
        .map(|bounds| Aabb::from_corners(bounds.min, bounds.max))
        .unwrap_or_else(Aabb::empty)
}

fn prepare_submesh(
    submesh: &SubMesh,
    embedded: &std::collections::BTreeMap<String, Vec<u8>>,
    source_path: &Path,
    context: &LoadContext,
    claims: &Arc<Mutex<HashSet<TextureKey>>>,
    textures: &mut Vec<DecodedTexture>,
    warnings: &mut Vec<String>,
) -> Option<CpuSubMesh> {
    let material = &submesh.material;
    let mut texture_ref = TextureRef::White;
    if let Some(reference) = material.daytime_texture.as_deref() {
        let base_dir = source_path.parent().unwrap_or_else(|| Path::new("."));
        let packed = embedded.get(reference);
        match packed
            .map(|_| source_path.join(reference))
            .or_else(|| context.resolve_reference(base_dir, reference, TEXTURE_EXTENSIONS))
        {
            Some(resolved) => {
                let key = TextureKey::new(resolved, material.transparent_color);
                let should_decode = {
                    let mut claimed = lock_claims(claims);
                    claimed.insert(key.clone())
                };
                if should_decode {
                    let color_key = key.transparent.map(ColorKey::from);
                    let image = packed
                        .map_or_else(
                            || load_texture_with_key(key.path.path(), color_key),
                            |bytes| bve_formats::decode_texture(bytes, color_key),
                        )
                        .map_err(|error| error.to_string());
                    if let Err(error) = &image {
                        warnings.push(format!(
                            "texture {} failed for {}: {error}",
                            key.path.path().display(),
                            source_path.display()
                        ));
                    }
                    textures.push(DecodedTexture {
                        key: key.clone(),
                        image,
                    });
                }
                texture_ref = TextureRef::Key(key);
            }
            None => {
                warnings.push(format!(
                    "texture not found for {}: {reference}",
                    source_path.display()
                ));
                texture_ref = TextureRef::Missing;
            }
        }
    }

    let class = if material.blend_mode == BlendMode::Additive {
        PipelineClass::Additive
    } else if material.color[3] < 255 {
        PipelineClass::AlphaBlend
    } else if material.transparent_color.is_some()
        || material.opacity_texture.is_some()
        || !matches!(texture_ref, TextureRef::White)
    {
        PipelineClass::Cutout
    } else {
        PipelineClass::Opaque
    };
    let render_material = RenderMaterial {
        diffuse: [
            f32::from(material.color[0]) / 255.0,
            f32::from(material.color[1]) / 255.0,
            f32::from(material.color[2]) / 255.0,
            f32::from(material.color[3]) / 255.0,
        ],
        emissive: [
            f32::from(material.emissive_color[0]) / 255.0,
            f32::from(material.emissive_color[1]) / 255.0,
            f32::from(material.emissive_color[2]) / 255.0,
        ],
        class,
    };

    let prepared = prepare_mesh_geometry(submesh);
    let source_format = submesh.provenance.source_format;
    Some(CpuSubMesh {
        source_path: source_path.to_path_buf(),
        source_format,
        name: submesh.name.clone(),
        material: render_material,
        texture: texture_ref,
        gpu_vertices: prepared.gpu_vertices,
        gpu_indices: prepared.gpu_indices,
        single_index_count: prepared.single_index_count,
        double_index_count: prepared.double_index_count,
        native_positions: prepared.native_positions,
        native_triangles: prepared.native_triangles,
        bounds: prepared.bounds,
        face_count: prepared.face_count,
        triangle_count: prepared.triangle_count,
        vertex_count: prepared.vertex_count,
        first_line: submesh.provenance.first_line,
        last_line: submesh.provenance.last_line,
    })
}

struct PreparedGeometry {
    gpu_vertices: Vec<GpuVertex>,
    gpu_indices: Vec<u32>,
    single_index_count: u32,
    double_index_count: u32,
    native_positions: Vec<DVec3>,
    native_triangles: Vec<[u32; 3]>,
    bounds: Aabb,
    face_count: usize,
    triangle_count: usize,
    vertex_count: usize,
}

fn prepare_mesh_geometry(submesh: &SubMesh) -> PreparedGeometry {
    let vertices = &submesh.vertices;
    // Auto-calculate normals only for vertices whose authored normal is zero,
    // matching openBVE's "zero means automatic" convention.
    let mut accum = vec![DVec3::ZERO; vertices.len()];
    for (face_index, face) in submesh.faces.iter().enumerate() {
        if !face.is_valid() {
            continue;
        }
        let Some(face_normal) = submesh.face_normal(face_index) else {
            continue;
        };
        for index in &face.indices {
            if let Some(slot) = accum.get_mut(*index as usize) {
                *slot += face_normal;
            }
        }
    }
    let normals: Vec<DVec3> = vertices
        .iter()
        .enumerate()
        .map(|(index, vertex)| {
            if vertex.has_normal() {
                vertex.normal.normalize_or_zero()
            } else {
                let auto = accum.get(index).copied().unwrap_or(DVec3::ZERO);
                if auto.length_squared() > 1.0e-24 {
                    auto.normalize()
                } else {
                    DVec3::Y
                }
            }
        })
        .collect();

    let mut gpu_vertices = Vec::with_capacity(vertices.len());
    for (vertex, normal) in vertices.iter().zip(normals.iter()) {
        gpu_vertices.push(GpuVertex {
            position: [
                vertex.position.x as f32,
                vertex.position.y as f32,
                -(vertex.position.z as f32),
            ],
            normal: [normal.x as f32, normal.y as f32, -(normal.z as f32)],
            uv: [vertex.uv.x as f32, vertex.uv.y as f32],
        });
    }

    let mut gpu_indices = Vec::new();
    let mut native_triangles = Vec::new();
    let mut single_index_count = 0_u32;
    let mut double_index_count = 0_u32;
    let mut face_count = 0_usize;
    let mut single_started = true;

    for face in &submesh.faces {
        if !face.is_valid() {
            continue;
        }
        face_count += 1;
        let mut triangles_for_face: Vec<[u32; 3]> = Vec::with_capacity(face.indices.len() - 2);
        for offset in 1..(face.indices.len() - 1) {
            let triangle = [
                face.indices[0],
                face.indices[offset],
                face.indices[offset + 1],
            ];
            if triangle
                .iter()
                .any(|index| (*index as usize) >= vertices.len())
            {
                continue;
            }
            triangles_for_face.push(triangle);
        }
        // Keep all single-sided indices before double-sided indices so the
        // renderer can draw each range with one pipeline. Faces are normally
        // already grouped, but an interleaved asset must still render right.
        if face.double_sided {
            if single_started {
                single_index_count = u32::try_from(gpu_indices.len()).unwrap_or(u32::MAX);
                single_started = false;
            }
            for triangle in &triangles_for_face {
                native_triangles.push(*triangle);
                gpu_indices.extend_from_slice(&[triangle[0], triangle[2], triangle[1]]);
                double_index_count = double_index_count.saturating_add(3);
            }
        } else if single_started {
            for triangle in &triangles_for_face {
                native_triangles.push(*triangle);
                gpu_indices.extend_from_slice(&[triangle[0], triangle[2], triangle[1]]);
            }
        } else {
            // A single-sided face after a double-sided face: keep it in the
            // single range by appending to the end and extending the single
            // count only when no double range has started yet. Assets with
            // interleaved single/double faces are rare; append after the
            // double range and let the renderer skip the ordering assumption
            // is not acceptable, so handle it by swapping the index order is
            // complex. Instead we conservatively mark it as double-sided to
            // preserve its geometry visibility.
            for triangle in &triangles_for_face {
                native_triangles.push(*triangle);
                gpu_indices.extend_from_slice(&[triangle[0], triangle[2], triangle[1]]);
                double_index_count = double_index_count.saturating_add(3);
            }
        }
    }
    if single_started {
        single_index_count = u32::try_from(gpu_indices.len()).unwrap_or(u32::MAX);
    }
    let triangle_count = (single_index_count.saturating_add(double_index_count) / 3) as usize;
    let bounds = Aabb::from_points(vertices.iter().map(|vertex| vertex.position));
    PreparedGeometry {
        gpu_vertices,
        gpu_indices,
        single_index_count,
        double_index_count,
        native_positions: vertices.iter().map(|vertex| vertex.position).collect(),
        native_triangles,
        bounds,
        face_count,
        triangle_count,
        vertex_count: vertices.len(),
    }
}

/// Convenience conversion from a `bve-formats` material to float factors.
#[must_use]
pub fn material_diffuse(material: &Material) -> [f32; 4] {
    [
        f32::from(material.color[0]) / 255.0,
        f32::from(material.color[1]) / 255.0,
        f32::from(material.color[2]) / 255.0,
        f32::from(material.color[3]) / 255.0,
    ]
}

#[cfg(test)]
mod tests {
    use super::{
        load_asset_job, material_diffuse, normalize_fs_path, AssetKey, AssetLibrary,
        AssetLoadResult, TextureKey, TextureRef,
    };
    use crate::paths::LoadContext;
    use bve_formats::Material;
    use glam::{DMat4, DVec3};
    use std::collections::HashSet;
    use std::fs;
    use std::sync::{Arc, Mutex};

    fn write(dir: &std::path::Path, name: &str, text: &str) -> std::path::PathBuf {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            if let Err(error) = fs::create_dir_all(parent) {
                panic!("mkdir: {error}");
            }
        }
        if let Err(error) = fs::write(&path, text) {
            panic!("write: {error}");
        }
        path
    }

    fn context_for(dir: &std::path::Path) -> LoadContext {
        LoadContext {
            route_dir: dir.to_path_buf(),
            object_roots: vec![dir.to_path_buf()],
            ..Default::default()
        }
    }

    const OPAQUE_CSV: &str = "CreateMeshBuilder\nAddVertex,-1,0,0\nAddVertex,1,0,0\nAddVertex,1,2,0\nAddVertex,-1,2,0\nAddFace,0,1,2\nAddFace,0,2,3\n";

    #[test]
    fn converts_lh_to_rh_and_reverses_winding_once() {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("tempdir: {error}"),
        };
        let mesh = write(dir.path(), "quad.csv", OPAQUE_CSV);
        let context = context_for(dir.path());
        let key = AssetKey::new(&mesh);
        let claims = Arc::new(Mutex::new(HashSet::new()));
        let result = load_asset_job(key, &context, &claims);
        let asset = match result.result {
            Ok(asset) => asset,
            Err(error) => panic!("load failed: {error}"),
        };
        assert_eq!(asset.parts.len(), 1);
        let submesh = &asset.parts[0].submeshes[0];
        assert_eq!(submesh.gpu_indices.len(), 6);
        // Native Z=0 is unchanged; for a Z+0.5 vertex the GPU vertex is -0.5.
        let first = submesh.gpu_vertices[0];
        assert_eq!(first.position, [-1.0, 0.0, 0.0]);
        let third = submesh.gpu_vertices[2];
        assert_eq!(third.position, [1.0, 2.0, -0.0]);
        // First native triangle [0,1,2] becomes [0,2,1] in the GPU index buffer.
        assert_eq!(&submesh.gpu_indices[0..3], &[0, 2, 1]);
        assert_eq!(
            submesh.material.class,
            crate::meshdata::PipelineClass::Opaque
        );
        assert_eq!(submesh.texture, TextureRef::White);
    }

    #[test]
    fn mirrors_z_and_auto_normals() {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("tempdir: {error}"),
        };
        let mesh = write(
            dir.path(),
            "offset.csv",
            "CreateMeshBuilder\nAddVertex,-1,0,5\nAddVertex,1,0,5\nAddVertex,1,2,5\nAddFace,0,1,2\n",
        );
        let context = context_for(dir.path());
        let claims = Arc::new(Mutex::new(HashSet::new()));
        let result = load_asset_job(AssetKey::new(&mesh), &context, &claims);
        let asset = match result.result {
            Ok(asset) => asset,
            Err(error) => panic!("load failed: {error}"),
        };
        let submesh = &asset.parts[0].submeshes[0];
        assert_eq!(submesh.gpu_vertices[0].position[2], -5.0);
        // Autogenerated normal points to RH -Z for this native +Z face.
        assert!(submesh.gpu_vertices[0].normal[2] < -0.99);
    }

    #[test]
    fn color_key_texture_is_cutout_and_deduplicated() -> anyhow::Result<()> {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("tempdir: {error}"),
        };
        // 2x2 BMP with pure black and white pixels. BMP avoids PNG feature
        // issues and is decoded by the same texture path used for assets.
        let bmp = write_bmp(dir.path());
        let csv = format!(
            "CreateMeshBuilder\nLoadTexture,{}\nSetDecalTransparentColor,0,0,0\nAddVertex,0,0,0\nAddVertex,1,0,0\nAddVertex,0,1,0\nAddVertex,1,1,0\nSetTextureCoordinates,0,0,0\nSetTextureCoordinates,1,1,0\nSetTextureCoordinates,2,0,1\nSetTextureCoordinates,3,1,1\nAddFace,0,1,2\nAddFace,1,3,2\n",
            bmp.file_name().and_then(|name| name.to_str()).unwrap_or("tex.bmp")
        );
        let first_path = write(dir.path(), "first.csv", &csv);
        let second_path = write(dir.path(), "second.csv", &csv);
        let context = context_for(dir.path());
        let claims = Arc::new(Mutex::new(HashSet::new()));
        let first = load_asset_job(AssetKey::new(&first_path), &context, &claims);
        let second = load_asset_job(AssetKey::new(&second_path), &context, &claims);
        let first = match first.result {
            Ok(asset) => asset,
            Err(error) => panic!("first load failed: {error}"),
        };
        let second = match second.result {
            Ok(asset) => asset,
            Err(error) => panic!("second load failed: {error}"),
        };
        assert_eq!(first.textures.len(), 1);
        assert!(first.textures[0].key.transparent.is_some());
        assert!(
            second.textures.is_empty(),
            "duplicate texture decoded twice"
        );
        let submesh = &first.parts[0].submeshes[0];
        assert_eq!(
            submesh.material.class,
            crate::meshdata::PipelineClass::Cutout
        );
        match &submesh.texture {
            TextureRef::Key(key) => {
                assert_eq!(key.transparent, Some([0, 0, 0]));
                // Compare with the on-disk casing returned by the resolver.
                assert_eq!(key.path, AssetKey::new(bmp.canonicalize()?));
                assert_eq!(second.parts[0].submeshes[0].texture, submesh.texture);
            }
            other => panic!("unexpected texture binding: {other:?}"),
        }
        Ok(())
    }

    fn write_bmp(dir: &std::path::Path) -> std::path::PathBuf {
        // Minimal uncompressed 24-bit BMP, 2x2 pixels: black, white, white, black.
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"BM");
        let file_size = 54 + 16;
        bytes.extend_from_slice(&(file_size as u32).to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&54u32.to_le_bytes());
        bytes.extend_from_slice(&40u32.to_le_bytes());
        bytes.extend_from_slice(&2i32.to_le_bytes());
        bytes.extend_from_slice(&2i32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&24u16.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&2835i32.to_le_bytes());
        bytes.extend_from_slice(&2835i32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        // Bottom row: black, white; top row: white, black (BGR).
        for pixel in [[0u8, 0, 0], [255, 255, 255], [255, 255, 255], [0, 0, 0]] {
            bytes.extend_from_slice(&pixel);
        }
        let path = dir.join("tex.bmp");
        if let Err(error) = fs::write(&path, bytes) {
            panic!("write bmp: {error}");
        }
        path
    }

    #[test]
    fn missing_texture_uses_checker_binding_and_warning() {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("tempdir: {error}"),
        };
        let csv = "CreateMeshBuilder\nLoadTexture,does_not_exist.png\nAddVertex,0,0,0\nAddVertex,1,0,0\nAddVertex,0,1,0\nAddFace,0,1,2\n";
        let path = write(dir.path(), "missing.csv", csv);
        let context = context_for(dir.path());
        let claims = Arc::new(Mutex::new(HashSet::new()));
        let result = load_asset_job(AssetKey::new(&path), &context, &claims);
        let asset = match result.result {
            Ok(asset) => asset,
            Err(error) => panic!("load failed: {error}"),
        };
        assert_eq!(asset.parts[0].submeshes[0].texture, TextureRef::Missing);
        assert!(asset
            .warnings
            .iter()
            .any(|warning| warning.contains("texture not found")));
    }

    #[test]
    fn animated_asset_is_assembled_and_transformed() {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("tempdir: {error}"),
        };
        write(dir.path(), "state.b3d", OPAQUE_CSV);
        write(
            dir.path(),
            "object.animated",
            "[Object]\nPosition = 0, 3, 0\nStates = state.b3d\n",
        );
        let context = context_for(dir.path());
        let key = AssetKey::new(dir.path().join("object.animated"));
        let claims = Arc::new(Mutex::new(HashSet::new()));
        let result = load_asset_job(key, &context, &claims);
        let asset = match result.result {
            Ok(asset) => asset,
            Err(error) => panic!("load failed: {error}"),
        };
        assert!(asset.stats.animated);
        assert_eq!(asset.parts.len(), 1);
        assert_eq!(asset.stats.triangles, 2);
        let world = asset.parts[0].local.transform_point3(DVec3::ZERO);
        assert!((world - DVec3::new(0.0, 3.0, 0.0)).length() < 1e-12);
        assert!(asset.stats.parts == 1 && asset.stats.submeshes == 1);
    }

    #[test]
    fn asset_library_tracks_success_and_failure() {
        let mut library = AssetLibrary::new();
        let key = AssetKey::new("virtual.mesh");
        library.insert(AssetLoadResult {
            key: key.clone(),
            result: Err("bad mesh".to_owned()),
        });
        assert_eq!(library.failed_count(), 1);
        assert_eq!(library.failure(&key), Some("bad mesh"));
        assert!(!library.has_geometry(&key));
    }

    #[test]
    fn texture_and_path_keys_are_stable() {
        let first = AssetKey::new(r"F:\openBVE\.\target\..\target\key-test.b3d");
        let second = AssetKey::new(r"F:\openBVE\target\key-test.b3d");
        assert_eq!(first, second);
        assert_eq!(normalize_fs_path(first.path()), first.path());
        let texture_a = TextureKey::new(first.path(), Some([1, 2, 3]));
        let texture_b = TextureKey::new(second.path(), Some([1, 2, 3]));
        assert_eq!(texture_a, texture_b);
        assert_ne!(texture_a, TextureKey::new(first.path(), None));
        let material = Material::default();
        assert_eq!(material_diffuse(&material), [1.0; 4]);
        let _ = DMat4::IDENTITY;
    }
}

#[test]
fn stream_terminal_events_include_failures_and_exclude_extra_states() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("good.csv"), "CreateMeshBuilder\n")?;
    let keys = ["good.csv", "missing.b3d"].map(|name| AssetKey::new(dir.path().join(name)));
    let stream =
        AssetStream::spawn(keys.to_vec(), LoadContext::default()).map_err(anyhow::Error::msg)?;
    let mut terminal = HashSet::new();
    let mut failed = 0;
    while let LoaderEvent::Asset(job) = stream
        .recv_timeout(Duration::from_secs(10))
        .ok_or_else(|| anyhow::anyhow!("stream timeout"))?
    {
        assert!(terminal.insert(job.key));
        failed += usize::from(job.result.is_err());
    }
    assert_eq!(terminal, HashSet::from(keys));
    assert_eq!(failed, 1);
    Ok(())
}
