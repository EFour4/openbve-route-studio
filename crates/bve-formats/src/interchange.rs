//! Flatten static scene instances to native LH metres. Packed images stay in memory until export.
use crate::{Face, FormatError, Mesh, Result, SubMesh, Vertex};
use glam::{DMat4, DVec2, DVec3};
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Read},
    path::Path,
};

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
struct DirectXPack(polysmelt::assets::Folder);
impl polysmelt::assets::Assets for DirectXPack {
    fn find(&self, reference: &str, dir: &Path) -> Option<std::path::PathBuf> {
        let name = crate::text::trim_reference(reference).replace('\\', "/");
        self.0
            .find(name.trim_start_matches('/'), dir)
            .or_else(|| dir.parent().and_then(|parent| self.0.find(&name, parent)))
    }
}

/// Import with an optional extra reflection (e.g. LH OBJ) and user unit multiplier.
pub fn load(path: &Path, scale: f64, flip: bool) -> Result<Import> {
    if !scale.is_finite() || scale <= 0. {
        return Err(error(path, "invalid scale"));
    }
    let mut out = Import::default();
    match ext(path).as_str() {
        "csv" | "b3d" => out.mesh = crate::read_mesh_file(path)?,
        "o3d" => {
            (out.mesh, out.pivot) =
                o3d(&fs::read(path).map_err(|e| error(path, e))?).map_err(|e| error(path, e))?
        }
        _ => {
            let source = if ext(path) == "x" {
                let dir = path.parent().unwrap_or(Path::new("."));
                let pack = DirectXPack(polysmelt::assets::Folder::new(dir));
                let bytes = fs::read(path).map_err(|e| error(path, e))?;
                if bytes.get(8..12) == Some(b"txt ") {
                    let text = crate::read_text_file(path, None)?;
                    polysmelt::Loader::new().read_with(
                        text.text.into_bytes(),
                        &path.to_string_lossy(),
                        &pack,
                    )
                } else {
                    polysmelt::Loader::new().open_with(path, &pack)
                }
            } else {
                polysmelt::open(path)
            };
            let data = source
                .and_then(|d| d.flatten(polysmelt::document::Pose::Rest))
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
                    if let Some(i) = m.color_image {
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
/// Write a flattened object to CSV, B3D or DirectX text.
pub fn export(path: &Path, mesh: &Mesh) -> Result<()> {
    mesh.validate().map_err(|e| error(path, e))?;
    if ext(path) != "x" {
        return crate::write_mesh_file(path, mesh);
    }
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
    fs::write(path, text).map_err(|e| error(path, e))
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
    if [a, b] != [0x84, 0x19] || !(1..=3).contains(&v) {
        return Err(Error::other(
            "encrypted or unsupported O3D / 已加密或不支援的 O3D",
        ));
    }
    let wide = v >= 3;
    let big = wide && r.take::<1>()?[0] & 1 != 0;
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
                    mats.push(crate::Material {
                        color: [vals[0], vals[1], vals[2], vals[3]].map(byte),
                        emissive_color: [vals[7], vals[8], vals[9]].map(byte),
                        daytime_texture: (!name.is_empty())
                            .then(|| String::from_utf8_lossy(&name).into_owned()),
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
