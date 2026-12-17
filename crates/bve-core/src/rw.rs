//! Legacy openBVE RW sections and command syntax. The semantic index and
//! explicit CSV conversion share this projection. The RW CST retains the
//! original spellings, delimiters, comments and encoding for in-place edits.

use crate::command::parse_invocation;

/// BVE RW measures from the ballast bed, CSV from the rail head.
pub const RAIL_HEIGHT: f64 = 0.3;

/// Whether a decoded route has an RW track section.
#[must_use]
pub fn is_legacy(source: &str) -> bool {
    source
        .trim_start_matches('\u{feff}')
        .split(['\n', '\r'])
        .any(|line| {
            let header = line.split(';').next().unwrap_or_default().trim();
            header.eq_ignore_ascii_case("[Railway]") || header.eq_ignore_ascii_case("[Track]")
        })
}

/// The command owns its @ prefix, so removing or relocating an expression
/// never changes the spacing or spelling of its neighbours.
pub(crate) fn split_line(line: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    for (i, ch) in line.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            '@' | ';' if depth == 0 => {
                if i > start {
                    parts.push(&line[start..i]);
                }
                start = i;
                if ch == ';' {
                    break;
                }
            }
            _ => {}
        }
    }
    parts.push(&line[start..]);
    parts
}

#[derive(Default)]
pub(crate) struct Section(Option<&'static str>);

impl Section {
    pub(crate) fn expression(&mut self, raw: &str, unit: f64) -> String {
        let text = raw.trim();
        if text.is_empty() || text.starts_with([';', '$']) {
            return text.to_owned();
        }
        if let Some(header) = text.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
            self.0 = match header.trim().to_ascii_lowercase().as_str() {
                "route" => Some("Route"),
                "train" => Some("Train"),
                "object" | "structure" => Some("Structure"),
                "texture" => Some("Texture"),
                "options" => Some("Options"),
                "cycle" => Some("Cycle"),
                "signal" => Some("Signal"),
                "railway" | "track" => Some("Track"),
                _ => None,
            };
            return self
                .0
                .map_or_else(|| format!("; {text}"), |s| format!("With {s}"));
        }
        let Some(section) = self.0 else {
            return format!("; {text}");
        };
        if section == "Track" {
            let Some(command) = text.strip_prefix('@') else {
                return text.to_owned();
            };
            let cmd = format!(".{}", command.trim_start().replace(',', ";"));
            if let Some(call) = parse_invocation(&cmd) {
                if call.name.eq_ignore_ascii_case(".Height") {
                    // openBVE applies its 30 cm ballast offset in metres after
                    // converting the length. Adjust the least significant unit.
                    let value = call.arg(&cmd, 0).unwrap_or("0").trim();
                    let (prefix, last) = value.rsplit_once(':').map_or(("", value), |(_, tail)| {
                        (&value[..value.len() - tail.len()], tail)
                    });
                    if let Ok(h) = last.trim().parse::<f64>() {
                        return format!(".Height {prefix}{}", h + RAIL_HEIGHT / unit);
                    }
                }
                if call.name.eq_ignore_ascii_case(".Form") {
                    let side = match call.arg(&cmd, 1) {
                        Some("-9") => Some("L"),
                        Some("9") => Some("R"),
                        Some(v) if v.eq_ignore_ascii_case("9X") => Some("9"),
                        _ => None,
                    };
                    if let Some(side) = side {
                        return crate::command::replace_argument(&cmd, &call, 1, side)
                            .unwrap_or(cmd);
                    }
                }
            }
            return cmd;
        }
        let Some((key, value)) = text.split_once('=') else {
            return format!("; {text}");
        };
        let key = key.trim().replace(',', ";");
        let value = value.trim().replace(',', "$Chr(44)");
        match (section, key.to_ascii_lowercase().as_str()) {
            ("Train", "file") => format!("Train.Folder {value}"),
            ("Train", "gauge") => format!("Route.Gauge {value}"),
            ("Signal", _) => format!("Signal({key}) {value}"),
            ("Cycle", _) if key.parse::<u32>().is_ok() => {
                format!("Cycle.Ground({key}) {}", value.replace("$Chr(44)", ";"))
            }
            ("Route" | "Options" | "Train", _) => {
                format!("{section}.{key} {}", value.replace("$Chr(44)", ";"))
            }
            _ => format!("{section}.{key} {value}"),
        }
    }
}

