//! A transaction holds only the old CSTs of affected files. Undo and redo use
//! the same swap and reindex path. GPU resources never enter history.
use crate::logging::{self, Level};
use crate::scene::RouteScene;
use anyhow::{ensure, Context, Result};
use bve_core::{CstFile, CstNodeId, FileId, RouteDocument, TrackPos};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub(crate) struct EditCommand {
    files: Vec<CstFile>,
    selection: Option<CstNodeId>,
}

pub(crate) struct History {
    pub doc: RouteDocument,
    protected: Vec<String>,
    pub companions: BTreeMap<String, String>,
    saved: BTreeMap<FileId, CstFile>,
    pub dirty: Vec<FileId>,
    undo: Vec<EditCommand>,
    redo: Vec<EditCommand>,
}

impl History {
    pub fn new(doc: RouteDocument) -> Self {
        Self {
            protected: protected_paths(),
            companions: BTreeMap::new(),
            saved: doc.files().map(|f| (f.id(), f.clone())).collect(),
            doc,
            dirty: vec![],
            undo: vec![],
            redo: vec![],
        }
    }

    fn mark(&mut self) {
        self.dirty = self
            .doc
            .files()
            .filter(|f| {
                self.saved
                    .get(&f.id())
                    .is_none_or(|old| old.render() != f.render())
            })
            .map(CstFile::id)
            .collect();
    }

