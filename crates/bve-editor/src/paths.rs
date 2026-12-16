//! Case-insensitive and extension-tolerant asset/texture/include resolution
//! for the editor's background loader.
//!
//! `bve-core` already resolves route-declared `Structure.*`, `Signal` and
//! background tables. This module handles references *inside* assets:
//! textures relative to a mesh file, `.animated` `States`/`[Include]` files,
//! and optional fallback extensions for legacy content.

use std::path::{Path, PathBuf};

use bve_core::{resolve_case_insensitive_path, RouteDocument};

/// Roots used to resolve asset-internal references.
#[derive(Clone, Debug, Default)]
pub struct LoadContext {
    /// Directory containing the root route file.
    pub route_dir: PathBuf,
    /// Discovered `Railway/Object` roots, in resolution order.
    pub object_roots: Vec<PathBuf>,
    /// Rail sources preserve builder order even when shared with other tables.
    pub rail_sources: std::collections::HashSet<PathBuf>,
}

impl LoadContext {
    /// Builds the context from a loaded route document.
    #[must_use]
    pub fn from_document(document: &RouteDocument) -> Self {
        let route_path = document
            .file(document.root_id())
            .map(|file| file.path().to_path_buf())
            .unwrap_or_default();
        let route_dir = route_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        Self {
            route_dir,
            rail_sources: document
                .index()
                .assets
                .entries()
                .iter()
                .filter(|e| e.kind == bve_core::AssetKind::Structure(bve_core::StructureKind::Rail))
                .map(|e| crate::asset::normalize_fs_path(&e.resolved_path))
                .collect(),
            object_roots: document.asset_roots().object_roots().to_vec(),
        }
    }

    /// Resolves `reference` against `base_dir` first, then the object roots and
    /// the route directory. Tries `fallback_extensions` (with or without a
    /// leading dot) when the exact file is not found.
    #[must_use]
    pub fn resolve_reference(
        &self,
        base_dir: &Path,
        reference: &str,
        fallback_extensions: &[&str],
    ) -> Option<PathBuf> {
        let trimmed =
            reference.trim_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ';'));
        if trimmed.is_empty() {
            return None;
        }
        let normalized = trimmed.replace('\\', "/");
        // BVE's legacy "..." component ascends two directories.
        let normalized = normalized
            .split('/')
            .map(|part| {
                if part.len() > 2 && part.bytes().all(|b| b == b'.') {
                    vec![".."; part.len() - 1].join("/")
                } else {
                    part.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("/");
        let requested = Path::new(&normalized);
        let mut candidates = Vec::new();
        if requested.is_absolute() {
            candidates.push(requested.to_path_buf());
        } else {
            candidates.push(base_dir.join(requested));
            for root in &self.object_roots {
                candidates.push(root.join(requested));
            }
            if !self.route_dir.as_os_str().is_empty() {
                candidates.push(self.route_dir.join(requested));
            }
        }

        let relative = Path::new(normalized.trim_start_matches('/'));
        if relative != requested {
            candidates.push(base_dir.join(relative));
        }
        // Prefer authored locations. Search common sibling texture folders
        // only within the pack, never a different route's train or scenery.
        let texture_dirs = ["Textures", "Texture", "Tex"];
        candidates.extend(texture_dirs.map(|name| base_dir.join(name).join(relative)));
        for dir in base_dir.ancestors().skip(1).take(3) {
            if dir.file_name().is_none_or(|n| {
                n.eq_ignore_ascii_case("Object") || n.eq_ignore_ascii_case("Railway")
            }) {
                break;
            }
            candidates.push(dir.join(relative));
            candidates.extend(texture_dirs.map(|name| dir.join(name).join(relative)));
        }
        for candidate in &candidates {
            if let Some(found) = find_exact(candidate) {
                return Some(found);
            }
        }
        if fallback_extensions.is_empty() {
            return None;
        }
        let has_extension = requested.extension().is_some_and(|ext| !ext.is_empty());
        for candidate in &candidates {
            if has_extension {
                // Replace the extension only when the authored one is absent
                // from disk and a fallback is requested (some legacy content
                // omits or mistypes `.b3d`/`.csv`).
                for extension in fallback_extensions {
                    let ext = extension.trim_start_matches('.');
                    let with_ext = candidate.with_extension(ext);
                    if let Some(found) = find_exact(&with_ext) {
                        return Some(found);
                    }
                }
            } else {
                for extension in fallback_extensions {
                    let ext = extension.trim_start_matches('.');
                    let mut with_ext = candidate.clone().into_os_string();
                    with_ext.push(".");
                    with_ext.push(ext);
                    let candidate = PathBuf::from(with_ext);
                    if let Some(found) = find_exact(&candidate) {
                        return Some(found);
                    }
                }
            }
        }
        None
    }
}

/// Checks the exact path first (fast on Windows), then falls back to the
/// case-insensitive component walk.
fn find_exact(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        return Some(std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()));
    }
    resolve_case_insensitive_path(path).filter(|resolved| resolved.is_file())
}

