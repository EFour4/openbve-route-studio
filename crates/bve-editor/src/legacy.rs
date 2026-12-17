//! Convert one legacy RW route to a new, independently readable CSV.
//! The editor's active history and the original route are never touched.
use anyhow::{ensure, Context, Result};
use bve_core::{decode_bytes_auto, rw, RouteDocument};
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, io::Write, path::Path};

fn preview(csv: &str) -> String {
    // Long Object sections should not crowd all of the route commands out
    // of the preview. Bound each line independently, including for Unicode.
    let track = csv.lines().position(|line| {
        let line = line.trim();
        line.eq_ignore_ascii_case("With Track")
            || line
                .get(..6)
                .is_some_and(|s| s.eq_ignore_ascii_case("Track."))
    });
    let mut lines = Vec::new();
    for (n, line) in csv.lines().enumerate() {
        if n >= 12 && track.is_some_and(|i| n < i) {
            if n == 12 {
                lines.push("…".to_owned());
            }
            continue;
        }
        if lines.len() >= 26 {
            break;
        }
        let mut chars = line.chars();
        let mut excerpt: String = chars.by_ref().take(240).collect();
        if chars.next().is_some() {
            excerpt.push('…');
        }
        lines.push(excerpt);
    }
    lines.join("\n")
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("Missing CSV directory")?;
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    staged.write_all(bytes)?;
    staged.as_file().sync_all()?;
    staged.persist_noclobber(path)?;
    Ok(())
}

