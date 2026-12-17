//! Flatten static scene instances to native LH metres. Packed images stay in memory until export.
use crate::{Face, FormatError, Mesh, Result, SubMesh, Vertex};
use glam::{DMat4, DVec2, DVec3};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

mod studio3ds;

/// Ready-to-preview object and self-contained texture payloads.
#[derive(Default, Clone)]
pub struct Import {
    /// Native geometry.
    pub mesh: Mesh,
    /// OMSI origin_from_mesh frame in the source file, separate from vertex positions.
    pub pivot: Option<DMat4>,
    /// Local texture names and encoded images.
    pub images: BTreeMap<String, Vec<u8>>,
}
fn error(path: &Path, msg: impl ToString) -> FormatError {
    FormatError::Parse {
        path: path.into(),
        line: 1,
        message: msg.to_string(),
    }
}
fn byte(x: f32) -> u8 {
    (x.clamp(0., 1.) * 255.).round() as u8
}
fn rgb(x: f32) -> u8 {
    byte(if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1. / 2.4) - 0.055
    })
}
fn ext(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
struct DirectXPack(polysmelt::assets::Folder, bool);
impl polysmelt::assets::Assets for DirectXPack {
    fn find(&self, reference: &str, dir: &Path) -> Option<std::path::PathBuf> {
        let name = crate::text::trim_reference(reference).replace('\\', "/");
        // An editor must keep even unresolved filenames. The linked loader
        // collects the names without reading their image bytes.
        if self.1 {
            return Some(dir.join(name));
        }
        self.0
            .find(name.trim_start_matches('/'), dir)
            .or_else(|| dir.parent().and_then(|parent| self.0.find(&name, parent)))
    }
}

/// Import with an optional extra reflection (e.g. LH OBJ) and user unit multiplier.
pub fn load(path: &Path, scale: f64, flip: bool) -> Result<Import> {
    load_model(path, scale, flip, false)
}

/// Read a DirectX object for editing, keeping its original texture references
/// instead of inventing the names used in a self-contained export pack.
pub fn read_x(path: &Path) -> Result<Mesh> {
    if ext(path) != "x" {
        return Err(error(path, "expected a DirectX .x model"));
    }
    Ok(load_model(path, 1., false, true)?.mesh)
}

fn load_model(path: &Path, scale: f64, flip: bool, linked: bool) -> Result<Import> {
    if !scale.is_finite() || scale <= 0. {
        return Err(error(path, "invalid scale"));
    }
    let mut out = Import::default();
    let format = ext(path);
    match format.as_str() {
        "csv" | "b3d" => out.mesh = crate::read_mesh_file(path)?,
        "o3d" => {
            (out.mesh, out.pivot) =
                o3d(&fs::read(path).map_err(|e| error(path, e))?).map_err(|e| error(path, e))?
        }
        _ => {
            let source = if format == "3ds" {
                Ok(studio3ds::read(path)?)
            } else if format == "x" {
                let dir = path.parent().unwrap_or(Path::new("."));
                let pack = DirectXPack(polysmelt::assets::Folder::new(dir), linked);
                let mut keep = polysmelt::document::Keep::default();
                keep.image_bytes = !linked;
                let loader = polysmelt::Loader::new().keep(keep);
                let bytes = fs::read(path).map_err(|e| error(path, e))?;
                if bytes
                    .strip_prefix(&[0xef, 0xbb, 0xbf])
                    .unwrap_or(&bytes)
                    .get(8..12)
                    == Some(b"txt ")
                {
                    let text = crate::read_text_file(path, None)?;
                    loader.read_with(text.text.into_bytes(), &path.to_string_lossy(), &pack)
                } else {
                    loader.open_with(path, &pack)
                }
            } else {
                polysmelt::open(path)
            };
            let mut source = source.map_err(|e| error(path, e))?;
            let mut originals = Vec::new();
            if linked {
                // Flatten visits materials in draw order and discards links
                // to deferred images. Carry their slots through by name.
                let images: Vec<_> = source
                    .images()
                    .map(|i| i.reference().map(str::to_owned))
                    .collect();
                let textures: Vec<_> = source
                    .json()
                    .get("textures")
                    .and_then(|t| t.as_array())
                    .into_iter()
                    .flatten()
                    .map(|t| {
                        t["source"]
                            .as_u64()
                            .and_then(|i| images.get(i as usize))
                            .cloned()
                            .flatten()
                    })
                    .collect();
                if let Some(materials) = source
                    .json_mut()
                    .get_mut("materials")
                    .and_then(|m| m.as_array_mut())
                {
                    for (i, mat) in materials.iter_mut().enumerate() {
                        let texture = mat["pbrMetallicRoughness"]["baseColorTexture"]["index"]
                            .as_u64()
                            .and_then(|v| textures.get(v as usize))
                            .cloned()
                            .flatten();
                        originals.push((mat["name"].as_str().map(str::to_owned), texture));
                        mat["name"] = i.to_string().into();
                    }
                }
            }
            let data = source
                .flatten(polysmelt::document::Pose::Rest)
                .map_err(|e| error(path, e))?
                .ok_or_else(|| error(path, "no static geometry"))?;
            for p in data.prims {
                if p.indices.is_empty() {
                    continue;
                }
                let mut s = SubMesh::new(None);
                if let Some(m) = data.materials.get(p.material) {
                    s.name = Some(m.name.clone());
                    let [r, g, b, a] = m.color;
                    s.material.color = [rgb(r), rgb(g), rgb(b), byte(a)];
                    s.material.emissive_color = m.emissive.map(rgb);
                    if linked {
                        if let Some((name, texture)) =
                            m.name.parse::<usize>().ok().and_then(|i| originals.get(i))
                        {
                            s.name.clone_from(name);
                            s.material.daytime_texture.clone_from(texture);
                        }
                    } else if let Some(i) = m.color_image {
                        if let Some(img) = data.images.get(i) {
                            let name = format!(
                                "image-{i}.{}",
                                if img.mime == "image/jpeg" {
                                    "jpg"
                                } else {
                                    "png"
                                }
                            );
                            out.images
                                .entry(name.clone())
                                .or_insert_with(|| img.bytes.to_vec());
                            s.material.daytime_texture = Some(name);
                        }
                    }
                }
                let mirror = DVec3::new(1., 1., -1.);
                for (i, v) in p.positions.iter().enumerate() {
                    s.vertices.push(Vertex {
                        position: mirror * glam::Vec3::from(*v).as_dvec3(),
                        normal: mirror
                            * glam::Vec3::from(p.normals.get(i).copied().unwrap_or_default())
                                .as_dvec3(),
                        light_uv: None,
                        uv: glam::Vec2::from(p.uvs.get(i).copied().unwrap_or_default()).as_dvec2(),
                    });
                }
                for t in p.indices.chunks_exact(3) {
                    let mut face = Face::triangle([t[0], t[2], t[1]]);
                    face.double_sided = data
                        .materials
                        .get(p.material)
                        .is_some_and(|m| m.double_sided);
                    s.faces.push(face);
                }
                out.mesh.submeshes.push(s);
            }
        }
    }
    if format == "o3d" {
        pack_omsi_textures(path, &mut out)?;
    }
    for s in &mut out.mesh.submeshes {
        for v in &mut s.vertices {
            v.position *= scale;
            if flip {
                v.position.z *= -1.;
                v.normal.z *= -1.;
            }
        }
        if flip {
            for f in &mut s.faces {
                f.indices.reverse()
            }
        }
        // Never retry an unresolved OMSI reference outside its approved roots.
        if format == "o3d" || linked {
            continue;
        }
        if let Some(name) = &mut s.material.daytime_texture {
            if !out.images.contains_key(name) {
                let file = path
                    .parent()
                    .unwrap_or(Path::new("."))
                    .join(name.replace('\\', "/"));
                if let Ok(bytes) = fs::read(&file) {
                    *name = format!("texture-{}.{}", out.images.len(), ext(&file));
                    out.images.insert(name.clone(), bytes);
                }
            }
        }
    }
    if out.mesh.triangle_count() == 0 {
        return Err(error(path, "no triangles / 沒有三角面"));
    }
    out.mesh.validate().map_err(|e| error(path, e))?;
    Ok(out)
}

// OMSI exporters may write a path from the authoring machine. Only look
// under this model's directory and its sibling Texture folder. An absolute
// or escaping reference can still be matched safely by its leaf name.
fn omsi_reference(name: &str) -> Option<PathBuf> {
    let name = name.trim().replace('\\', "/");
    let safe = |s: &str| {
        !s.is_empty()
            && !s.ends_with([' ', '.'])
            && !s.chars().any(char::is_control)
            && !s.contains([':', '"', '<', '>', '|', '?', '*', ',', ';', '；'])
    };
    if name.split('/').all(safe) {
        return Some(PathBuf::from(name));
    }
    let leaf = name.rsplit('/').next()?;
    safe(leaf).then(|| PathBuf::from(leaf))
}

// Do not walk every ancestor of the pack on Windows when a local
// bitmap is absent. The platform resolves filename casing itself.
fn omsi_canonical(path: &Path) -> Option<PathBuf> {
    let found = path.canonicalize().ok();
    #[cfg(not(windows))]
    let found = found.or_else(|| {
        bve_core::resolve_case_insensitive_path(path)?
            .canonicalize()
            .ok()
    });
    found
}

fn omsi_file(roots: &[PathBuf], reference: &Path) -> Option<PathBuf> {
    // An absent bitmap is commonly shipped as a DDS instead. Check every
    // exact candidate before trying the alternate extension.
    let suffix = ext(reference);
    if !matches!(
        suffix.as_str(),
        "bmp" | "dds" | "png" | "jpeg" | "jpg" | "tga" | "gif"
    ) {
        return None;
    }
    let dds = (suffix == "bmp").then(|| reference.with_extension("dds"));
    for relative in std::iter::once(reference).chain(dds.as_deref()) {
        let leaf = Path::new(relative.file_name()?);
        for name in std::iter::once(relative).chain((relative != leaf).then_some(leaf)) {
            for root in roots {
                let candidate = root.join(name);
                let resolved = omsi_canonical(&candidate);
                if let Some(file) = resolved.filter(|p| p.starts_with(root) && p.is_file()) {
                    return Some(file);
                }
            }
        }
    }
    None
}

fn omsi_image(file: &Path) -> Option<(String, Vec<u8>)> {
    let bytes = fs::read(file).ok()?;
    let format = image::guess_format(&bytes).ok();
    // A model can name a BMP whose actual contents are DDS. Convert the
    // top mip to portable RGBA PNG, including the alpha from BC1 cutouts.
    if format == Some(image::ImageFormat::Dds) {
        use image::ImageEncoder;
        let image = crate::decode_texture(&bytes, None).ok()?;
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                &image.rgba,
                image.width,
                image.height,
                image::ExtendedColorType::Rgba8,
            )
            .ok()?;
        return Some(("png".into(), png));
    }
    let suffix = match format {
        Some(image::ImageFormat::Png) => "png",
        Some(image::ImageFormat::Bmp) => "bmp",
        Some(image::ImageFormat::Gif) => "gif",
        Some(image::ImageFormat::Jpeg) => "jpg",
        None if ext(file) == "tga" && crate::decode_texture(&bytes, None).is_ok() => "tga",
        _ => return None,
    };
    Some((suffix.to_owned(), bytes))
}