#[cfg(test)]
mod tests {
    use super::LoadContext;
    use std::fs;
    use std::path::Path;

    fn temp_dir() -> tempfile::TempDir {
        match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("tempdir: {error}"),
        }
    }

    #[test]
    fn resolves_relative_texture_case_insensitively() {
        let root = temp_dir();
        let obj = root.path().join("Object");
        let mesh_dir = obj.join("Route").join("Mesh");
        let tex_dir = obj.join("Route").join("Tex");
        if let Err(error) =
            fs::create_dir_all(&mesh_dir).and_then(|()| fs::create_dir_all(&tex_dir))
        {
            panic!("mkdir: {error}");
        }
        if let Err(error) = fs::write(tex_dir.join("Tree.PNG"), b"not-an-image") {
            panic!("write: {error}");
        }
        let context = LoadContext {
            route_dir: root.path().join("Route"),
            object_roots: vec![obj],
            ..Default::default()
        };
        let resolved = context.resolve_reference(&mesh_dir, r"..\Tex\tree.png", &["png", "bmp"]);
        let expected = fs::canonicalize(tex_dir.join("Tree.PNG")).ok();
        assert!(resolved.is_some());
        assert_eq!(resolved, expected);
    }

    #[test]
    fn quoted_texture_in_sibling_folder() -> std::io::Result<()> {
        let root = temp_dir();
        let pack = root.path().join("Object/Station");
        fs::create_dir_all(pack.join("Models"))?;
        fs::create_dir_all(pack.join("Textures"))?;
        let image = pack.join("Textures/Pillar.TGA");
        fs::write(&image, [])?;
        let ctx = LoadContext::default();
        let found =
            ctx.resolve_reference(&pack.join("Models"), "  \"Pillar.png\" ; ", &["bmp", "tga"]);
        assert_eq!(
            found.as_deref().map(|p| p.canonicalize()).transpose()?,
            Some(image.canonicalize()?)
        );
        Ok(())
    }

    #[test]
    fn resolves_extensionless_include_from_object_root() {
        let root = temp_dir();
        let obj = root.path().join("Object");
        let config = obj.join("Config");
        if let Err(error) = fs::create_dir_all(&config) {
            panic!("mkdir: {error}");
        }
        if let Err(error) = fs::write(config.join("Track.B3D"), b"data") {
            panic!("write: {error}");
        }
        let context = LoadContext {
            route_dir: root.path().join("Route"),
            object_roots: vec![obj.clone()],
            ..Default::default()
        };
        let resolved = context.resolve_reference(
            &root.path().join("Route"),
            "Config/track",
            &["b3d", "csv", "animated"],
        );
        assert_eq!(
            resolved,
            fs::canonicalize(obj.join("Config").join("Track.B3D")).ok()
        );
    }

    #[test]
    fn empty_reference_is_unresolved() {
        let context = LoadContext::default();
        assert!(context
            .resolve_reference(Path::new("."), "   ", &["b3d"])
            .is_none());
    }
}
