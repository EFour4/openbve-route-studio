//! Reviewable asset saves. Stage every member beside its destination and
//! publish the material library before publishing the OBJ that refers to it.
use anyhow::{bail, ensure, Context, Result};
use bve_core::{
    traffic::Patch, AssetKind, CstNodeId, RouteDocument, StructureId, StructureKind, TextEncoding,
};
use bve_formats::{interchange, Mesh};
use std::{
    fmt::Write as _,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

struct Snapshot {
    path: PathBuf,
    bytes: Option<Vec<u8>>,
}

fn contents(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
        Ok(meta) => {
            ensure!(
                meta.is_file(),
                "Expected regular file / 請選取一般檔案 {}",
                path.display()
            );
            Ok(Some(
                fs::read(path).with_context(|| format!("Read {}", path.display()))?,
            ))
        }
    }
}

impl Snapshot {
    fn read(path: &Path) -> Result<Self> {
        let path = std::path::absolute(path)?;
        Ok(Self {
            bytes: contents(&path)?,
            path,
        })
    }
    fn check(&self) -> Result<()> {
        ensure!(
            contents(&self.path)? == self.bytes,
            "File changed on disk. Reload before saving / 檔案已變更，請重新載入 {}",
            self.path.display()
        );
        Ok(())
    }
}

/// Keep the files that an in-place save can replace from the moment the
/// editor opens them, including a sibling MTL that does not yet exist.
pub(super) struct Source {
    primary: Snapshot,
    material: Option<Snapshot>,
}

impl Source {
    pub(super) fn read(path: &Path) -> Result<Self> {
        let primary = Snapshot::read(path)?;
        ensure!(
            primary.bytes.is_some(),
            "Missing asset / 找不到物件 {}",
            path.display()
        );
        let material = (ext(path) == "obj")
            .then(|| Snapshot::read(&path.with_extension("mtl")))
            .transpose()?;
        Ok(Self { primary, material })
    }

    pub(super) fn check(&self) -> Result<()> {
        self.primary.check()?;
        if let Some(mtl) = &self.material {
            mtl.check()?;
        }
        Ok(())
    }
}

struct Output {
    previous: Snapshot,
    data: Vec<u8>,
}

fn stage(path: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    let mut file = NamedTempFile::new_in(path.parent().context("destination folder")?)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    Ok(file)
}

fn backup(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".bak");
    PathBuf::from(name)
}

impl Output {
    fn changed(&self) -> bool {
        self.previous.bytes.as_ref() != Some(&self.data)
    }

    fn publish(&self, temp: NamedTempFile) -> Result<()> {
        self.previous.check()?;
        let path = &self.previous.path;
        if self.previous.bytes.is_some() {
            temp.persist(path)?;
        } else {
            temp.persist_noclobber(path)?;
        }
        Ok(())
    }

