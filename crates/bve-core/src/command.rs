//! Lightweight command-expression parsing and byte-accurate argument patching.
//!
//! This is deliberately not a full route-semantics parser: it only recognises
//! the simple `Name(args)` / `Name args` shape used by Track and Options
//! expressions, while retaining every byte outside the edited argument.

/// Byte range of one trimmed argument token inside an expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArgToken {
    /// Inclusive byte offset into the expression.
    pub start: usize,
    /// Exclusive byte offset into the expression.
    pub end: usize,
}

/// A parsed simple command expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    /// Command name exactly as written (including a leading `.` when present).
    pub name: String,
    /// Inclusive byte offset of the name in the expression.
    pub name_start: usize,
    /// Exclusive byte offset of the name in the expression.
    pub name_end: usize,
    /// Trimmed argument token ranges.
    pub args: Vec<ArgToken>,
    /// Start of the inner argument list (after `(` or following whitespace).
    pub args_start: Option<usize>,
    /// End of the inner argument list (before `)` or at trimmed expression end).
    pub args_end: Option<usize>,
    /// Whether the argument list is parenthesised.
    pub parenthesized: bool,
    /// First non-whitespace byte of the expression.
    pub core_start: usize,
    /// One past the last non-whitespace byte of the expression.
    pub core_end: usize,
}

impl Invocation {
    /// Returns the trimmed text of argument `index`, if present (possibly
    /// empty for an omitted slot such as `1;;3`).
    #[must_use]
    pub fn arg<'a>(&self, raw: &'a str, index: usize) -> Option<&'a str> {
        self.args
            .get(index)
            .map(|token| &raw[token.start..token.end])
    }
}

/// A standalone preprocessor directive expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directive {
    /// Lower-case directive name without the leading `$`.
    pub name: String,
    /// Raw inner argument text.
    pub argument: String,
    /// Trimmed text following the closing parenthesis (e.g. `= value`).
    pub trailing: String,
}

/// Parses the simple command form supported by `Track.*` commands. Commands
/// with indexed suffixes (e.g. `Signal(3).Load`) intentionally return `None`.
#[must_use]
pub fn parse_invocation(raw: &str) -> Option<Invocation> {
    let core_start = raw.len().saturating_sub(raw.trim_start().len());
    let core_end = raw.trim_end().len();
    if core_start >= core_end {
        return None;
    }

    let bytes = raw.as_bytes();
    let rw = bytes[core_start] == b'@';
    let name_start = if rw {
        core_start + 1 + gap_len(&raw[core_start + 1..core_end])
    } else {
        core_start
    };
    if name_start >= core_end {
        return None;
    }
    let first = bytes[name_start];
    if !(first.is_ascii_alphabetic() || first == b'.') {
        return None;
    }
    let mut name_end = name_start + 1;
    while name_end < core_end {
        let byte = bytes[name_end];
        if byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'.' {
            name_end += 1;
        } else {
            break;
        }
    }
    // Train.Timetable(3).Day and .Timetable(3).Night have an indexed head
    // followed by a filename argument, unlike a parenthesised function call.
    if raw[name_start..name_end]
        .to_ascii_lowercase()
        .ends_with("timetable")
        && bytes.get(name_end) == Some(&b'(')
    {
        let close = find_matching_paren(raw, name_end, core_end)?;
        let tail = &raw[close + 1..core_end];
        if tail.starts_with('.') {
            name_end = close
                + 1
                + tail
                    .bytes()
                    .take_while(|b| *b == b'.' || b.is_ascii_alphabetic())
                    .count();
        }
    }
    let raw_name = &raw[name_start..name_end];
    if raw_name == "." || raw_name.ends_with('.') {
        return None;
    }

    let mut after_ws = name_end + gap_len(&raw[name_end..core_end]);
    if bytes.get(after_ws) == Some(&b'=') {
        after_ws += 1;
        after_ws += gap_len(&raw[after_ws..core_end]);
    }
    let mut args = Vec::new();
    let mut args_start = None;
    let mut args_end = None;
    let mut parenthesized = false;

    if after_ws < core_end && bytes[after_ws] == b'(' {
        let close = find_matching_paren(raw, after_ws, core_end)?;
        if !raw[close + 1..core_end].trim().is_empty() {
            return None;
        }
        let inner_start = after_ws + 1;
        if !raw[inner_start..close].trim().is_empty() {
            args = split_arguments(raw, inner_start, close, rw);
        }
        args_start = Some(inner_start);
        args_end = Some(close);
        parenthesized = true;
    } else if after_ws < core_end {
        args = split_arguments(raw, after_ws, core_end, rw);
        args_start = Some(after_ws);
        args_end = Some(core_end);
    }

    Some(Invocation {
        name: raw_name.to_owned(),
        name_start,
        name_end,
        args,
        args_start,
        args_end,
        parenthesized,
        core_start,
        core_end,
    })
}

