//! Lossless, line-oriented concrete syntax tree for openBVE CSV/RW route files.
//!
//! Every physical line keeps its exact terminator, and every comma-separated
//! expression keeps its exact raw text, including leading/trailing whitespace.
//! Patches replace individual expression text or insert whole lines; untouched
//! bytes never pass through a formatter.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::encoding::{encode_text, EncodingError, TextEncoding};

/// Stable identifier of a source file held by a route document.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[repr(transparent)]
pub struct FileId(pub u32);

/// Stable identifier of a comma-separated CST expression.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[repr(transparent)]
pub struct CstNodeId(pub u64);

/// A byte span in a source file's current rendered UTF-8 text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Span {
    /// Owning file.
    pub file: FileId,
    /// Inclusive UTF-8 byte offset.
    pub start: usize,
    /// Exclusive UTF-8 byte offset.
    pub end: usize,
}

impl Span {
    /// Creates a span.
    #[must_use]
    pub const fn new(file: FileId, start: usize, end: usize) -> Self {
        Self { file, start, end }
    }

    /// Returns the span length in bytes.
    #[must_use]
    pub const fn len(self) -> usize {
        self.end.saturating_sub(self.start)
    }

    /// Returns whether the span is empty.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.start >= self.end
    }
}

/// Allocates document-unique CST identifiers.
#[derive(Debug, Default, Clone)]
pub(crate) struct IdAllocator {
    next_file: u32,
    next_node: u64,
}

impl IdAllocator {
    pub(crate) fn alloc_file(&mut self) -> FileId {
        let id = FileId(self.next_file);
        self.next_file = self.next_file.saturating_add(1);
        id
    }

    pub(crate) fn alloc_node(&mut self) -> CstNodeId {
        self.next_node = self.next_node.saturating_add(1);
        CstNodeId(self.next_node)
    }
}

/// One comma-separated expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CstExpr {
    id: CstNodeId,
    raw: String,
    span: Span,
}

impl CstExpr {
    /// Returns the stable node identifier.
    #[must_use]
    pub const fn id(&self) -> CstNodeId {
        self.id
    }

    /// Returns the exact expression text, excluding comma separators.
    #[must_use]
    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// Returns the expression's byte span in the rendered file.
    #[must_use]
    pub const fn span(&self) -> Span {
        self.span
    }
}

/// One physical source line: expressions joined by commas plus its exact line
/// terminator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CstLine {
    #[serde(default)]
    rw: bool,
    exprs: Vec<CstExpr>,
    terminator: String,
}

impl CstLine {
    /// Returns the line's expressions in source order.
    #[must_use]
    pub fn exprs(&self) -> &[CstExpr] {
        &self.exprs
    }

    /// Returns the line terminator (`"\r\n"`, `"\n"`, `"\r"`, or empty at EOF).
    #[must_use]
    pub fn terminator(&self) -> &str {
        &self.terminator
    }

    /// Returns the line content without its terminator.
    #[must_use]
    pub fn content(&self) -> String {
        let capacity = self
            .exprs
            .iter()
            .map(|expr| expr.raw.len())
            .sum::<usize>()
            .saturating_add(self.exprs.len().saturating_sub(1));
        let mut out = String::with_capacity(capacity);
        self.write_content(&mut out);
        out
    }

    fn write_content(&self, out: &mut String) {
        for (index, expr) in self.exprs.iter().enumerate() {
            if index > 0 && !self.rw {
                out.push(',');
            }
            out.push_str(&expr.raw);
        }
    }
}

/// A lossless concrete syntax tree for one route source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CstFile {
    id: FileId,
    path: PathBuf,
    encoding: TextEncoding,
    bom: bool,
    #[serde(default)]
    pub(crate) rw: bool,
    lines: Vec<CstLine>,
}

impl CstFile {
    pub(crate) fn parse(
        id: FileId,
        path: PathBuf,
        text: &str,
        encoding: TextEncoding,
        allocator: &mut IdAllocator,
    ) -> Self {
        let (had_bom, body) = match text.strip_prefix('\u{feff}') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let utf8_family = matches!(encoding, TextEncoding::Utf8 | TextEncoding::Utf8Bom);
        let bom = had_bom && utf8_family || encoding == TextEncoding::Utf8Bom;
        let encoding = if encoding == TextEncoding::Utf8 && had_bom {
            TextEncoding::Utf8Bom
        } else {
            encoding
        };

        let rw = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("rw"))
            && crate::rw::is_legacy(body);
        let mut lines = Vec::new();
        let mut rest = body;
        while !rest.is_empty() {
            let (content, terminator, consumed) = split_line(rest);
            let exprs = split_expressions(content, rw)
                .into_iter()
                .map(|raw| CstExpr {
                    id: allocator.alloc_node(),
                    raw: raw.to_owned(),
                    span: Span::default(),
                })
                .collect();
            lines.push(CstLine {
                rw,
                exprs,
                terminator: terminator.to_owned(),
            });
            rest = &rest[consumed..];
        }

