//! 3D Studio uses a Z-up frame. Polysmelt applies that basis change and
//! master scale before the common static importer converts to native LH.
use super::{error, Result};
use polysmelt::assets::{Assets, Folder};
use std::path::{Path, PathBuf};

struct StudioPack {
    local: Folder,
    textures: Option<Folder>,
}

impl Assets for StudioPack {
    fn find(&self, reference: &str, dir: &Path) -> Option<PathBuf> {
        // OMSI often keeps Model and Texture next to one another. Search only
        // the local tree and that sibling, not the whole scenery library.
        self.local.find(reference, dir).or_else(|| {
            let folder = self.textures.as_ref()?;
            folder.find(reference, &folder.root)
        })
    }
}

pub(super) fn read(path: &Path) -> Result<polysmelt::document::Document> {
    let full = std::path::absolute(path).map_err(|e| error(path, e))?;
    let bytes = std::fs::read(&full).map_err(|e| error(path, e))?;
    // The general reader recovers partial meshes from cut-off chunks. Never
    // silently convert a partial file into a seemingly complete static object.
    let [lo, hi, a, b, c, d, ..] = bytes.as_slice() else {
        return Err(error(path, "truncated 3DS header"));
    };
    if !matches!(u16::from_le_bytes([*lo, *hi]), 0x4d4d | 0xc23d) {
        return Err(error(
            path,
            if bytes.starts_with(b"Z3DM") {
                "Z3DM content is not a 3D Studio mesh"
            } else {
                "invalid 3DS signature"
            },
        ));
    }
    let size = u32::from_le_bytes([*a, *b, *c, *d]) as usize;
    if size < 6 || size > bytes.len() {
        return Err(error(
            path,
            format!(
                "invalid or truncated 3DS root chunk ({size} bytes declared, {} available)",
                bytes.len()
            ),
        ));
    }
    let dir = full.parent().unwrap_or(Path::new("."));
    let textures = dir
        .parent()
        .and_then(|p| bve_core::resolve_case_insensitive_path(&p.join("Texture")))
        .filter(|p| p != dir && p.is_dir())
        .map(Folder::new);
    let pack = StudioPack {
        local: Folder::new(dir),
        textures,
    };
    polysmelt::Loader::new()
        .read_with(bytes, &full.to_string_lossy(), &pack)
        .map_err(|e| error(path, e))
}

#[cfg(test)]
mod tests {
    use super::super::load;
    use glam::{DVec2, DVec3};
    use std::{error::Error, fs};

    fn chunk(tag: u16, data: &[u8]) -> Vec<u8> {
        let mut out = tag.to_le_bytes().to_vec();
        out.extend((6 + data.len() as u32).to_le_bytes());
        out.extend(data);
        out
    }
    fn triangle(textured: bool) -> Vec<u8> {
        let mut material = chunk(0xa000, b"Stone\0");
        material.extend(chunk(0xa020, &chunk(0x11, &[200, 100, 50])));
        material.extend(chunk(0xa081, &[]));
        if textured {
            material.extend(chunk(0xa200, &chunk(0xa300, b"FACE.PNG\0")));
        }
        let mut vertices = 3u16.to_le_bytes().to_vec();
        vertices.extend(
            [0f32, 0., 1., 1., 0., 1., 0., 2., 1.]
                .into_iter()
                .flat_map(f32::to_le_bytes),
        );
        let mut coords = 3u16.to_le_bytes().to_vec();
        coords.extend(
            [0f32, 0., 1., 0., 0., 1.]
                .into_iter()
                .flat_map(f32::to_le_bytes),
        );
        let mut faces = [1u16, 0, 1, 2, 7]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        faces.extend(chunk(0x4130, b"Stone\0\x01\0\0\0"));
        let mut mesh = chunk(0x4110, &vertices);
        mesh.extend(chunk(0x4120, &faces));
        mesh.extend(chunk(0x4140, &coords));
        let mut object = b"Floor\0".to_vec();
        object.extend(chunk(0x4100, &mesh));
        let mut editor = chunk(0x0100, &2f32.to_le_bytes());
        editor.extend(chunk(0xafff, &material));
        editor.extend(chunk(0x4000, &object));
        chunk(0x4d4d, &chunk(0x3d3d, &editor))
    }

    #[test]
    fn static_mesh_material_and_sibling_texture() -> Result<(), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let model = dir.path().join("Model");
        let texture = dir.path().join("texture");
        fs::create_dir(&model)?;
        fs::create_dir(&texture)?;
        let path = model.join("Floor.3DS");
        fs::write(&path, triangle(false))?;
        let asset = load(&path, 0.5, false)?;
        assert_eq!(asset.mesh.triangle_count(), 1);
        let s = &asset.mesh.submeshes[0];
        assert_eq!(s.name.as_deref(), Some("Stone"));
        assert_eq!(s.material.color, [200, 100, 50, 255]);
        assert!(s.faces[0].double_sided);
        assert!(s.face_normal(0).is_some_and(|n| n.dot(DVec3::Y) > 0.999));
        assert!(s
            .vertices
            .iter()
            .any(|v| v.position.distance(DVec3::new(0., 1., 2.)) < 1e-5
                && v.uv.distance(DVec2::ZERO) < 1e-5));
        image::RgbaImage::new(2, 2).save(texture.join("face.png"))?;
        fs::write(&path, triangle(true))?;
        let flipped = load(&path, 1., true)?;
        let s = &flipped.mesh.submeshes[0];
        assert!(s
            .vertices
            .iter()
            .any(|v| v.position.distance(DVec3::new(0., 2., -4.)) < 1e-5));
        assert!(s.face_normal(0).is_some_and(|n| n.dot(DVec3::Y) > 0.999));
        let file = s.material.daytime_texture.as_deref().ok_or("texture")?;
        assert!(flipped.images.contains_key(file));
        Ok(())
    }

    #[test]
    fn truncated_or_misnamed_mesh_is_rejected() -> Result<(), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("model.3ds");
        let bytes = triangle(false);
        for bad in [&bytes[..2], &bytes[..bytes.len() - 1], b"Z3DM\x01\x37\0\0"] {
            fs::write(&path, bad)?;
            assert!(load(&path, 1., false).is_err());
        }
        Ok(())
    }
}