fn pack_omsi_textures(path: &Path, out: &mut Import) -> Result<()> {
    let file = path.canonicalize().map_err(|e| error(path, e))?;
    let dir = file
        .parent()
        .ok_or_else(|| error(path, "missing model directory"))?;
    let mut roots = vec![dir.to_owned()];
    for parent in std::iter::once(dir).chain(dir.parent()) {
        if let Some(texture) = omsi_canonical(&parent.join("Texture"))
            .filter(|p| p.parent() == Some(parent) && p.is_dir() && p != dir)
        {
            roots.push(texture);
        }
    }
    let mut reserved = BTreeSet::new();
    for (i, s) in out.mesh.submeshes.iter_mut().enumerate() {
        if let Some(name) = &mut s.material.daytime_texture {
            *name = omsi_reference(name).map_or_else(
                || format!("missing-{i}.png"),
                |p| p.to_string_lossy().into_owned(),
            );
            reserved.insert(name.to_lowercase());
        }
    }
    let mut packed = BTreeMap::<PathBuf, String>::new();
    let mut id = 0;
    for s in &mut out.mesh.submeshes {
        let Some(name) = &mut s.material.daytime_texture else {
            continue;
        };
        let Some(file) = omsi_file(&roots, Path::new(name)) else {
            continue;
        };
        if let Some(previous) = packed.get(&file) {
            name.clone_from(previous);
            continue;
        }
        let Some((suffix, bytes)) = omsi_image(&file) else {
            continue;
        };
        let key = if let Some((key, _)) = out.images.iter().find(|(_, data)| **data == bytes) {
            key.clone()
        } else {
            let key = loop {
                let key = format!("texture-{id}.{suffix}");
                id += 1;
                if !reserved.contains(&key) {
                    break key;
                }
            };
            out.images.insert(key.clone(), bytes);
            key
        };
        name.clone_from(&key);
        packed.insert(file, key);
    }
    Ok(())
}

