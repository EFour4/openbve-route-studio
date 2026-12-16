//! One synchronous writer for the process. Readers snapshot cheap Arc handles.
use anyhow::{ensure, Context, Result};
use bve_core::{RouteDocument, TrackPos};
use jiff::Timestamp;
use std::{
    collections::{HashMap, VecDeque},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}
impl std::str::FromStr for Level {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s.to_ascii_lowercase().as_str() {
            "trace" => Ok(Self::Trace),
            "debug" => Ok(Self::Debug),
            "info" => Ok(Self::Info),
            "warn" => Ok(Self::Warn),
            "error" => Ok(Self::Error),
            _ => anyhow::bail!("invalid log level {s}"),
        }
    }
}
#[derive(Clone)]
pub struct Location {
    pub file: PathBuf,
    pub line: usize,
    pub source: String,
    pub pos: Option<TrackPos>,
}
pub struct Entry {
    pub level: Level,
    pub target: &'static str,
    pub text: String,
    pub location: Option<Location>,
}
struct Writer {
    files: Vec<File>,
    revision: u64,
    entries: VecDeque<Arc<Entry>>,
    // Keep basic context available in diagnostics even if a large route
    // fills the live ring with individual asset warnings.
    context: std::collections::BTreeMap<&'static str, String>,
}
struct Logger {
    min: Level,
    path: PathBuf,
    inner: Mutex<Writer>,
}
static LOGGER: OnceLock<Logger> = OnceLock::new();
fn session_name(name: &str) -> bool {
    name.len() == 27
        && name.starts_with("session-")
        && name.ends_with(".log")
        && name.bytes().skip(8).take(15).enumerate().all(|(i, c)| {
            if i == 8 {
                c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}
impl Logger {
    fn open(dir: &Path, custom: Option<&Path>, min: Level) -> Result<Self> {
        crate::edits::check_destination(dir)?;
        fs::create_dir_all(dir)?;
        let latest = dir.join("latest.log");
        crate::edits::check_destination(&latest)?;
        let custom = custom.filter(|p| {
            !p.file_name().is_some_and(|n| {
                if cfg!(windows) {
                    n.eq_ignore_ascii_case("latest.log")
                } else {
                    n == "latest.log"
                }
            })
        });
        let (path, session) = if let Some(path) = custom {
            crate::edits::check_destination(path)?;
            (
                path.to_owned(),
                File::options().create(true).append(true).open(path)?,
            )
        } else {
            let now = Timestamp::now();
            let mut offset = 0;
            loop {
                let stamp = now.checked_add(std::time::Duration::from_secs(offset))?;
                let path = dir.join(format!("session-{}.log", stamp.strftime("%Y%m%d-%H%M%S")));
                match File::create_new(&path) {
                    Ok(f) => break (path, f),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => offset += 1,
                    Err(e) => return Err(e.into()),
                }
            }
        };
        // Replace the directory entry. An older, still-running GUI keeps its own handle.
        let mirror = match tempfile::NamedTempFile::new_in(dir)?.persist(&latest) {
            Ok(file) => file,
            // Windows permits renaming an open shared file but does not
            // permit replacing it in a single MoveFileEx call. Move the old
            // mirror aside first; TempPath removes it once unpublished.
            Err(error)
                if cfg!(windows)
                    && error.error.kind() == std::io::ErrorKind::PermissionDenied
                    && latest.is_file() =>
            {
                let previous = tempfile::NamedTempFile::new_in(dir)?.into_temp_path();
                fs::rename(&latest, &previous)?;
                error.file.persist_noclobber(&latest)?
            }
            Err(error) => return Err(error.into()),
        };
        if custom.is_none() {
            let mut sessions: Vec<_> = fs::read_dir(dir)?
                .flatten()
                .filter(|e| {
                    session_name(&e.file_name().to_string_lossy())
                        && e.file_type().is_ok_and(|t| t.is_file())
                })
                .map(|e| e.path())
                .collect();
            sessions.retain(|p| p != &path);
            sessions.sort_by_key(|p| (p.metadata().and_then(|m| m.created()).ok(), p.clone()));
            for old in sessions.iter().rev().skip(9) {
                if let Err(error) = fs::remove_file(old) {
                    eprintln!("prune log {}: {error}", old.display());
                }
            }
        }
        Ok(Self {
            min,
            path,
            inner: Mutex::new(Writer {
                files: vec![session, mirror],
                revision: 0,
                entries: Default::default(),
                context: Default::default(),
            }),
        })
    }
    fn push(&self, level: Level, target: &'static str, msg: &str, location: Option<Location>) {
        if level < self.min {
            return;
        }
        let mut writer = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let now = Timestamp::now();
        let text = format!(
            "[{}.{:03}] [{}] [{target}] {}",
            now.strftime("%Y-%m-%d %H:%M:%S"),
            now.subsec_millisecond(),
            format!("{level:?}").to_uppercase(),
            msg.replace(['\r', '\n'], " ")
        );
        for f in &mut writer.files {
            if let Err(e) = writeln!(f, "{text}").and_then(|_| {
                if level >= Level::Warn {
                    f.flush()
                } else {
                    Ok(())
                }
            }) {
                eprintln!("log write: {e}")
            }
        }
        if level == Level::Info
            && matches!(target, "startup" | "route" | "gpu")
            && !msg.starts_with("wgpu validation scope")
        {
            writer.context.insert(target, text.clone());
        }
        if writer.entries.len() == 4096 {
            writer.entries.pop_front();
        }
        writer.revision = writer.revision.wrapping_add(1);
        writer.entries.push_back(Arc::new(Entry {
            level,
            target,
            text,
            location,
        }));
    }
}
pub fn init(custom: Option<PathBuf>, level: Level) -> Result<()> {
    ensure!(LOGGER.get().is_none(), "logging already initialized");
    let custom = custom.map(std::path::absolute).transpose()?;
    let dir = custom
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| {
            ["APPDATA", "XDG_STATE_HOME", "HOME"]
                .into_iter()
                .find_map(std::env::var_os)
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join("openBVE Studio/logs")
        });
    let log = Logger::open(&dir, custom.as_deref(), level)
        .with_context(|| format!("logging in {}", dir.display()))?;
    ensure!(LOGGER.set(log).is_ok(), "logging already initialized");
    record(
        Level::Info,
        "startup",
        format!(
            "openBVE Studio {} {} {} pid={} cwd={} timestamps=UTC level={level:?}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            std::process::id(),
            std::env::current_dir()?.display()
        ),
    );
    Ok(())
}
pub fn record(level: Level, target: &'static str, message: impl AsRef<str>) {
    if let Some(log) = LOGGER.get() {
        log.push(level, target, message.as_ref(), None)
    }
}
pub fn path() -> Option<&'static Path> {
    LOGGER.get().map(|l| l.path.as_path())
}
/// Changes whenever an entry is accepted, even after the live ring fills.
pub fn revision() -> u64 {
    LOGGER.get().map_or(0, |l| {
        l.inner.lock().unwrap_or_else(|e| e.into_inner()).revision
    })
}
pub fn entries() -> Vec<Arc<Entry>> {
    LOGGER
        .get()
        .map(|l| {
            l.inner
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entries
                .iter()
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}
pub fn report() -> String {
    let Some(log) = LOGGER.get() else {
        return "Logging inactive".into();
    };
    let writer = log.inner.lock().unwrap_or_else(|e| e.into_inner());
    let mut lines = vec![format!(
        "openBVE Studio {} · {} {} · {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        log.path.display()
    )];
    let recent = writer
        .entries
        .iter()
        .skip(writer.entries.len().saturating_sub(100));
    lines.extend(
        writer
            .context
            .values()
            .filter(|line| !recent.clone().any(|entry| entry.text == **line))
            .cloned(),
    );
    lines.extend(recent.map(|entry| entry.text.clone()));
    lines.join("\n")
}
pub fn validation(err: Option<&str>) {
    record(
        if err.is_some() {
            Level::Error
        } else {
            Level::Info
        },
        "gpu",
        format!("wgpu validation scope: {}", err.unwrap_or("OK")),
    );
}
pub fn loaded(doc: &RouteDocument, load: f64, build: f64) {
    let Some(log) = LOGGER.get() else { return };
    let Some(root) = doc.file(doc.root_id()) else {
        return;
    };
    record(
        Level::Info,
        "route",
        format!(
            "{} loaded {load:.2} ms · integration + scene {build:.2} ms",
            root.path().display()
        ),
    );
    if log.min > Level::Warn {
        return;
    }
    let positions: HashMap<_, _> = doc
        .index()
        .commands
        .iter()
        .map(|c| (c.origin.node, c.track_pos))
        .collect();
    let mut by_line: HashMap<_, _> = doc
        .index()
        .warnings
        .iter()
        .map(|w| ((w.file.as_path(), w.line), None))
        .collect();
    let mut source_lines: HashMap<_, _> = doc
        .index()
        .assets
        .entries()
        .iter()
        .map(|a| (a.origin.node, None))
        .collect();
    for file in doc.files() {
        let mut pos = None;
        for (i, line) in file.lines().iter().enumerate() {
            for expr in line.exprs() {
                if let Some(n) = source_lines.get_mut(&expr.id()) {
                    *n = Some(i + 1);
                }
                if let Some(p) = positions.get(&expr.id()) {
                    pos = Some(*p)
                } else if let Ok(p) = expr.raw().trim().parse::<f64>() {
                    if p.is_finite() {
                        pos = Some(TrackPos(p))
                    }
                }
            }
            if let Some(info) = by_line.get_mut(&(file.path(), i + 1)) {
                *info = Some((pos, line));
            }
        }
    }
    for w in &doc.index().warnings {
        let (pos, source) = by_line
            .get(&(w.file.as_path(), w.line))
            .copied()
            .flatten()
            .map(|(pos, line)| (pos, line.content()))
            .unwrap_or_default();
        let loc = Location {
            file: w.file.clone(),
            line: w.line,
            source,
            pos,
        };
        log.push(
            Level::Warn,
            "route",
            &format!(
                "{}:{} {} {} {}",
                w.file.display(),
                w.line,
                pos.map(|p| format!("@ {:.3} m", p.0)).unwrap_or_default(),
                w.command,
                w.message
            ),
            Some(loc),
        );
    }
    for asset in doc.index().assets.entries() {
        let Some(file) = doc.file(asset.origin.span.file) else {
            continue;
        };
        let Some(&Some(line)) = source_lines.get(&asset.origin.node) else {
            continue;
        };
        let emit = |declared: &str, resolved: &Path, exists: bool| {
            if exists && log.min > Level::Info {
                return;
            }
            let mut tried = Vec::new();
            for path in doc
                .asset_roots()
                .resolution_candidates(declared, file.path().parent())
            {
                let resolved_here =
                    exists && path.as_os_str().eq_ignore_ascii_case(resolved.as_os_str());
                if resolved_here && tried.is_empty() && path == resolved {
                    return;
                }
                tried.push(path.display().to_string());
                if resolved_here {
                    break;
                }
            }
            let message = if exists {
                format!("fallback {declared} -> {}", resolved.display())
            } else {
                format!("missing {declared}")
            };
            let loc = Location {
                file: file.path().to_owned(),
                source: file.line(line - 1).map(|l| l.content()).unwrap_or_default(),
                line,
                pos: None,
            };
            log.push(
                if exists { Level::Info } else { Level::Warn },
                "asset",
                &format!(
                    "{}:{line} {message} · tried {}",
                    file.path().display(),
                    tried.join(" | ")
                ),
                Some(loc),
            );
        };
        emit(&asset.declared_path, &asset.resolved_path, asset.exists);
        if let (Some(glow), Some(path), Some(exists)) = (
            &asset.glow_declared_path,
            &asset.glow_resolved_path,
            asset.glow_exists,
        ) {
            emit(glow, path, exists);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn custom_path_and_latest_stay_in_order_across_threads() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("session override.log");
        let log = Logger::open(temp.path(), Some(&path), Level::Debug)?;
        std::thread::scope(|scope| {
            for worker in 0..4 {
                let logger = &log;
                scope.spawn(move || {
                    for i in 0..32 {
                        logger.push(
                            Level::Debug,
                            "asset",
                            &format!("worker {worker} item {i}\nextra"),
                            None,
                        );
                    }
                });
            }
        });
        let lines = fs::read_to_string(path)?;
        assert_eq!(lines.lines().count(), 128);
        assert_eq!(lines, fs::read_to_string(temp.path().join("latest.log"))?);
        let writer = log.inner.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(writer.revision, 128);
        assert!(lines
            .lines()
            .eq(writer.entries.iter().map(|e| e.text.as_str())));
        Ok(())
    }
    #[test]
    fn simultaneous_sessions_do_not_mix_mirrors() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let latest = temp.path().join("latest.log");
        let gui = Logger::open(temp.path(), None, Level::Info)?;
        gui.push(Level::Info, "route", "first", None);
        let second = Logger::open(temp.path(), Some(&latest), Level::Info)?;
        second.push(Level::Info, "route", "second", None);
        gui.push(Level::Info, "route", "continued", None);
        assert_eq!(fs::read_to_string(&gui.path)?.lines().count(), 2);
        let mirror = fs::read_to_string(latest)?;
        assert_eq!(mirror, fs::read_to_string(second.path)?);
        assert!(mirror.ends_with("second\n"));
        Ok(())
    }
    #[test]
    fn rotates_flushes_and_preserves_unrelated_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("session-not-a-log.log"), "keep")?;
        for _ in 0..11 {
            Logger::open(dir.path(), None, Level::Info)?;
        }
        let log = Logger::open(dir.path(), None, Level::Info)?;
        log.push(Level::Debug, "asset", "hidden", None);
        log.push(Level::Warn, "asset", "a.png", None);
        let first = fs::read_to_string(&log.path)?;
        assert_eq!(first.lines().count(), 1);
        assert_eq!(&first[25..], " [WARN] [asset] a.png\n");
        log.push(Level::Error, "gpu", "validation", None);
        let data = fs::read_to_string(dir.path().join("latest.log"))?;
        assert!(data.ends_with("[ERROR] [gpu] validation\n"));
        assert_eq!(data, fs::read_to_string(&log.path)?);
        assert_eq!(fs::read_dir(dir.path())?.count(), 12);
        Ok(())
    }
}