/// Parses a standalone `$Name(argument)` expression. Inline mixtures such as
/// `$Chr(13)$Chr(10)` yield a directive whose `trailing` is non-empty.
#[must_use]
pub fn parse_directive(raw: &str) -> Option<Directive> {
    let core = raw.trim();
    let rest = core.strip_prefix('$')?;
    let open = rest.find('(')?;
    let name = &rest[..open];
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return None;
    }
    let close = find_matching_paren(core, open + 1, core.len())?;
    Some(Directive {
        name: name.to_ascii_lowercase(),
        argument: core[open + 2..close].to_owned(),
        trailing: core[close + 1..].trim().to_owned(),
    })
}

/// Replaces argument `arg_index` while preserving the command name, all other
/// arguments, surrounding whitespace, and the chosen call style. Missing
/// trailing argument slots are inserted with empty `;` placeholders so
/// openBVE's default-value semantics are retained.
#[must_use]
pub fn replace_argument(
    raw: &str,
    invocation: &Invocation,
    arg_index: usize,
    value: &str,
) -> Option<String> {
    if let Some(token) = invocation.args.get(arg_index) {
        let mut out = String::with_capacity(raw.len().saturating_add(value.len()));
        out.push_str(&raw[..token.start]);
        out.push_str(value);
        out.push_str(&raw[token.end..]);
        return Some(out);
    }

    let separator = if raw.trim_start().starts_with('@') {
        ", "
    } else {
        "; "
    };
    let existing = invocation.args.len();
    let Some(args_end) = invocation.args_end else {
        let mut out = String::with_capacity(raw.len().saturating_add(value.len() + arg_index + 1));
        out.push_str(&raw[..invocation.core_end]);
        out.push(' ');
        for _ in 0..arg_index {
            out.push_str(separator);
        }
        out.push_str(value);
        out.push_str(&raw[invocation.core_end..]);
        return Some(out);
    };

    let mut out = String::with_capacity(raw.len().saturating_add(value.len() + arg_index + 1));
    out.push_str(&raw[..args_end]);
    if existing == 0 {
        for _ in 0..arg_index {
            out.push_str(separator);
        }
    } else {
        for _ in existing..=arg_index {
            out.push_str(separator);
        }
    }
    out.push_str(value);
    out.push_str(&raw[args_end..]);
    Some(out)
}

fn gap_len(text: &str) -> usize {
    text.len().saturating_sub(text.trim_start().len())
}