    fn rollback(&self) -> Result<()> {
        let path = &self.previous.path;
        ensure!(
            contents(path)?.as_ref() == Some(&self.data),
            "Concurrent edit during rollback {}",
            path.display()
        );
        if let Some(bytes) = &self.previous.bytes {
            stage(path, bytes)?.persist(path)?;
        } else {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}

fn ext(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

// A sibling MTL may belong to another model. Matching the stem alone is
// insufficient authority to replace it when the OBJ uses a different library.
fn references_library(obj: &Snapshot, library: &Path) -> Result<bool> {
    let Some(bytes) = &obj.bytes else {
        return Ok(false);
    };
    let dir = obj.path.parent().context("missing OBJ parent")?;
    let target = library.canonicalize()?;
    Ok(decode(bytes)?.lines().any(|line| {
        let line = line.split('#').next().unwrap_or_default().trim();
        let Some((key, value)) = line.split_once(char::is_whitespace) else {
            return false;
        };
        key.eq_ignore_ascii_case("mtllib")
            && dir
                .join(value.trim().trim_matches(['"', '\'']).replace('\\', "/"))
                .canonicalize()
                .is_ok_and(|p| p == target)
    }))
}

fn decode(bytes: &[u8]) -> Result<String> {
    let little = bytes.starts_with(&[0xff, 0xfe]);
    if little || bytes.starts_with(&[0xfe, 0xff]) {
        ensure!(bytes.len() % 2 == 0, "Truncated UTF-16 asset");
        let units = bytes[2..]
            .chunks_exact(2)
            .map(|b| {
                if little {
                    u16::from_le_bytes([b[0], b[1]])
                } else {
                    u16::from_be_bytes([b[0], b[1]])
                }
            })
            .collect::<Vec<_>>();
        return Ok(String::from_utf16(&units)?);
    }
    let decoded = bve_core::decode_bytes_auto(bytes);
    ensure!(!decoded.had_errors, "Invalid asset encoding");
    Ok(decoded.without_bom().to_owned())
}

fn encode(text: &str, original: &[u8]) -> Result<Vec<u8>> {
    let little = original.starts_with(&[0xff, 0xfe]);
    if little || original.starts_with(&[0xfe, 0xff]) {
        let mut out = original[..2].to_vec();
        out.extend(text.encode_utf16().flat_map(|u| {
            if little {
                u.to_le_bytes()
            } else {
                u.to_be_bytes()
            }
        }));
        return Ok(out);
    }
    let encoding = if original.is_empty() {
        TextEncoding::Utf8
    } else {
        bve_core::detect_encoding(original)
    };
    Ok(bve_core::encode_text(text, encoding)?)
}

// Local references stay relative, even when Save As moves the parent file.
// Keep unresolved names too, as libraries may be installed after editing.
fn relocated(reference: &str, from: &Path, to: &Path) -> Result<String> {
    let path = PathBuf::from(reference.replace('\\', "/"));
    if from == to || reference.is_empty() || path.is_absolute() {
        return Ok(reference.to_owned());
    }
    let common = from
        .ancestors()
        .find(|dir| to.starts_with(dir))
        .context("Save beside the original or on the same volume to keep relative paths")?;
    let mut relative = PathBuf::new();
    for _ in to.strip_prefix(common)?.components() {
        relative.push("..");
    }
    relative.push(from.strip_prefix(common)?);
    relative.push(path);
    let name = relative
        .to_str()
        .context("non-Unicode asset path")?
        .replace('\\', "/");
    ensure!(
        !name.contains([';', ',', '\n', '\r']),
        "Destination changes a reference into an invalid path"
    );
    Ok(name)
}

fn parents(src: &Path, dst: &Path) -> Result<(PathBuf, PathBuf)> {
    let parent = |path: &Path| -> Result<PathBuf> {
        Ok(std::path::absolute(path)?
            .parent()
            .context("missing parent")?
            .canonicalize()?)
    };
    Ok((parent(src)?, parent(dst)?))
}

fn relocate_animated(text: &str, from: &Path, to: &Path) -> Result<String> {
    let mut output = String::new();
    let mut section = String::new();
    for line in text.split_inclusive(['\n', '\r']) {
        let active = line.split(';').next().unwrap_or_default().trim();
        if active.starts_with('[') {
            section = active.to_ascii_lowercase();
        }
        let value = match (section.as_str(), active.split_once('=')) {
            ("[include]", None) if !active.starts_with('[') => active,
            ("[object]", Some((key, v))) if key.trim().eq_ignore_ascii_case("states") => v,
            _ => "",
        };
        if value.is_empty() {
            output.push_str(line);
            continue;
        }
        let mut adjusted = Vec::new();
        for part in value.split(',') {
            let name = part.trim().trim_matches(['"', '\'']);
            adjusted.push(if name.is_empty() {
                part.to_owned()
            } else {
                part.replacen(name, &relocated(name, from, to)?, 1)
            });
        }
        output.push_str(&line.replacen(value, &adjusted.join(","), 1));
    }
    Ok(output)
}

pub(crate) struct Plan {
    source: Snapshot,
    files: Vec<Output>,
}

impl Plan {
    pub(crate) fn mesh(src: &Path, dst: &Path, mesh: &Mesh) -> Result<Self> {
        mesh.validate().map_err(anyhow::Error::msg)?;
        let source = Snapshot::read(src)?;
        let target = Snapshot::read(dst)?;
        let (from, to) = parents(src, dst)?;
        let mut copy;
        let mesh = if from != to {
            copy = mesh.clone();
            for sub in &mut copy.submeshes {
                let m = &mut sub.material;
                for value in [
                    &mut m.daytime_texture,
                    &mut m.nighttime_texture,
                    &mut m.csv.light_map,
                    &mut m.emissive_texture,
                    &mut m.opacity_texture,
                ]
                .into_iter()
                .flatten()
                {
                    *value = relocated(value, &from, &to)?;
                }
            }
            &copy
        } else {
            mesh
        };
        let mut files = vec![];
        let text = match ext(dst).as_str() {
            "csv" => bve_formats::try_serialize_csv(mesh)?,
            "b3d" => bve_formats::try_serialize_b3d(mesh)?,
            "x" => interchange::serialize_x(mesh)?,
            "obj" => {
                let result = bve_formats::obj::serialize_obj_for(dst, mesh)?;
                let previous = Snapshot::read(&dst.with_file_name(&result.mtl_file_name))?;
                ensure!(
                    previous.bytes.is_none() || references_library(&target, &previous.path)?,
                    "Existing material library. Choose another name / 材質檔已存在，請改用其他名稱"
                );
                let data = encode(&result.mtl, previous.bytes.as_deref().unwrap_or_default())?;
                files.push(Output { previous, data });
                result.obj
            }
            _ => bail!("Choose CSV, B3D, OBJ or text X / 請選擇 CSV、B3D、OBJ 或文字 X"),
        };
        let original = source.bytes.as_deref().unwrap_or_default();
        let binary =
            ext(src) == "x" && matches!(original.get(8..12), Some(b"bin " | b"tzip" | b"bzip"));
        ensure!(
            !binary || source.path != target.path,
            "Use Save As to export binary X as text / 請以另存新檔匯出文字 X"
        );
        // The DirectX reader needs a byte-oriented xof header, even when
        // the original MeshBuilder file used UTF-16.
        let utf16 = original.starts_with(&[0xff, 0xfe]) || original.starts_with(&[0xfe, 0xff]);
        let data = if binary || (ext(dst) == "x" && utf16) {
            text.into_bytes()
        } else {
            encode(&text, original)?
        };
        files.push(Output {
            previous: target,
            data,
        });
        Ok(Self { source, files })
    }

    pub(crate) fn animated(src: &Path, dst: &Path, mut bytes: Vec<u8>) -> Result<Self> {
        ensure!(
            ext(dst) == "animated",
            "Choose an .animated destination / 請選擇 .animated 檔案"
        );
        let source = Snapshot::read(src)?;
        let (from, to) = parents(src, dst)?;
        let mut text = decode(&bytes)?;
        if from != to {
            let moved = relocate_animated(&text, &from, &to)?;
            if moved != text {
                bytes = encode(&moved, &bytes)?;
                text = moved;
            }
        }
        bve_formats::parse_animated(&text, dst)?;
        Ok(Self {
            source,
            files: vec![Output {
                previous: Snapshot::read(dst)?,
                data: bytes,
            }],
        })
    }

    pub(crate) fn diff(&self) -> String {
        let mut out = String::new();
        for (index, file) in self.files.iter().enumerate() {
            let original = &file.previous;
            let path = &original.path;
            let prior = if original.bytes.is_none() && index + 1 == self.files.len() {
                &self.source
            } else {
                original
            };
            let bytes = prior.bytes.as_deref().unwrap_or_default();
            let _ = writeln!(
                out,
                "--- {} ({} B)\n+++ {} ({} B)",
                prior.path.display(),
                bytes.len(),
                path.display(),
                file.data.len()
            );
            if original.bytes.is_some() && file.changed() {
                let _ = writeln!(out, "Backup / 備份 {}", backup(path).display());
            }
            let old = decode(bytes).unwrap_or_else(|_| "[binary]".to_owned());
            let new = decode(&file.data).unwrap_or_else(|_| "[binary]".to_owned());
            let mut before = old.lines();
            let mut after = new.lines();
            for line in 1.. {
                let (a, b) = (before.next(), after.next());
                if a.is_none() && b.is_none() {
                    break;
                }
                if a == b {
                    continue;
                }
                if out.len() > 128 * 1024 {
                    out.push_str("… Preview truncated / 僅顯示部分差異\n");
                    break;
                }
                if let Some(a) = a {
                    let _ = writeln!(out, "- {line}  {a}");
                }
                if let Some(b) = b {
                    let _ = writeln!(out, "+ {line}  {b}");
                }
            }
        }
        out
    }

    pub(crate) fn write(&self, unlock: bool) -> Result<()> {
        self.source.check()?;
        let mut writes = vec![];
        for file in &self.files {
            let path = &file.previous.path;
            if !unlock {
                crate::edits::check_destination(path)?;
            }
            file.previous.check()?;
            if file.changed() {
                writes.push((file, stage(path, &file.data)?));
            }
        }
        for (file, _) in &writes {
            if let Some(bytes) = &file.previous.bytes {
                let path = backup(&file.previous.path);
                if !unlock {
                    crate::edits::check_destination(&path)?;
                }
                // Keep the first backup. Never truncate an earlier recovery file.
                if !path.try_exists()? {
                    stage(&path, bytes)?.persist_noclobber(path)?;
                }
            }
        }
        self.source.check()?;
        let mut published: Vec<&Output> = Vec::new();
        for (file, temp) in writes {
            let path = &file.previous.path;
            if let Err(e) = file.publish(temp) {
                for previous in published.into_iter().rev() {
                    previous
                        .rollback()
                        .with_context(|| format!("Could not roll back after {e}"))?;
                }
                return Err(e).with_context(|| format!("Save {}", path.display()));
            }
            published.push(file);
        }
        Ok(())
    }
}

/// Register a fresh definition and retarget a single placement, including an
/// included file's CST node. Repeated expansion cannot be edited independently.
pub(crate) fn replacement(
    doc: &RouteDocument,
    node: CstNodeId,
    dst: &Path,
) -> Result<RouteDocument> {
    let index = doc.index();
    ensure!(
        index
            .free_objects
            .iter()
            .filter(|entry| entry.origin.node == node)
            .count()
            == 1,
        "Select one FreeObj without a repeated include / 請選取並非重複引用的單一自由物件"
    );
    ensure!(
        matches!(ext(dst).as_str(), "csv" | "b3d" | "obj" | "animated" | "x"),
        "unsupported FreeObj extension"
    );
    let dst = std::path::absolute(dst)?;
    let path = dst
        .parent()
        .context("destination")?
        .canonicalize()?
        .join(dst.file_name().context("filename")?);
    let roots = doc.asset_roots();
    let relative = roots
        .object_roots()
        .iter()
        .map(PathBuf::as_path)
        .chain(std::iter::once(roots.route_dir()))
        .filter_map(|root| root.canonicalize().ok())
        .find_map(|root| path.strip_prefix(root).ok())
        .context("Save inside the route's Object library / 請儲存至路線的物件資料夾")?;
    let name = relative
        .to_str()
        .context("non-Unicode path")?
        .replace('\\', "/");
    ensure!(
        !name.contains([',', ';', '；', '\n', '\r', '$', '"']),
        "Unsupported characters in object path"
    );
    let id = index
        .assets
        .entries()
        .iter()
        .filter(|e| e.kind == AssetKind::Structure(StructureKind::FreeObj))
        .map(|e| e.index)
        .chain(index.free_objects.iter().map(|e| i64::from(e.structure.0)))
        .max()
        .unwrap_or(-1)
        .checked_add(1)
        .context("no available structure ID")?;
    let structure = StructureId(i32::try_from(id)?);
    let mut next = doc.clone();
    next.batch(&[
        Patch::Insert(None, format!("Structure.FreeObj({id}) {name}")),
        Patch::Set(node, 1, id.to_string()),
    ])?;
    let entry = next
        .index()
        .assets
        .structure(StructureKind::FreeObj, structure)
        .context("invalid FreeObj declaration")?;
    ensure!(entry.declared_path == name, "Invalid asset path");
    if entry.exists {
        ensure!(
            entry.resolved_path.canonicalize()? == path.canonicalize()?,
            "Another object library shadows this asset"
        );
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE:&str="CreateMeshBuilder\nAddVertex,0,0,1\nAddVertex,1,0,1\nAddVertex,0,1,1\nAddFace,0,1,2\nLoadTexture,sign.png\n";

    #[test]
    fn structured_saves_roundtrip_and_relocate() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let src = temp.path().join("source.csv");
        fs::write(&src, SOURCE)?;
        let mesh = bve_formats::read_csv(&src)?;
        let folder = temp.path().join("variants");
        fs::create_dir(&folder)?;
        for suffix in ["csv", "b3d", "x", "obj"] {
            let dst = folder.join(format!("platform edge.{suffix}"));
            let plan = Plan::mesh(&src, &dst, &mesh)?;
            assert!(!dst.exists());
            assert!(plan.diff().contains("platform edge"));
            plan.write(false)?;
            let loaded = match suffix {
                "x" => interchange::read_x(&dst)?,
                "obj" => bve_formats::read_obj(&dst)?,
                _ => bve_formats::read_mesh_file(&dst)?,
            };
            assert_eq!(loaded.triangle_count(), 1);
            assert_eq!(loaded.bounds(), mesh.bounds(), "{suffix}");
            let reference = loaded.submeshes[0]
                .material
                .daytime_texture
                .as_ref()
                .context("missing texture")?;
            assert_eq!(reference.replace('\\', "/"), "../sign.png", "{suffix}");
        }
        assert_eq!(fs::read_to_string(&src)?, SOURCE);
        Ok(())
    }

    #[test]
    fn legacy_mesh_can_be_exported_as_readable_text_x() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let src = temp.path().join("source.csv");
        let dst = temp.path().join("export.x");
        let original = encode(SOURCE, &[0xff, 0xfe])?;
        fs::write(&src, &original)?;
        let mesh = bve_formats::read_csv(&src)?;
        Plan::mesh(&src, &dst, &mesh)?.write(false)?;
        assert_eq!(interchange::read_x(&dst)?.bounds(), mesh.bounds());
        assert_eq!(fs::read(src)?, original);
        Ok(())
    }

    #[test]
    fn obj_and_mtl_are_reviewed_and_checked_together() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let obj = temp.path().join("sheet.obj");
        let mtl = obj.with_extension("mtl");
        let mut mesh = bve_formats::parse_csv(SOURCE, Path::new("sheet.csv"))?;
        bve_formats::write_obj(&obj, &mesh)?;
        let original = [fs::read(&obj)?, fs::read(&mtl)?];
        let opened = Source::read(&obj)?;
        fs::write(&mtl, "# changed before review")?;
        assert!(opened.check().is_err());
        fs::write(&mtl, &original[1])?;
        opened.check()?;
        mesh.submeshes[0].vertices[0].position.x = 2.;
        mesh.submeshes[0].material.color = [125, 0, 0, 255];
        mesh.submeshes[0].material.daytime_texture = Some("#sign.png".into());
        let plan = Plan::mesh(&obj, &obj, &mesh)?;
        let diff = plan.diff();
        assert!(diff.contains("sheet.mtl") && diff.contains("sheet.obj") && diff.contains("+ "));
        fs::write(&mtl, "# external")?;
        assert!(plan.write(false).is_err());
        assert_eq!(fs::read(&obj)?, original[0]);
        assert_eq!(fs::read_to_string(&mtl)?, "# external");
        assert!(!backup(&obj).exists());
        fs::write(&mtl, &original[1])?;
        plan.write(false)?;
        assert_eq!(fs::read(backup(&obj))?, original[0]);
        assert_eq!(fs::read(backup(&mtl))?, original[1]);
        let edited = bve_formats::read_obj(&obj)?;
        assert_eq!(edited.submeshes[0].material.color, [125, 0, 0, 255]);
        assert_eq!(
            edited.submeshes[0].material.daytime_texture.as_deref(),
            Some("#sign.png")
        );
        assert_eq!(edited.submeshes[0].vertices[0].position.x, 2.);
        assert!(plan.write(false).is_err());
        fs::write(&obj, "mtllib different.mtl\n")?;
        assert!(Plan::mesh(&obj, &obj, &mesh).is_err());
        Ok(())
    }

    #[test]
    fn save_as_refuses_changed_input_and_changed_destination() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let src = temp.path().join("source.csv");
        let dst = temp.path().join("version.b3d");
        fs::write(&src, SOURCE)?;
        let plan = Plan::mesh(&src, &dst, &bve_formats::read_csv(&src)?)?;
        fs::write(&src, "; external")?;
        assert!(plan.write(false).is_err());
        assert!(!dst.exists());
        fs::write(&src, SOURCE)?;
        fs::write(&dst, "; keep")?;
        assert!(plan.write(false).is_err());
        assert_eq!(fs::read_to_string(&dst)?, "; keep");
        Ok(())
    }