/// Convert decoded legacy RW text to CSV route syntax without filesystem I/O.
/// Non-RW input is returned unchanged. Unsupported track commands pass
/// through in CSV notation. Descriptive prose is retained as comments.
#[must_use]
pub fn to_csv(source: &str) -> String {
    if !is_legacy(source) {
        return source.to_owned();
    }
    let mut output = String::with_capacity(source.len());
    let mut section = Section::default();
    let mut track_start = None;
    let mut unit = 1.0;
    let mut zero = true;
    let mut ground_zero = false;
    let mut initial_ground = false;
    let mut initial_height = false;
    for line in source
        .trim_start_matches('\u{feff}')
        .split_inclusive(['\r', '\n'])
    {
        let body = line.trim_end_matches(['\r', '\n']);
        let mut join = false;
        for part in split_line(body) {
            let token = section.expression(part, unit);
            if section.0 == Some("Options") {
                if let Some((name, values)) = token.split_once(char::is_whitespace) {
                    if name.eq_ignore_ascii_case("Options.UnitOfLength") {
                        if let Some(scale) = values
                            .rsplit(';')
                            .next()
                            .and_then(|v| v.trim().parse::<f64>().ok())
                            .filter(|v| v.is_finite() && *v > 0.)
                        {
                            unit = scale;
                        }
                    }
                }
            }
            if token.is_empty() {
                continue;
            }
            if token == "With Track" && track_start.is_none() {
                track_start = Some(output.len() + token.len());
            } else if section.0 == Some("Track") {
                if let Ok(pos) = token.parse::<f64>() {
                    zero = pos == 0.;
                } else if zero {
                    let name = token.split(['(', ' ', '\t']).next().unwrap_or_default();
                    initial_ground |= name.eq_ignore_ascii_case(".Ground");
                    initial_height |= name.eq_ignore_ascii_case(".Height");
                }
            } else if section.0 == Some("Structure") {
                ground_zero |= token
                    .split_whitespace()
                    .next()
                    .is_some_and(|v| v.eq_ignore_ascii_case("Structure.Ground(0)"));
            }
            if join {
                output.push_str(", ");
            }
            if token.starts_with(';') {
                // A comma in an RW comment must not start a CSV command.
                output.push_str(&token.replace(',', ",;"));
            } else {
                output.push_str(&token);
            }
            join = true;
        }
        output.push_str(&line[body.len()..]);
    }
    if let Some(at) = track_start {
        let height = format!(".Height {}", RAIL_HEIGHT / unit);
        let mut defaults = Vec::new();
        if !initial_height {
            defaults.push(height.as_str());
        }
        if ground_zero && !initial_ground {
            defaults.push(".Ground 0");
        }
        if !defaults.is_empty() {
            let newline = if source.contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            output.insert_str(at, &format!("{newline}0, {}", defaults.join(", ")));
        }
    }
    output
}

/// Convert a new track placement to native RW notation. Existing raw RW
/// commands retain their syntax on relocation.
pub(crate) fn track_line(position: &str, command: &str, unit: f64) -> Option<String> {
    let cmd = command.trim();
    if cmd.starts_with('@') {
        return Some(format!("{position}\t{cmd}"));
    }
    let call = parse_invocation(cmd)?;
    let name = call.name.rsplit('.').next()?;
    let mut args = call
        .args
        .iter()
        .enumerate()
        .map(|(i, _)| call.arg(cmd, i).unwrap_or_default())
        .collect::<Vec<_>>();
    let native_height;
    if name.eq_ignore_ascii_case("Height") {
        native_height =
            (args.first()?.trim().parse::<f64>().ok()? - RAIL_HEIGHT / unit).to_string();
        args[0] = &native_height;
    }
    if name.eq_ignore_ascii_case("Form") && args.get(1) == Some(&"9") {
        args[1] = "9X";
    }
    Some(format!("{position}\t@{name}({})", args.join(",")))
}

/// Insert a global declaration into its native section, before the first
/// track position. Never put a CSV declaration in the RW description.
pub(crate) fn insert_global(
    file: &mut crate::CstFile,
    allocator: &mut crate::cst::IdAllocator,
    command: &str,
) -> Option<()> {
    let (head, values) = command.trim().split_once(char::is_whitespace)?;
    let (namespace, key) = head.split_once('.')?;
    let (section, key) = match (namespace, key) {
        ("Structure", key) => ("Object", key),
        ("Train", "Folder") => ("Train", "File"),
        ("Route", key) | ("Train", key) | ("Options", key) => (namespace, key),
        _ => return None,
    };
    let mut start = None;
    let mut track = None;
    for (i, line) in file.lines().iter().enumerate() {
        let Some(header) = line
            .exprs()
            .first()
            .and_then(|expr| expr.raw().trim().strip_prefix('['))
            .and_then(|v| v.strip_suffix(']'))
        else {
            continue;
        };
        if header.eq_ignore_ascii_case(section) {
            start = Some(i + 1);
        }
        if header.eq_ignore_ascii_case("Railway") || header.eq_ignore_ascii_case("Track") {
            track = Some(i);
            break;
        }
    }
    let term = file.dominant_terminator();
    let line = if let Some(start) = start {
        start
    } else {
        let at = track?;
        file.insert_line(at, &format!("[{section}]"), term, allocator);
        at + 1
    };
    let entry = format!(
        "{}={}",
        key.replace(';', ","),
        values.trim().replace(';', ",")
    );
    file.insert_line(line, &entry, term, allocator);
    Some(())
}