        let mut file = Self {
            id,
            path,
            encoding,
            bom,
            rw,
            lines,
        };
        file.refresh_spans();
        file
    }

    /// Returns the file identifier.
    #[must_use]
    pub const fn id(&self) -> FileId {
        self.id
    }

    /// Returns the path associated with this source.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns the source encoding retained for lossless save and explicit
    /// UTF-8 export.
    #[must_use]
    pub const fn encoding(&self) -> TextEncoding {
        self.encoding
    }

    /// Returns whether the rendered file begins with a UTF-8 BOM.
    #[must_use]
    pub const fn has_bom(&self) -> bool {
        self.bom
    }

    /// Returns the physical lines.
    #[must_use]
    pub fn lines(&self) -> &[CstLine] {
        &self.lines
    }

    /// Returns the physical line at `index`.
    #[must_use]
    pub fn line(&self, index: usize) -> Option<&CstLine> {
        self.lines.get(index)
    }

    /// Returns the number of physical lines.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Renders the file exactly, including BOM, spacing, comments, and line
    /// terminators.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::with_capacity(self.rendered_len());
        if self.bom {
            out.push('\u{feff}');
        }
        for line in &self.lines {
            line.write_content(&mut out);
            out.push_str(&line.terminator);
        }
        out
    }

    /// Encodes [`CstFile::render`] in the file's original encoding.
    ///
    /// The rendered text keeps every authored character and line terminator,
    /// so an unmodified file round-trips to its original encoding. Characters
    /// introduced by an edit that the legacy codec cannot represent are
    /// reported via [`EncodingError::Unrepresentable`] rather than replaced.
    pub fn render_bytes(&self) -> Result<Vec<u8>, EncodingError> {
        encode_text(&self.render(), self.encoding)
    }

    /// Returns the rendered UTF-8 byte length.
    #[must_use]
    pub fn rendered_len(&self) -> usize {
        let lines = self
            .lines
            .iter()
            .map(|line| {
                line.exprs
                    .iter()
                    .map(|expr| expr.raw.len())
                    .sum::<usize>()
                    .saturating_add(if line.rw {
                        0
                    } else {
                        line.exprs.len().saturating_sub(1)
                    })
                    .saturating_add(line.terminator.len())
            })
            .sum::<usize>();
        lines.saturating_add(if self.bom { '\u{feff}'.len_utf8() } else { 0 })
    }

    /// Looks up an expression by node identifier.
    #[must_use]
    pub fn expr(&self, id: CstNodeId) -> Option<&CstExpr> {
        self.iter_exprs()
            .find(|(_, _, expr)| expr.id == id)
            .map(|(_, _, expr)| expr)
    }

    /// Locates an expression as `(line_index, expression_index)`.
    #[must_use]
    pub fn locate_expr(&self, id: CstNodeId) -> Option<(usize, usize)> {
        for (line_index, line) in self.lines.iter().enumerate() {
            if let Some(expr_index) = line.exprs.iter().position(|expr| expr.id == id) {
                return Some((line_index, expr_index));
            }
        }
        None
    }

    /// Returns the one-based physical line containing an expression.
    #[must_use]
    pub fn line_number_of_node(&self, id: CstNodeId) -> Option<usize> {
        self.locate_expr(id).map(|(line, _)| line + 1)
    }

    /// Iterates `(line_index, expr_index, &CstExpr)` in file order.
    pub fn iter_exprs(&self) -> impl Iterator<Item = (usize, usize, &CstExpr)> {
        self.lines
            .iter()
            .enumerate()
            .flat_map(|(line_index, line)| {
                line.exprs
                    .iter()
                    .enumerate()
                    .map(move |(expr_index, expr)| (line_index, expr_index, expr))
            })
    }

    /// Replaces the raw text of an expression and refreshes all spans.
    pub fn replace_expr_raw(&mut self, id: CstNodeId, raw: String) -> Option<()> {
        let (line_index, expr_index) = self.locate_expr(id)?;
        self.lines[line_index].exprs[expr_index].raw = raw;
        self.refresh_spans();
        Some(())
    }

    pub(crate) fn insert_after(
        &mut self,
        node: CstNodeId,
        raw: String,
        allocator: &mut IdAllocator,
    ) -> Option<()> {
        let (line, index) = self.locate_expr(node)?;
        self.lines[line].exprs.insert(
            index + 1,
            CstExpr {
                id: allocator.alloc_node(),
                raw,
                span: Span::default(),
            },
        );
        self.refresh_spans();
        Some(())
    }

    /// Removes an expression. If it was the line's only expression, the whole
    /// line and its terminator are removed; otherwise exactly one comma
    /// separator is removed with it. Returns the removed raw text.
    pub fn remove_expr(&mut self, id: CstNodeId) -> Option<String> {
        let (line_index, expr_index) = self.locate_expr(id)?;
        let removed = if self.lines[line_index].exprs.len() == 1 {
            let line = self.lines.remove(line_index);
            line.exprs
                .into_iter()
                .next()
                .map(|expr| expr.raw)
                .unwrap_or_default()
        } else {
            self.lines[line_index].exprs.remove(expr_index).raw
        };
        self.refresh_spans();
        Some(removed)
    }

    /// Inserts a physical line at `index`, splitting `content` into comma
    /// separated expressions and allocating fresh node identifiers.
    /// `terminator` is stored verbatim.
    pub(crate) fn insert_line(
        &mut self,
        index: usize,
        content: &str,
        terminator: &str,
        allocator: &mut IdAllocator,
    ) -> Vec<CstNodeId> {
        let exprs = split_expressions(content, self.rw)
            .into_iter()
            .map(|raw| CstExpr {
                id: allocator.alloc_node(),
                raw: raw.to_owned(),
                span: Span::default(),
            })
            .collect::<Vec<_>>();
        let ids = exprs.iter().map(|expr| expr.id).collect::<Vec<_>>();
        let at = index.min(self.lines.len());
        self.lines.insert(
            at,
            CstLine {
                rw: self.rw,
                exprs,
                terminator: terminator.to_owned(),
            },
        );
        self.refresh_spans();
        ids
    }

    /// Sets the terminator of the last line, if any. This is used only while
    /// appending a new line to a file that previously lacked a trailing
    /// newline.
    pub(crate) fn set_last_terminator(&mut self, terminator: &str) -> bool {
        let Some(line) = self.lines.last_mut() else {
            return false;
        };
        line.terminator = terminator.to_owned();
        self.refresh_spans();
        true
    }

    /// Removes a physical line and refreshes spans.
    pub(crate) fn remove_line(&mut self, index: usize) -> Option<CstLine> {
        if index >= self.lines.len() {
            return None;
        }
        let line = self.lines.remove(index);
        self.refresh_spans();
        Some(line)
    }

    /// Returns the most common non-empty line terminator, defaulting to LF.
    #[must_use]
    pub fn dominant_terminator(&self) -> &'static str {
        let mut crlf = 0usize;
        let mut lf = 0usize;
        let mut cr = 0usize;
        for line in &self.lines {
            match line.terminator.as_str() {
                "\r\n" => crlf += 1,
                "\n" => lf += 1,
                "\r" => cr += 1,
                _ => {}
            }
        }
        if crlf > 0 && crlf >= lf && crlf >= cr {
            "\r\n"
        } else if cr > lf && cr > 0 {
            "\r"
        } else {
            "\n"
        }
    }

    /// Recomputes spans from the current line/expression contents. All spans
    /// are byte offsets into [`CstFile::render`].
    pub(crate) fn refresh_spans(&mut self) {
        let file = self.id;
        let mut offset = if self.bom { '\u{feff}'.len_utf8() } else { 0 };
        for line in &mut self.lines {
            for (expr_index, expr) in line.exprs.iter_mut().enumerate() {
                if expr_index > 0 && !line.rw {
                    offset = offset.saturating_add(1);
                }
                let end = offset.saturating_add(expr.raw.len());
                expr.span = Span::new(file, offset, end);
                offset = end;
            }
            offset = offset.saturating_add(line.terminator.len());
        }
    }
}

fn split_line(text: &str) -> (&str, &str, usize) {
    let Some(index) = text.find(['\r', '\n']) else {
        return (text, "", text.len());
    };
    let bytes = text.as_bytes();
    let terminator_len = if bytes.get(index) == Some(&b'\r') && bytes.get(index + 1) == Some(&b'\n')
    {
        2
    } else {
        1
    };
    (
        &text[..index],
        &text[index..index + terminator_len],
        index + terminator_len,
    )
}

/// Splits a physical line into openBVE expressions. Commas inside parentheses
/// are part of the expression, not statement separators.
fn split_expressions(content: &str, rw: bool) -> Vec<&str> {
    if rw {
        return crate::rw::split_line(content);
    }
    let bytes = content.as_bytes();
    let mut expressions = Vec::new();
    let mut depth = 0_i32;
    let mut start = 0usize;
    for (index, byte) in bytes.iter().enumerate() {
        match byte {
            b'(' => depth = depth.saturating_add(1),
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                expressions.push(&content[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    expressions.push(&content[start..]);
    expressions
}
