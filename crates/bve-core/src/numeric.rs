//! Numeric conversions for the semantic view only. CST spans always refer to source text.
use crate::{CoreError, Result};
use std::path::Path;

/// Per-expression conversion policy and diagnostics, shared by route and asset fields.
pub(crate) struct Source<'a> {
    pub path: &'a Path,
    pub line: usize,
    pub strict: bool,
    pub notes: Vec<String>,
}

impl<'a> Source<'a> {
    pub fn new(path: &'a Path, line: usize, strict: bool) -> Self {
        Self {
            path,
            line,
            strict,
            notes: Vec::new(),
        }
    }

    pub fn error(&self, message: impl Into<String>) -> CoreError {
        CoreError::syntax(self.path, self.line, message)
    }

    pub fn number(&mut self, text: &str, field: &str) -> Result<f64> {
        if let Ok(value) = text.trim().parse::<f64>() {
            if value.is_finite() {
                return Ok(value);
            }
            return Err(self.error(format!("{field} must be finite")));
        }
        if !self.strict {
            if let Some(value) = prefix(text, true) {
                self.notes
                    .push(format!("{field} interpreted as {value} from `{text}`"));
                return Ok(value);
            }
        }
        Err(self.error(format!("{field} is not a valid number: `{text}`")))
    }

    pub fn integer(&mut self, text: &str, field: &str) -> std::result::Result<i32, String> {
        let text = text.trim();
        if let Ok(value) = text.parse::<i32>() {
            return Ok(value);
        }
        if !self.strict {
            if let Some(value) =
                prefix(text, false).filter(|v| (i32::MIN as f64..=i32::MAX as f64).contains(v))
            {
                let rounded = value.round_ties_even() as i32;
                if value.fract() != 0.0 || text.parse::<f64>().is_err() {
                    self.notes
                        .push(format!("{field} interpreted as {rounded} from `{text}`"));
                }
                return Ok(rounded);
            }
        }
        Err(format!("{field} is not a valid 32-bit integer: `{text}`"))
    }
}

// OpenBveApi.Math.NumberFormats strips internal whitespace and takes the longest
// floating-point prefix. Scan once so a long junk suffix does not cost O(n²).
fn prefix(text: &str, dash: bool) -> Option<f64> {
    let mut compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if dash && compact.starts_with(['—', '–', '�']) {
        compact.replace_range(..3, "-");
    }
    let bytes = compact.as_bytes();
    let sign = |i| usize::from(matches!(bytes.get(i), Some(b'+' | b'-')));
    let digits = |i: usize| bytes[i..].iter().take_while(|b| b.is_ascii_digit()).count();
    let mut end = sign(0);
    end += digits(end);
    if bytes.get(end) == Some(&b'.') {
        end += 1;
        end += digits(end);
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let mut exponent = end + 1;
        exponent += sign(exponent);
        let count = digits(exponent);
        if count != 0 {
            end = exponent + count;
        }
    }
    compact[..end].parse::<f64>().ok().filter(|v| v.is_finite())
}