    #[test]
    fn animated_bytes_keep_comments_legacy_encoding_and_relative_links() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let sub = temp.path().join("copies");
        fs::create_dir(&sub)?;
        let src = temp.path().join("door.animated");
        let text="; 月台幕門\r\n[Include]\r\n  wall.csv ; bracket\r\n[Object]\r\nStates = door.csv, \"open.csv\" ; keep\r\nPosition = 1,2,3\r\n";
        for original in [
            bve_core::encode_text(text, TextEncoding::Big5)?,
            encode(text, &[0xff, 0xfe])?,
            encode(text, &[0xfe, 0xff])?,
        ] {
            fs::write(&src, &original)?;
            let mut anim = bve_formats::read_animated(&src)?;
            anim.set_object_position(0, [4., 5., 6.])?;
            let bytes = anim.render_bytes()?;
            let plan = Plan::animated(&src, &src, bytes.clone())?;
            assert!(plan.diff().contains("Position"));
            plan.write(false)?;
            assert_eq!(fs::read(&src)?, bytes);
            let dst = sub.join("copy.animated");
            Plan::animated(&src, &dst, bytes)?.write(false)?;
            let relocated = bve_formats::read_animated(&dst)?;
            assert!(relocated.render().contains("  ../wall.csv ; bracket\r\n"));
            assert!(relocated
                .render()
                .contains("States = ../door.csv, \"../open.csv\" ; keep\r\n"));
            assert_eq!(relocated.is_utf16(), anim.is_utf16());
        }
        Ok(())
    }

    #[test]
    fn replacement_preserves_shared_placement_and_unused_references() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let objects = tmp.path().join("Railway/Object");
        let routes = tmp.path().join("Railway/Route");
        fs::create_dir_all(&objects)?;
        fs::create_dir_all(&routes)?;
        let src = routes.join("test.csv");
        let text="Structure.FreeObj(3) old.csv\nWith Track\n0,.FreeObj 0;3;1.0;0.9\n20,.FreeObj 0;3;2.0;0.9\n30,.FreeObj 0;4\n";
        let doc = RouteDocument::from_text(&src, text)?;
        let dst = objects.join("new object.csv");
        let id = doc.index().free_objects[1].origin.node;
        let planned = replacement(&doc, id, &dst)?;
        assert_eq!(planned.index().free_objects[1].structure, StructureId(5));
        fs::write(&dst, SOURCE)?;
        let next = replacement(&doc, id, &dst)?;
        assert!(next
            .index()
            .assets
            .structure(StructureKind::FreeObj, StructureId(5))
            .is_some_and(|v| v.exists));
        let placements = &next.index().free_objects;
        assert_eq!(
            placements.iter().map(|p| p.structure.0).collect::<Vec<_>>(),
            [3, 5, 4]
        );
        assert_eq!(doc.index().free_objects[1].structure, StructureId(3));
        assert!(next
            .files()
            .any(|f| f.render().contains(".FreeObj 0;5;2.0;0.9")));
        assert!(replacement(&doc, id, &objects.join("bad,name.csv")).is_err());
        Ok(())
    }
}