pub(super) fn convert(source: &Path, destination: Option<&Path>) -> Result<Value> {
    ensure!(
        source
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("rw"))
            && source.is_file(),
        "Choose an existing .rw route / 請選擇現有的 .rw 路線"
    );
    let source = std::path::absolute(source)?;
    let destination = destination.map(std::path::absolute).transpose()?;
    if let Some(path) = &destination {
        ensure!(
            path.extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("csv"))
                && !path
                    .file_name()
                    .is_some_and(|s| s.to_string_lossy().contains(':')),
            "Choose a new .csv file / 請選擇新的 .csv 檔案"
        );
        crate::edits::check_destination(path)?;
        ensure!(
            *path != source && !path.try_exists()?,
            "Destination already exists / 目的地已存在"
        );
    }
    let bytes = fs::read(&source).with_context(|| source.display().to_string())?;
    let decoded = decode_bytes_auto(&bytes);
    ensure!(
        !decoded.had_errors && !decoded.text.contains('\0'),
        "Cannot decode {} losslessly as {} / 無法完整解碼",
        source.display(),
        decoded.encoding
    );
    let text = decoded.without_bom();
    ensure!(
        rw::is_legacy(text),
        "Expected a legacy [Railway] or [Track] section / 找不到舊式 [Railway] 或 [Track] 區段"
    );
    // The CSV projection can add a default .Height and .Ground. Neither
    // should turn an empty or unrecognised source into a successful export.
    ensure!(
        !RouteDocument::from_text(&source, text)?
            .index()
            .commands
            .is_empty(),
        "No track commands recognized in source / 原始路線中未能辨識任何軌道指令"
    );
    let csv = rw::to_csv(text);
    // Re-parse as CSV in the prospective output location so changes to
    // $Include and Object resolution are visible in the conversion report.
    let output = destination
        .clone()
        .unwrap_or_else(|| source.with_extension("csv"));
    let doc = RouteDocument::from_text(&output, &csv)?;
    let index = doc.index();
    ensure!(
        !index.commands.is_empty(),
        "No track commands recognized / 未能辨識任何軌道指令"
    );
    let assets = index.assets.entries();
    let missing = assets.iter().filter(|entry| !entry.exists).count();
    let moved = output.parent() != source.parent();
    let mut warnings = Vec::new();
    if moved {
        warnings.push("Only the route is converted. Check relative Object, Sound and include paths in the new location. / 僅轉換路線。請檢查新位置的 Object、Sound 及引入檔案相對路徑。".to_owned());
    }
    if missing > 0 {
        warnings.push(format!("Missing assets / 找不到的物件檔 · {missing}"));
        for entry in assets.iter().filter(|entry| !entry.exists).take(3) {
            warnings.push(entry.resolved_path.display().to_string());
        }
    }
    // A large legacy route may repeat an unsupported command thousands of
    // times. Show each distinct diagnostic once with its first source line.
    let mut grouped = BTreeMap::new();
    for w in &index.warnings {
        let (_, count) = grouped
            .entry((&w.command, &w.message))
            .or_insert((w.line, 0));
        *count += 1;
    }
    let unsupported: Vec<_> = grouped
        .keys()
        .filter(|(_, msg)| msg.to_ascii_lowercase().contains("unsupported"))
        .map(|(command, _)| command)
        .collect();
    for ((command, message), (line, count)) in grouped.iter().take(16) {
        warnings.push(format!("L{line} · {command} · {message} (×{count})"));
    }
    let mut encoded = b"\xef\xbb\xbf".to_vec();
    encoded.extend_from_slice(csv.as_bytes());
    if let Some(path) = &destination {
        write_new(path, &encoded).with_context(|| path.display().to_string())?;
    }
    Ok(json!({
        "source": source, "path": destination, "dry_run": destination.is_none(),
        "source_encoding": decoded.encoding.label(), "output_encoding": "UTF-8 BOM",
        "length_m": index.extent().0, "stations": index.stations.len(),
        "commands": index.commands.len(), "assets": assets.len(), "missing_assets": missing,
        "warning_count": index.warnings.len() + missing + usize::from(moved), "warnings": warnings,
        "unsupported": unsupported, "preview": preview(&csv), "bytes": encoded.len(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bve_core::{encode_text, TextEncoding};

    const ROUTE: &str = "九廣東鐵\r\n[Object]\r\nFreeObj(3)=KCR\\sign.b3d\r\n[Railway]\r\n0\t@Sta(沙田,13.2930,13.3000)@FreeObj(0,3)\r\n25\t@Stop(0)\r\n100\t@Curve(450,0)\r\n";

    #[test]
    fn preview_and_export_a_legacy_big5_route() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("east.RW");
        let folder = temp.path().join("converted");
        fs::create_dir(&folder)?;
        let target = folder.join("east.csv");
        let bytes = encode_text(ROUTE, TextEncoding::Big5)?;
        fs::write(&source, &bytes)?;
        let plan = convert(&source, None)?;
        assert_eq!(plan["dry_run"], true);
        assert_eq!(plan["source_encoding"], "Big5-HKSCS");
        assert_eq!(plan["stations"], 1);
        assert_eq!(plan["length_m"], 100.0);
        assert_eq!(plan["assets"], 1);
        assert_eq!(plan["missing_assets"], 1);
        assert!(plan["preview"].as_str().is_some_and(|s| s.contains("沙田")));
        assert!(!target.exists());
        let report = convert(&source, Some(&target))?;
        assert_eq!(report["dry_run"], false);
        assert!(report["warnings"][0]
            .as_str()
            .is_some_and(|s| s.contains("Object, Sound")));
        assert_eq!(report["path"], json!(target));
        let output = fs::read(&target)?;
        assert!(output.starts_with(b"\xef\xbb\xbf"));
        let doc = RouteDocument::load(&target)?;
        assert_eq!(doc.index().stations.len(), 1);
        assert_eq!(doc.index().free_objects.len(), 1);
        assert_eq!(doc.index().stops.len(), 1);
        assert!(convert(&source, Some(&target)).is_err());
        assert_eq!(fs::read(target)?, output);
        assert_eq!(fs::read(source)?, bytes);
        Ok(())
    }

    #[test]
    fn reject_unrelated_text_and_non_csv_or_protected_destinations() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let src = temp.path().join("route.rw");
        fs::write(&src, "With Track\n0,.Curve 400\n")?;
        assert!(convert(&src, None).is_err());
        fs::write(&src, "[Object]\nGround(0)=grass.b3d\n[Railway]\n; empty\n")?;
        let empty = temp.path().join("empty.csv");
        assert!(convert(&src, Some(&empty)).is_err());
        assert!(!empty.exists());
        fs::write(&src, ROUTE)?;
        let protected = temp.path().join("UserData");
        fs::create_dir(&protected)?;
        for target in [
            src.clone(),
            temp.path().join("test.txt"),
            protected.join("test.csv"),
        ] {
            assert!(convert(&src, Some(&target)).is_err());
        }
        assert_eq!(fs::read_to_string(src)?, ROUTE);
        assert_eq!(fs::read_dir(protected)?.count(), 0);
        Ok(())
    }
}