    pub fn names(&self) -> String {
        self.dirty
            .iter()
            .filter_map(|id| self.doc.file(*id))
            .map(|f| {
                format!(
                    "*{} {}",
                    f.id().0,
                    f.path().file_name().unwrap_or_default().to_string_lossy()
                )
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }

    pub fn commit(&mut self, next: RouteDocument, selection: Option<CstNodeId>) -> Result<bool> {
        self.transaction(next, selection, &[])
    }
    pub fn transaction(
        &mut self,
        next: RouteDocument,
        selection: Option<CstNodeId>,
        moved: &[CstNodeId],
    ) -> Result<bool> {
        self.apply_transaction(next, selection, moved, true)
    }

    /// Validate a proposed edit against the current in-memory document, including
    /// any unsaved changes. No new entry in the undo stack or commit log.
    pub fn preview(&self, next: RouteDocument, moved: &[CstNodeId]) -> Result<Vec<String>> {
        let mut scratch = Self::new(self.doc.clone());
        scratch.apply_transaction(next, None, moved, false)?;
        Ok(scratch.diff())
    }

    fn apply_transaction(
        &mut self,
        next: RouteDocument,
        selection: Option<CstNodeId>,
        moved: &[CstNodeId],
        record: bool,
    ) -> Result<bool> {
        // Moving or inserting a position marker must never change a
        // neighbour's inherited position, including repeated include nodes.
        let mut positions = std::collections::HashSet::new();
        positions.extend(
            next.index()
                .commands
                .iter()
                .map(|c| (c.origin.node, c.track_pos.0.to_bits())),
        );
        for cmd in &self.doc.index().commands {
            if Some(cmd.origin.node) != selection && !moved.contains(&cmd.origin.node) {
                ensure!(
                    positions.contains(&(cmd.origin.node, cmd.track_pos.0.to_bits())),
                    "Would move a neighbouring command / 會移動相鄰指令"
                );
            }
        }
        let traffic_positions: std::collections::HashSet<_> = next
            .index()
            .traffic
            .iter()
            .filter(|d| d.name == "track.pretrain" || d.is_announcement())
            .map(|d| (d.origin.node, d.position.0.to_bits()))
            .collect();
        for d in self
            .doc
            .index()
            .traffic
            .iter()
            .filter(|d| d.name == "track.pretrain" || d.is_announcement())
        {
            ensure!(
                moved.contains(&d.origin.node)
                    || traffic_positions.contains(&(d.origin.node, d.position.0.to_bits())),
                "Would move a train or announcement / 會移動前車行車點或廣播"
            );
        }
        let files = self
            .doc
            .files()
            .filter(|f| next.file(f.id()).is_some_and(|n| f.render() != n.render()))
            .cloned()
            .collect::<Vec<_>>();
        if files.is_empty() {
            return Ok(false);
        }
        for old in &files {
            next.file(old.id()).context("missing CST")?.render_bytes()?;
        }
        self.undo.push(EditCommand { files, selection });
        if self.undo.len() > 64 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.doc = next;
        self.mark();
        if record {
            logging::record(Level::Info, "cst", format!("commit {}", self.names()));
        }
        Ok(true)
    }

    pub fn step(
        &mut self,
        redo: bool,
        selection: Option<CstNodeId>,
    ) -> Result<Option<(RouteScene, Option<CstNodeId>)>> {
        let (src, dst) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some(cmd) = src.last() else {
            return Ok(None);
        };
        let inverse = EditCommand {
            files: cmd
                .files
                .iter()
                .filter_map(|f| self.doc.file(f.id()).cloned())
                .collect(),
            selection,
        };
        let mut next = self.doc.clone();
        next.restore_files(&cmd.files)?;
        let scene = RouteScene::build(&next)?;
        let selected = cmd.selection;
        src.pop();
        dst.push(inverse);
        self.doc = next;
        self.mark();
        logging::record(
            Level::Info,
            "cst",
            format!("{} {}", if redo { "redo" } else { "undo" }, self.names()),
        );
        Ok(Some((scene, selected)))
    }

    /// Compare by stable expression identity so inserting a line does not
    /// produce a diff of the entire following file.
    pub fn diff(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for id in &self.dirty {
            let Some(f) = self.doc.file(*id) else {
                continue;
            };
            lines.push(format!(
                "*{}  {} ({})",
                id.0,
                f.path().display(),
                f.encoding()
            ));
            let Some(old) = self.saved.get(id) else {
                continue;
            };
            let mut before = old.lines().iter().enumerate().peekable();
            let mut after = f.lines().iter().enumerate().peekable();
            let old_ids: std::collections::HashSet<_> =
                old.iter_exprs().map(|(_, _, e)| e.id()).collect();
            while before.peek().is_some() || after.peek().is_some() {
                if let (Some((_, a)), Some((_, b))) = (before.peek(), after.peek()) {
                    if a.content() == b.content() && a.terminator() == b.terminator() {
                        before.next();
                        after.next();
                        continue;
                    }
                    if a.exprs()
                        .iter()
                        .any(|x| b.exprs().iter().any(|y| x.id() == y.id()))
                    {
                        if let Some((i, line)) = before.next() {
                            lines.push(format!("− {}  {}", i + 1, line.content()));
                        }
                        if let Some((i, line)) = after.next() {
                            lines.push(format!("+ {}  {}", i + 1, line.content()));
                        }
                        continue;
                    }
                }
                if before.peek().is_none()
                    || after
                        .peek()
                        .is_some_and(|(_, l)| l.exprs().iter().all(|e| !old_ids.contains(&e.id())))
                {
                    if let Some((i, line)) = after.next() {
                        lines.push(format!("+ {}  {}", i + 1, line.content()));
                    }
                } else if let Some((i, line)) = before.next() {
                    lines.push(format!("− {}  {}", i + 1, line.content()));
                }
            }
        }
        for d in &self.doc.index().traffic {
            if !d.name.ends_with(".tfoxml") {
                continue;
            }
            if let Some(name) = d.values.first() {
                if let Some(body) = self.companions.get(name) {
                    if !self.doc.asset_roots().route_dir().join(name).exists() {
                        lines.push(format!("* XML  {name}"));
                        lines.extend(
                            body.lines()
                                .enumerate()
                                .map(|(i, s)| format!("+ {}  {s}", i + 1)),
                        );
                    }
                }
            }
        }
        lines
    }

    /// Copy exports into a new package folder. Original baselines stay dirty.
    /// In-place saves stage all encoded bytes and check for external changes
    /// before replacing anything. Each rename is atomic on the destination FS.
    pub fn save(&mut self, copy: Option<&Path>, backup: bool) -> Result<()> {
        self.save_reviewed(copy, backup, true)
    }
    pub fn save_reviewed(
        &mut self,
        copy: Option<&Path>,
        backup: bool,
        protect: bool,
    ) -> Result<()> {
        let outcome = self.write_files(copy, backup, protect);
        let target = copy
            .or_else(|| self.doc.file(self.doc.root_id()).map(CstFile::path))
            .unwrap_or_else(|| Path::new("?"));
        match &outcome {
            Ok(()) => logging::record(Level::Info, "cst", format!("saved {}", target.display())),
            Err(e) => logging::record(
                Level::Error,
                "cst",
                format!("save {} failed: {e:#}", target.display()),
            ),
        }
        outcome
    }

    fn write_files(&mut self, copy: Option<&Path>, backup: bool, protect: bool) -> Result<()> {
        let root = self
            .doc
            .file(self.doc.root_id())
            .context("missing root")?
            .path();
        let base = root.parent().context("missing route folder")?;
        let mut jobs = Vec::new();
        for f in self
            .doc
            .files()
            .filter(|f| copy.is_some() || self.dirty.contains(&f.id()))
        {
            let path = if let Some(folder) = copy {
                let rel = f
                    .path()
                    .strip_prefix(base)
                    .context("Include outside route folder / 引用檔案在路線資料夾以外")?;
                ensure!(
                    rel.components()
                        .all(|c| matches!(c, std::path::Component::Normal(_))),
                    "Invalid relative path / 路徑無效"
                );
                folder.join(rel)
            } else {
                f.path().to_owned()
            };
            let bytes = f.render_bytes()?;
            let old = if copy.is_none() {
                let old = fs::read(&path)?;
                ensure!(
                    old == self.saved[&f.id()].render_bytes()?,
                    "Changed on disk / 磁碟檔案已被更改 • {}",
                    path.display()
                );
                Some(old)
            } else {
                None
            };
            if protect {
                guard(&path, &self.protected)?;
            }
            jobs.push((f.id(), path, bytes, old));
        }
        let mut xml_files = BTreeMap::new();
        for d in self
            .doc
            .index()
            .traffic
            .iter()
            .filter(|d| d.name.ends_with(".tfoxml"))
        {
            let Some(name) = d.values.first() else {
                continue;
            };
            let clean = name
                .trim_matches(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ';'))
                .replace('\\', "/");
            let companion = self
                .companions
                .get(name)
                .or_else(|| self.companions.get(&clean));
            if companion.is_none() && copy.is_none() {
                continue;
            }
            let reference = Path::new(&clean);
            ensure!(
                !clean.is_empty() && reference.is_relative() && !reference.has_root(),
                "Invalid TFO path: {name}"
            );
            let (relative, body) = if let Some(xml) = companion {
                // The editor allocates its immutable traffic-N.xml names at
                // the package root, even when the reference is in an include.
                (
                    xml_relative(base, base, reference)?,
                    xml.as_bytes().to_vec(),
                )
            } else {
                let owner = self
                    .doc
                    .file(d.origin.span.file)
                    .and_then(|f| f.path().parent())
                    .context("missing TFO source folder")?;
                copy_xml(base, owner, reference)?
            };
            let path = copy.unwrap_or(base).join(relative);
            if protect {
                guard(&path, &self.protected)?;
            }
            if path.exists() {
                ensure!(fs::read(&path)? == body, "Changed TFO XML / XML 已變更");
            } else {
                xml_files.insert(path, body);
            }
        }
        if let Some(dir) = copy {
            fs::create_dir(dir)?;
        }
        let mut pending = Vec::new();
        for (id, path, bytes, old) in jobs {
            let parent = path.parent().context("missing folder")?;
            if copy.is_some() {
                fs::create_dir_all(parent)?;
            }
            let staged = stage(parent, &bytes)?;
            if let Some(original) = old.filter(|_| backup) {
                let mut name = path.as_os_str().to_os_string();
                name.push(".bak");
                let bak = PathBuf::from(name);
                if !bak.try_exists()? {
                    stage(parent, &original)?.persist_noclobber(bak)?;
                }
            }
            pending.push((id, path, staged));
        }
        for (path, body) in xml_files {
            let dir = path.parent().context("XML")?;
            fs::create_dir_all(dir)?;
            stage(dir, &body)?.persist_noclobber(path)?;
        }
        for (id, path, file) in pending {
            if copy.is_some() {
                file.persist_noclobber(path)?;
            } else {
                file.persist(path)?;
                if let Some(f) = self.doc.file(id) {
                    self.saved.insert(id, f.clone());
                }
                self.dirty.retain(|d| *d != id);
            }
        }
        Ok(())
    }
}

fn xml_relative(base: &Path, owner: &Path, reference: &Path) -> Result<PathBuf> {
    let path = bve_core::normalize_asset_path(&owner.join(reference));
    let relative = path
        .strip_prefix(base)
        .context("TFO path outside package / XML 在套件以外")?;
    ensure!(
        relative.file_name().is_some()
            && relative
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
        "Invalid TFO path: {}",
        reference.display()
    );
    Ok(relative.to_owned())
}

// Match timetable::Table::refresh: a nested include's sibling takes
// precedence over a same-named XML in the root. Keep the bytes unchanged.
fn copy_xml(base: &Path, owner: &Path, reference: &Path) -> Result<(PathBuf, Vec<u8>)> {
    for dir in [owner, base] {
        let relative = xml_relative(base, dir, reference)?;
        let path = base.join(&relative);
        let found = if path.is_file() {
            path
        } else if let Some(found) =
            bve_core::resolve_case_insensitive_path(&path).filter(|p| p.is_file())
        {
            found
        } else {
            continue;
        };
        ensure!(
            found.canonicalize()?.starts_with(base.canonicalize()?),
            "TFO path outside package / XML 在套件以外"
        );
        let bytes = fs::read(&found).with_context(|| format!("read TFO {}", found.display()))?;
        return Ok((relative, bytes));
    }
    anyhow::bail!(
        "Missing TFO XML: {} or {}",
        owner.join(reference).display(),
        base.join(reference).display()
    )
}

fn stage(dir: &Path, bytes: &[u8]) -> Result<tempfile::NamedTempFile> {
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    Ok(file)
}

fn protected_paths() -> Vec<String> {
    vec![r"f:\openbve userdata".into(), r"f:\openbve\userdata".into()]
}
pub(crate) fn check_destination(path: &Path) -> Result<()> {
    guard(path, &protected_paths())
}
fn guard(path: &Path, roots: &[String]) -> Result<()> {
    // A copy may include files and directories that do not exist yet.
    // Check the authored destination as well as its resolved ancestor, so a
    // junction cannot hide the protected directory (or point out of it).
    let absolute = std::path::absolute(path)?;
    let check = |candidate: &Path| -> Result<()> {
        let name = candidate
            .to_string_lossy()
            .replace('/', "\\")
            .to_lowercase();
        let name = name.trim_start_matches(r"\\?\");
        // Portable installations can keep their UserData folder on any
        // drive. Match the full component, including yet-to-be-created paths.
        ensure!(
            !name.split('\\').any(|part| matches!(
                part.trim_end_matches(['.', ' ']),
                "userdata" | "openbve userdata"
            )),
            "UserData protection enabled / 已啟用唯讀保護"
        );
        for protected in roots {
            ensure!(
                name != protected && !name.starts_with(&format!("{protected}\\")),
                "UserData protection enabled / 已啟用唯讀保護"
            );
        }
        Ok(())
    };
    check(&absolute)?;
    for ancestor in absolute.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(_) => {
                // Canonicalizing a dangling link must fail closed instead of
                // silently treating its target as a new file.
                let resolved = ancestor.canonicalize()?;
                check(&resolved)?;
                let suffix = absolute.strip_prefix(ancestor)?;
                ensure!(
                    suffix
                        .components()
                        .all(|c| matches!(c, std::path::Component::Normal(_))),
                    "Unresolved parent path"
                );
                return check(&resolved.join(suffix));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        }
    }
    anyhow::bail!("missing destination")
}

pub fn insert(doc: &mut RouteDocument, pos: TrackPos, raw: &str) -> Result<CstNodeId> {
    doc.insert_track_command(pos, raw)?
        .get(1)
        .copied()
        .context("missing command")
}

#[cfg(test)]
mod tests {
    use super::*;
    use bve_core::traffic::Patch;
    #[test]
    fn protects_new_paths_before_creating_directories() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("UserData");
        let normalized = root.to_string_lossy().replace('/', "\\").to_lowercase();
        let roots = vec![normalized.trim_start_matches(r"\\?\").to_owned()];
        assert!(guard(&root.join("copy/route.csv"), &roots).is_err());
        assert!(guard(&temp.path().join("UserData-backup/foo.png"), &roots).is_ok());
        assert!(check_destination(&root.join("Object/part.b3d")).is_err());
        assert!(check_destination(&temp.path().join("openBVE UserData/part.x")).is_err());
        assert!(check_destination(&temp.path().join("UserData-backup/part.obj")).is_ok());
        assert!(!root.exists());
        Ok(())
    }
    #[test]
    fn copy_preserves_include_relative_and_generated_traffic_xml() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("Route");
        let sub = root.join("Config");
        fs::create_dir_all(&sub)?;
        let source = root.join("main.csv");
        fs::write(
            &source,
            "$Include(Config/list.csv)\nWith Track\n0,.Pitch 0\n100,.Pitch 0\n",
        )?;
        let list="Route.TfoXML \"both.xml\"\r\n$Include(../parent.xml)\r\nRoute.TfoXML fallback.xml\r\nRoute.TfoXML traffic-1.xml\r\n";
        fs::write(sub.join("list.csv"), list)?;
        let nested = b"\xEF\xBB\xBF<openBVE><!--nested--></openBVE>\r\n";
        fs::write(sub.join("both.xml"), nested)?;
        fs::write(root.join("both.xml"), "wrong")?;
        fs::write(root.join("parent.xml"), "parent")?;
        fs::write(root.join("fallback.xml"), "fallback")?;
        let mut h = History::new(RouteDocument::load(&source)?);
        h.companions
            .insert("traffic-1.xml".into(), "<openBVE/>".into());
        let copy = dir.path().join("copy");
        h.save(Some(&copy), false)?;
        assert_eq!(fs::read_to_string(copy.join("Config/list.csv"))?, list);
        assert_eq!(fs::read(copy.join("Config/both.xml"))?, nested);
        assert!(!copy.join("both.xml").exists());
        assert_eq!(fs::read_to_string(copy.join("parent.xml"))?, "parent");
        assert_eq!(fs::read_to_string(copy.join("fallback.xml"))?, "fallback");
        assert_eq!(
            fs::read_to_string(copy.join("traffic-1.xml"))?,
            "<openBVE/>"
        );
        assert!(!root.join("traffic-1.xml").exists());
        fs::write(sub.join("list.csv"), "Route.TfoXML ../../outside.xml")?;
        fs::write(dir.path().join("outside.xml"), "external")?;
        let mut h = History::new(RouteDocument::load(&source)?);
        let rejected = dir.path().join("rejected");
        assert!(h.save(Some(&rejected), false).is_err());
        assert!(!rejected.exists());
        Ok(())
    }
    #[test]
    fn locked_fixture_and_companion_history() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("UserData");
        fs::create_dir(&root)?;
        let file = root.join("source.csv");
        let old = "With Track\n0,.Pitch 0\n100,.Pitch 0\n";
        fs::write(&file, old)?;
        let mut h = History::new(RouteDocument::load(&file)?);
        h.protected.push(
            root.canonicalize()?
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .replace('/', "\\")
                .to_lowercase(),
        );
        let mut doc = h.doc.clone();
        doc.batch(&[Patch::Insert(None, "Route.TfoXML test.xml".into())])?;
        h.companions.insert("test.xml".into(), "<openBVE/>".into());
        h.commit(doc, None)?;
        assert!(h.diff().iter().any(|line| line.contains("<openBVE/>")));
        assert!(h.save_reviewed(None, true, true).is_err());
        assert_eq!(fs::read_to_string(&file)?, old);
        h.step(false, None)?;
        assert_eq!(h.doc.render_root(), old);
        h.step(true, None)?;
        h.save_reviewed(None, true, false)?;
        assert_eq!(fs::read_to_string(root.join("test.xml"))?, "<openBVE/>");
        assert_eq!(fs::read_to_string(root.join("source.csv.bak"))?, old);
        Ok(())
    }
}