fn split_arguments(raw: &str, start: usize, end: usize, rw: bool) -> Vec<ArgToken> {
    let mut args = Vec::new();
    let mut depth = 0_i32;
    let mut segment_start = start;
    for (offset, ch) in raw[start..end].char_indices() {
        let index = start + offset;
        match ch {
            '(' => depth = depth.saturating_add(1),
            ')' => depth = depth.saturating_sub(1),
            ch if depth == 0 && (matches!(ch, ';' | '；') || (rw && ch == ',')) => {
                args.push(arg_token(raw, segment_start, index));
                segment_start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    args.push(arg_token(raw, segment_start, end));
    args
}

fn arg_token(raw: &str, start: usize, end: usize) -> ArgToken {
    let segment = &raw[start..end];
    let trimmed = segment.trim();
    if trimmed.is_empty() {
        ArgToken { start, end: start }
    } else {
        let leading = segment.len().saturating_sub(segment.trim_start().len());
        ArgToken {
            start: start + leading,
            end: start + leading + trimmed.len(),
        }
    }
}

fn find_matching_paren(raw: &str, open: usize, limit: usize) -> Option<usize> {
    let bytes = raw.as_bytes();
    if bytes.get(open) != Some(&b'(') {
        return None;
    }
    let mut depth = 0usize;
    let mut index = open;
    while index < limit {
        match bytes[index] {
            b'(' => depth = depth.checked_add(1)?,
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{parse_directive, parse_invocation, replace_argument};

    #[test]
    fn parses_parenthesised_and_space_calls() {
        let parenthesised = match parse_invocation("  Track.Curve(600; 50)  ") {
            Some(value) => value,
            None => panic!("parenthesised invocation should parse"),
        };
        assert_eq!(parenthesised.name, "Track.Curve");
        assert_eq!(
            parenthesised.arg("  Track.Curve(600; 50)  ", 0),
            Some("600")
        );
        assert_eq!(parenthesised.arg("  Track.Curve(600; 50)  ", 1), Some("50"));
        assert!(parenthesised.parenthesized);

        let spaced = match parse_invocation("Track.FreeObj 0; 2; ; 4") {
            Some(value) => value,
            None => panic!("space invocation should parse"),
        };
        assert_eq!(spaced.args.len(), 4);
        assert_eq!(spaced.arg("Track.FreeObj 0; 2; ; 4", 2), Some(""));
        assert_eq!(spaced.arg("Track.FreeObj 0; 2; ; 4", 3), Some("4"));
        assert!(!spaced.parenthesized);
        assert!(parse_invocation("Signal(3).Load foo").is_none());
    }

    #[test]
    fn replaces_existing_arguments_without_reformatting() {
        let raw = "Track.Curve( 600 ; 50 )";
        let invocation = match parse_invocation(raw) {
            Some(value) => value,
            None => panic!("invocation should parse"),
        };
        let replaced = replace_argument(raw, &invocation, 1, "75");
        assert_eq!(replaced.as_deref(), Some("Track.Curve( 600 ; 75 )"));

        let raw = "Track.FreeObj 0; 2; 3; 4; 5; 6; 7";
        let invocation = match parse_invocation(raw) {
            Some(value) => value,
            None => panic!("invocation should parse"),
        };
        let replaced = replace_argument(raw, &invocation, 2, "30");
        assert_eq!(
            replaced.as_deref(),
            Some("Track.FreeObj 0; 2; 30; 4; 5; 6; 7")
        );
    }

    #[test]
    fn appends_missing_slots_with_semicolon_placeholders() {
        let raw = "Track.FreeObj 0; 2";
        let invocation = match parse_invocation(raw) {
            Some(value) => value,
            None => panic!("invocation should parse"),
        };
        let replaced = replace_argument(raw, &invocation, 4, "30");
        assert_eq!(replaced.as_deref(), Some("Track.FreeObj 0; 2; ; ; 30"));

        let raw = "Track.Curve(;;)";
        let invocation = match parse_invocation(raw) {
            Some(value) => value,
            None => panic!("invocation should parse"),
        };
        let replaced = replace_argument(raw, &invocation, 2, "9");
        assert_eq!(replaced.as_deref(), Some("Track.Curve(;;9)"));
    }

    #[test]
    fn adds_an_argument_list_to_bare_commands() {
        let raw = "Track.Pitch";
        let invocation = match parse_invocation(raw) {
            Some(value) => value,
            None => panic!("invocation should parse"),
        };
        let replaced = replace_argument(raw, &invocation, 0, "15");
        assert_eq!(replaced.as_deref(), Some("Track.Pitch 15"));

        let raw = "Track.Pitch( )";
        let invocation = match parse_invocation(raw) {
            Some(value) => value,
            None => panic!("invocation should parse"),
        };
        let replaced = replace_argument(raw, &invocation, 0, "15");
        assert_eq!(replaced.as_deref(), Some("Track.Pitch( 15)"));
    }

    #[test]
    fn semicolons_inside_nested_directive_parentheses_are_not_argument_separators() {
        let raw = "Track.Curve(600; $Rnd(40; 60))";
        let invocation = match parse_invocation(raw) {
            Some(value) => value,
            None => panic!("invocation should parse"),
        };
        assert_eq!(invocation.args.len(), 2);
        assert_eq!(invocation.arg(raw, 1), Some("$Rnd(40; 60)"));
        let replaced = replace_argument(raw, &invocation, 1, "75");
        assert_eq!(replaced.as_deref(), Some("Track.Curve(600; 75)"));
        let replaced_first = replace_argument(raw, &invocation, 0, "500");
        assert_eq!(
            replaced_first.as_deref(),
            Some("Track.Curve(500; $Rnd(40; 60))")
        );
    }

    #[test]
    fn parses_preprocessor_directives_with_trailing_text() {
        let include = match parse_directive("  $Include(dir\\inc.csv; 50) ") {
            Some(value) => value,
            None => panic!("include should parse"),
        };
        assert_eq!(include.name, "include");
        assert_eq!(include.argument, "dir\\inc.csv; 50");
        assert!(include.trailing.is_empty());

        let assignment = match parse_directive("$Sub(2) = $Rnd(1; 3)") {
            Some(value) => value,
            None => panic!("assignment should parse"),
        };
        assert_eq!(assignment.name, "sub");
        assert_eq!(assignment.argument, "2");
        assert_eq!(assignment.trailing, "= $Rnd(1; 3)");

        let inline = match parse_directive("$Chr(13)$Chr(10)") {
            Some(value) => value,
            None => panic!("inline call should parse as a directive prefix"),
        };
        assert_eq!(inline.name, "chr");
        assert_eq!(inline.argument, "13");
        assert_eq!(inline.trailing, "$Chr(10)");
    }
}