/// Write a flattened object to CSV, B3D or DirectX text.
pub fn export(path: &Path, mesh: &Mesh) -> Result<()> {
    if ext(path) != "x" {
        mesh.validate().map_err(|e| error(path, e))?;
        return crate::write_mesh_file(path, mesh);
    }
    fs::write(path, serialize_x(mesh)?).map_err(|e| error(path, e))
}

/// Serialize validated static geometry in DirectX text format without writing.
pub fn serialize_x(mesh: &Mesh) -> Result<String> {
    mesh.validate().map_err(FormatError::invalid_data)?;
    let mut text = String::from("xof 0303txt 0032\n");
    for (i, s) in mesh.submeshes.iter().enumerate() {
        let n = s.vertices.len();
        let faces = s
            .faces
            .iter()
            .map(|f| {
                format!(
                    "{};{};",
                    f.indices.len(),
                    f.indices
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                )
            })
            .collect::<Vec<_>>();
        let face_data = format!("{};\n{};", faces.len(), faces.join(",\n"));
        let values =
            |f: fn(&Vertex) -> String| s.vertices.iter().map(f).collect::<Vec<_>>().join(",\n");
        let xyz = |v: DVec3| format!("{};{};{};", v.x, v.y, v.z);
        let pos = s
            .vertices
            .iter()
            .map(|v| xyz(v.position))
            .collect::<Vec<_>>()
            .join(",\n");
        let normals = s
            .vertices
            .iter()
            .map(|v| xyz(v.normal))
            .collect::<Vec<_>>()
            .join(",\n");
        let uv = values(|v| format!("{};{};", v.uv.x, v.uv.y));
        let [r, g, b, a] = s.material.color.map(|c| c as f64 / 255.);
        let [er, eg, eb] = s.material.emissive_color.map(|c| c as f64 / 255.);
        let tex = s
            .material
            .daytime_texture
            .as_ref()
            .map(|t| {
                format!(
                    "TextureFilename {{ \"{}\"; }}",
                    t.replace('\\', "/").replace('"', "")
                )
            })
            .unwrap_or_default();
        text+=&format!("Mesh M{i} {{ {n};\n{pos};\n{face_data}\nMeshNormals {{ {n};\n{normals};\n{face_data} }}\nMeshTextureCoords {{ {n};\n{uv}; }}\nMeshMaterialList {{1;{};{};; Material {{ {r};{g};{b};{a};;1;0;0;0;;{er};{eg};{eb};;{tex} }} }}\n}}\n",faces.len(),vec!["0";faces.len()].join(","));
    }
    Ok(text)
}
struct Stream<'a>(Cursor<&'a [u8]>);
impl Stream<'_> {
    fn take<const N: usize>(&mut self) -> std::io::Result<[u8; N]> {
        let mut b = [0; N];
        self.0.read_exact(&mut b)?;
        Ok(b)
    }
    fn index(&mut self, big: bool) -> std::io::Result<u32> {
        Ok(if big {
            u32::from_le_bytes(self.take()?)
        } else {
            u16::from_le_bytes(self.take()?).into()
        })
    }
    fn float(&mut self) -> std::io::Result<f64> {
        Ok(f32::from_le_bytes(self.take()?) as f64)
    }
    fn vec(&mut self) -> std::io::Result<DVec3> {
        Ok(DVec3::new(self.float()?, self.float()?, self.float()?))
    }
}
fn o3d(bytes: &[u8]) -> std::io::Result<(Mesh, Option<DMat4>)> {
    use std::io::Error;
    let mut r = Stream(Cursor::new(bytes));
    let [a, b, v] = r.take()?;
    if [a, b] != [0x84, 0x19] || !matches!(v, 1..=5 | 7) {
        return Err(Error::other("unsupported O3D version / 不支援的 O3D 版本"));
    }
    let wide = v >= 3;
    let flags = if wide { r.take::<1>()?[0] } else { 0 };
    // Starting at v4 only an explicit all-ones key denotes a plain mesh.
    // Reject all keyed files before reading any geometry, including key 0.
    if v >= 4 && r.take::<4>()? != [0xff; 4] {
        return Err(Error::other("encrypted O3D / 已加密的 O3D"));
    }
    if flags & !3 != 0 {
        return Err(Error::other("unsupported O3D flags / 不支援的 O3D 旗標"));
    }
    let big = flags & 1 != 0;
    let mut vertices = Vec::new();
    let mut groups = BTreeMap::new();
    let mut mats = Vec::new();
    let mut pivot = None;
    while r.0.position() < bytes.len() as u64 {
        match r.take::<1>()?[0] {
            0x17 => {
                for _ in 0..r.index(wide)? {
                    vertices.push(Vertex {
                        position: r.vec()?,
                        normal: r.vec()?,
                        light_uv: None,
                        uv: DVec2::new(r.float()?, r.float()?),
                    })
                }
            }
            0x49 => {
                for _ in 0..r.index(wide)? {
                    let f = Face::triangle([r.index(big)?, r.index(big)?, r.index(big)?]);
                    groups
                        .entry(r.index(false)? as usize)
                        .or_insert_with(Vec::new)
                        .push(f);
                }
            }
            0x26 => {
                for _ in 0..r.index(false)? {
                    let mut vals = [0f32; 11];
                    for x in &mut vals {
                        *x = r.float()? as f32
                    }
                    let mut name = vec![0; r.take::<1>()?[0] as usize];
                    r.0.read_exact(&mut name)?;
                    // Texture names have a byte count but no encoding tag.
                    // Modern exporters write UTF-8, German OMSI tools CP1252.
                    let texture = std::str::from_utf8(&name)
                        .map(str::to_owned)
                        .unwrap_or_else(|_| {
                            encoding_rs::WINDOWS_1252
                                .decode_without_bom_handling(&name)
                                .0
                                .into_owned()
                        });
                    let texture = texture.trim_end_matches('\0').trim();
                    mats.push(crate::Material {
                        color: [vals[0], vals[1], vals[2], vals[3]].map(byte),
                        emissive_color: [vals[7], vals[8], vals[9]].map(byte),
                        daytime_texture: (!texture.is_empty()).then(|| texture.to_owned()),
                        ..Default::default()
                    });
                }
            }
            0x79 => {
                let mut a = [0.; 16];
                for x in &mut a {
                    *x = r.float()?
                }
                pivot = Some(DMat4::from_cols_array(&a));
            }
            0x54 => break,
            _ => return Err(Error::other("invalid O3D chunk / O3D 資料區段無效")),
        }
    }
    // O3D already stores X right, Y up, Z forward in parent space.
    // Applying the optional pivot would translate the model a second time.
    let mut out = Mesh::new();
    for (i, faces) in groups {
        let mut s = SubMesh::new(None);
        let mut map = BTreeMap::new();
        s.faces = faces;
        for f in &mut s.faces {
            for idx in &mut f.indices {
                let v = vertices
                    .get(*idx as usize)
                    .ok_or(Error::other("invalid vertex"))?;
                *idx = *map.entry(*idx).or_insert_with(|| {
                    s.vertices.push(*v);
                    s.vertices.len() as u32 - 1
                });
            }
        }
        s.material = mats.get(i).cloned().unwrap_or_default();
        out.submeshes.push(s);
    }
    Ok((out, pivot))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn textured_o3d(names: &[&[u8]]) -> Vec<u8> {
        let mut bytes = vec![0x84, 0x19, 2, 0x17, 3, 0];
        for pos in [[0f32, 0., 0.], [1., 0., 0.], [0., 1., 0.]] {
            for n in pos.into_iter().chain([0., 0., 1., 0.25, 0.5]) {
                bytes.extend(n.to_le_bytes());
            }
        }
        bytes.push(0x49);
        bytes.extend((names.len() as u16).to_le_bytes());
        for i in 0..names.len() {
            for n in [0u16, 1, 2, i as u16] {
                bytes.extend(n.to_le_bytes());
            }
        }
        bytes.push(0x26);
        bytes.extend((names.len() as u16).to_le_bytes());
        for (i, name) in names.iter().enumerate() {
            let alpha = if i == 0 { 0. } else { 0.5 };
            for n in [0.1f32, 0.2, 0.3, alpha, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 55.] {
                bytes.extend(n.to_le_bytes());
            }
            bytes.push(name.len() as u8);
            bytes.extend(*name);
        }
        bytes
    }
    #[test]
    fn omsi_export_keeps_materials_and_deduplicates_relative_images(
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().join("Model");
        let tex = temp.path().join("teXTure");
        fs::create_dir(&dir)?;
        fs::create_dir(&tex)?;
        let model = dir.join("test.O3D");
        fs::write(
            &model,
            textured_o3d(&[
                b"sIgN.BMP",
                b"sign.bmp",
                b"..\\Texture\\m\xe4hdrescher.png",
                b"absent.bmp",
                b"texture-0.png",
            ]),
        )?;
        let png = tex.join("mähdrescher.png");
        image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255])).save(&png)?;
        fs::copy(&png, tex.join("Sign.bmp"))?;
        let asset = load(&model, 1., false)?;
        assert_eq!(asset.images.len(), 1);
        let key = "texture-1.png";
        assert_eq!(asset.images.get(key), Some(&fs::read(png)?));
        let meshes = &asset.mesh.submeshes;
        assert_eq!(meshes.len(), 5);
        assert_eq!(meshes[0].material.color, [26, 51, 77, 0]);
        assert_eq!(meshes[1].material.color, [26, 51, 77, 128]);
        assert_eq!(meshes[1].material.emissive_color, [179, 204, 230]);
        assert_eq!(meshes[0].vertices[0].uv, DVec2::new(0.25, 0.5));
        assert!(meshes[..3]
            .iter()
            .all(|s| s.material.daytime_texture.as_deref() == Some(key)));
        assert_eq!(
            meshes[3].material.daytime_texture.as_deref(),
            Some("absent.bmp")
        );
        assert_eq!(
            meshes[4].material.daytime_texture.as_deref(),
            Some("texture-0.png")
        );
        for suffix in ["csv", "b3d"] {
            let output = temp.path().join(format!("mesh.{suffix}"));
            export(&output, &asset.mesh)?;
            let roundtrip = crate::read_mesh_file(&output)?;
            assert_eq!(roundtrip.triangle_count(), 5);
            for (a, b) in meshes.iter().zip(&roundtrip.submeshes) {
                assert_eq!(a.material, b.material);
            }
        }
        Ok(())
    }

    #[test]
    fn omsi_dds_substitute_preserves_alpha_and_exact_bmp_has_priority(
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let model = temp.path().join("Model");
        let texture = temp.path().join("Texture");
        fs::create_dir(&model)?;
        fs::create_dir(&texture)?;
        let file = model.join("car.o3d");
        fs::write(&file, textured_o3d(&[b"body.bmp", b"body.dds"]))?;
        let mut dds = vec![0; 132];
        dds[..4].copy_from_slice(b"DDS ");
        for (i, value) in [
            (4, 124u32),
            (8, 0x1007),
            (12, 1),
            (16, 1),
            (76, 32),
            (80, 0x41),
            (88, 32),
            (92, 0xff0000),
            (96, 0xff00),
            (100, 255),
            (104, 0xff000000),
            (108, 0x1000),
            (128, 0x80010203),
        ] {
            dds[i..i + 4].copy_from_slice(&value.to_le_bytes());
        }
        fs::write(texture.join("BODY.DDS"), dds)?;
        let asset = load(&file, 1., false)?;
        assert_eq!(asset.images.len(), 1);
        let png = asset
            .images
            .get("texture-0.png")
            .ok_or("missing converted DDS")?;
        assert_eq!(crate::decode_texture(png, None)?.rgba, [1, 2, 3, 128]);
        image::RgbImage::new(2, 2).save(model.join("Body.BMP"))?;
        let asset = load(&file, 1., false)?;
        assert_eq!(asset.images.len(), 2);
        assert_eq!(
            asset.mesh.submeshes[0].material.daytime_texture.as_deref(),
            Some("texture-0.bmp")
        );
        Ok(())
    }

    #[test]
    fn omsi_unsafe_paths_never_escape_the_model_pack(
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().join("Model");
        fs::create_dir(&dir)?;
        let file = dir.join("car.o3d");
        let outside = temp.path().join("outside.png");
        image::RgbaImage::new(2, 2).save(&outside)?;
        fs::write(
            &file,
            textured_o3d(&[
                b"..\\outside.png",
                outside.to_string_lossy().as_bytes(),
                b"illegal,\nFace 0.png",
                b"link.png",
            ]),
        )?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, dir.join("link.png"))?;
        let asset = load(&file, 1., false)?;
        assert!(asset.images.is_empty());
        for s in &asset.mesh.submeshes {
            let name = s
                .material
                .daytime_texture
                .as_deref()
                .ok_or("missing reference")?;
            assert!(!name.contains(['\n', ',', ':', '/', '\\']));
        }
        Ok(())
    }

    fn validate(path: &Path) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let asset = load(path, 1., false)?;
        assert_eq!(asset.mesh.triangle_count(), 1, "{}", path.display());
        for ext in ["csv", "b3d", "x"] {
            let out = path.with_file_name(format!("output.{ext}"));
            export(&out, &asset.mesh)?;
            let loaded = load(&out, 1., false)?.mesh;
            assert_eq!(loaded.triangle_count(), 1);
            let a = asset.mesh.bounds().ok_or("bounds")?;
            let b = loaded.bounds().ok_or("bounds")?;
            assert!(a.min.distance(b.min) + a.max.distance(b.max) < 1e-4);
        }
        Ok(())
    }
    #[test]
    fn extended_o3d_requires_explicit_plain_header() -> std::io::Result<()> {
        for version in [4, 5, 7] {
            for flags in 0..=3 {
                let mut bytes = vec![0x84, 0x19, version, flags, 255, 255, 255, 255, 0x17];
                bytes.extend(3u32.to_le_bytes());
                for p in [[0f32, 0., 0.], [1., 0., 0.], [0., 1., 0.]] {
                    for f in p.into_iter().chain([0., 0., 1., 0., 0.]) {
                        bytes.extend(f.to_le_bytes());
                    }
                }
                bytes.extend([0x49, 1, 0, 0, 0]);
                for idx in 0..3u16 {
                    bytes.extend(idx.to_le_bytes());
                    if flags & 1 != 0 {
                        bytes.extend([0, 0]);
                    }
                }
                bytes.extend([0, 0]);
                assert_eq!(o3d(&bytes)?.0.triangle_count(), 1);
                for key in [0u32, 1, u32::MAX - 1] {
                    bytes[4..8].copy_from_slice(&key.to_le_bytes());
                    assert!(o3d(&bytes).is_err());
                }
                assert!(o3d(&bytes[..7]).is_err());
            }
        }
        Ok(())
    }
    #[test]
    fn binary_x_and_omsi() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("model.x");
        let mut bytes = b"xof 0302bin 0032".to_vec();
        bytes.extend_from_slice(
            b"\x01\x00\x04\x00\x00\x00Mesh\x0a\x00\x03\x00\x03\x00\x00\x00\x07\x00\x09\x00\x00\x00",
        );
        let xyz = [0f32, 0., 1., 1., 0., 1., 0., 1., 1.];
        for n in xyz {
            bytes.extend(n.to_le_bytes())
        }
        bytes.extend(6u16.to_le_bytes());
        for n in [5u32, 1, 3, 0, 1, 2] {
            bytes.extend(n.to_le_bytes())
        }
        bytes.extend(11u16.to_le_bytes());
        fs::write(&path, &bytes)?;
        validate(&path)?;
        // MSZIP with a single final DEFLATE stored block.
        let body = &bytes[16..];
        let len = u16::try_from(body.len())?;
        let mut compressed = b"xof 0303bzip0032".to_vec();
        compressed.extend((len as u32 + 16).to_le_bytes());
        compressed.extend(len.to_le_bytes());
        compressed.extend((len + 7).to_le_bytes());
        compressed.extend([b'C', b'K', 1]);
        compressed.extend(len.to_le_bytes());
        compressed.extend((!len).to_le_bytes());
        compressed.extend(body);
        fs::write(&path, compressed)?;
        validate(&path)?;
        let path = path.with_extension("o3d");
        for v in 1..=3 {
            let mut bytes = vec![0x84, 0x19, v];
            if v == 3 {
                bytes.push(0)
            }
            bytes.extend([0x17, 3, 0]);
            if v == 3 {
                bytes.extend([0, 0])
            }
            for pos in xyz.chunks_exact(3) {
                for &f in pos.iter().chain(&[0., 0., 1., 0., 0.]) {
                    bytes.extend(f.to_le_bytes())
                }
            }
            bytes.extend([0x49, 1, 0]);
            if v == 3 {
                bytes.extend([0, 0])
            }
            for n in [0u16, 1, 2, 0] {
                bytes.extend(n.to_le_bytes())
            }
            bytes.push(0x79);
            for x in DMat4::from_translation(DVec3::X).to_cols_array() {
                bytes.extend((x as f32).to_le_bytes())
            }
            fs::write(&path, bytes)?;
            validate(&path)?;
            assert_eq!(
                load(&path, 1., false)?.mesh.bounds().ok_or("bounds")?.min,
                DVec3::new(0., 0., 1.)
            );
            assert_eq!(
                load(&path, 1., false)?.pivot,
                Some(DMat4::from_translation(DVec3::X))
            );
        }
        fs::write(&path, [0x84, 0x19, 7])?;
        assert!(load(&path, 1., false).is_err());
        Ok(())
    }
    #[test]
    fn gltf_glb_usda_fbx() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("scene.gltf");
        let data = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>();
        let text = r#"{"asset":{"version":"2.0"},"nodes":[{"mesh":0,"translation":[0,0,2]}],"scenes":[{"nodes":[0]}],"scene":0,"buffers":[{"uri":"points.bin","byteLength":36}],"bufferViews":[{"buffer":0,"byteLength":36}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}]}"#;
        fs::write(&path, text)?;
        fs::write(path.with_file_name("points.bin"), &data)?;
        validate(&path)?;
        assert_eq!(
            load(&path, 1., false)?.mesh.bounds().ok_or("bounds")?.min.z,
            -2.
        );
        let mut json = text.replace("\"uri\":\"points.bin\",", "");
        while json.len() % 4 != 0 {
            json.push(' ')
        }
        let mut glb = b"glTF".to_vec();
        for w in [
            2u32,
            (28 + json.len() + data.len()) as u32,
            json.len() as u32,
            0x4e4f534a,
        ] {
            glb.extend(w.to_le_bytes())
        }
        glb.extend(json.as_bytes());
        glb.extend(36u32.to_le_bytes());
        glb.extend(b"BIN\0");
        glb.extend(data);
        let path = path.with_extension("glb");
        fs::write(&path, glb)?;
        validate(&path)?;
        let path = path.with_extension("usda");
        fs::write(&path,"#usda 1.0\ndef Mesh \"A\" {\n point3f[] points = [(0,0,0),(1,0,0),(0,1,0)]\n int[] faceVertexCounts = [3]\n int[] faceVertexIndices = [0,1,2]\n uniform token subdivisionScheme = \"none\"\n}\n")?;
        validate(&path)?;
        let path = path.with_extension("fbx");
        fs::write(
            &path,
            r#"; FBX 7.4.0 project file
FBXHeaderExtension: {
 FBXVersion: 7400
}
Objects: {
 Geometry: 1, "Geometry::A", "Mesh" {
  Vertices: *9 { a: 0,0,0,1,0,0,0,1,0 }
  PolygonVertexIndex: *3 { a: 0,1,-3 }
 }
 Model: 2, "Model::A", "Mesh" {
  Version: 232
 }
}
Connections: {
 C: "OO",1,2
 C: "OO",2,0
}
"#,
        )?;
        validate(&path)?;
        Ok(())
    }
}
