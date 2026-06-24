//! Compile-time diagnostics: phases, messages, and source rendering.
//!
//! A [`Diagnostic`] is produced by the lexer, parser, or semantic/lowering
//! pass. It carries the failing [`Span`], a phase, and a concise message.
//! Rendering maps the span to a one-based line/column and draws a caret under
//! the offending source, clamping any out-of-range span instead of panicking.

use crate::span::Span;
use std::fmt;

/// The compiler phase that produced a diagnostic.
///
/// Kept distinct so callers and tests can tell lexical, syntactic, semantic,
/// and internal/codegen failures apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    /// Tokenization failure (bad character, unterminated comment, oversized literal).
    Lexical,
    /// Grammar failure (unexpected token, trailing tokens, malformed construct).
    Parse,
    /// Name/type/shape failure discovered during semantic analysis.
    Semantic,
    /// Internal code-generation or invariant failure (should be unreachable for valid input).
    Codegen,
}

impl Phase {
    /// A short, stable lowercase label for the phase.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Phase::Lexical => "lexical error",
            Phase::Parse => "parse error",
            Phase::Semantic => "semantic error",
            Phase::Codegen => "internal error",
        }
    }
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// A source diagnostic: a located, categorized compile error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// The phase that produced the diagnostic.
    pub phase: Phase,
    /// A concise, substring-stable message.
    pub message: String,
    /// The source span the diagnostic points at.
    pub span: Span,
}

impl Diagnostic {
    /// Creates a diagnostic.
    #[must_use]
    pub fn new(phase: Phase, message: impl Into<String>, span: Span) -> Self {
        Self {
            phase,
            message: message.into(),
            span,
        }
    }

    /// Convenience constructor for a [`Phase::Lexical`] diagnostic.
    #[must_use]
    pub fn lexical(message: impl Into<String>, span: Span) -> Self {
        Self::new(Phase::Lexical, message, span)
    }

    /// Convenience constructor for a [`Phase::Parse`] diagnostic.
    #[must_use]
    pub fn parse(message: impl Into<String>, span: Span) -> Self {
        Self::new(Phase::Parse, message, span)
    }

    /// Convenience constructor for a [`Phase::Semantic`] diagnostic.
    #[must_use]
    pub fn semantic(message: impl Into<String>, span: Span) -> Self {
        Self::new(Phase::Semantic, message, span)
    }

    /// Renders the diagnostic against the given file name and source text.
    ///
    /// Produces a header line (`file:line:col: phase: message`) followed by the
    /// offending source line and a caret/underline. The span is clamped to the
    /// source length first, so an out-of-range span can never panic.
    #[must_use]
    pub fn render(&self, file: &str, source: &str) -> String {
        render_snippet(
            file,
            source,
            self.span,
            &self.phase.to_string(),
            &self.message,
        )
    }
}

/// Renders a located source snippet: `file:line:col: label: message` followed by
/// the offending source line and a caret/underline. The span is clamped to the
/// source length first, so an out-of-range span can never panic. Shared by
/// compile [`Diagnostic`]s and runtime traps.
#[must_use]
pub fn render_snippet(file: &str, source: &str, span: Span, label: &str, message: &str) -> String {
    let loc = LineCol::of(source, span.start);
    let mut out = format!("{file}:{}:{}: {label}: {message}", loc.line, loc.column);
    if let Some(line_text) = nth_line(source, loc.line) {
        out.push('\n');
        out.push_str(line_text);
        out.push('\n');
        out.push_str(&caret(source, span, loc));
    }
    out
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.phase, self.message)
    }
}

/// A one-based line and column derived from a byte offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineCol {
    /// One-based line number.
    pub line: usize,
    /// One-based column number (in bytes, which equals characters for ASCII).
    pub column: usize,
}

impl LineCol {
    /// Maps a byte `offset` into a one-based line/column.
    ///
    /// The offset is clamped to the source length so it is always valid.
    #[must_use]
    pub fn of(source: &str, offset: usize) -> Self {
        let offset = offset.min(source.len());
        let bytes = source.as_bytes();
        let mut line = 1usize;
        let mut col = 1usize;
        let mut i = 0usize;
        while i < offset {
            if bytes[i] == b'\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
            i += 1;
        }
        LineCol { line, column: col }
    }
}

/// Returns the text of the one-based `line` (without its newline), if present.
fn nth_line(source: &str, line: usize) -> Option<&str> {
    if line == 0 {
        return None;
    }
    source
        .split('\n')
        .nth(line - 1)
        .map(|l| l.trim_end_matches('\r'))
}

/// Builds a caret/underline string aligned under the diagnostic span.
fn caret(source: &str, span: Span, loc: LineCol) -> String {
    let span = span.clamp_to(source.len());
    let mut s = String::new();
    // Leading spaces up to the start column.
    for _ in 1..loc.column {
        s.push(' ');
    }
    // Underline the span within this line; at least one caret.
    let width = span.len().max(1);
    // Do not run the caret past the end of the rendered line.
    let line_remaining = nth_line(source, loc.line)
        .map(|l| l.len().saturating_sub(loc.column - 1))
        .unwrap_or(0)
        .max(1);
    let width = width.min(line_remaining);
    for i in 0..width {
        s.push(if i == 0 { '^' } else { '~' });
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_col_first_byte() {
        let lc = LineCol::of("abc", 0);
        assert_eq!(lc, LineCol { line: 1, column: 1 });
    }

    #[test]
    fn line_col_after_newline() {
        let lc = LineCol::of("ab\ncd", 3);
        assert_eq!(lc, LineCol { line: 2, column: 1 });
    }

    #[test]
    fn line_col_clamps_past_end() {
        let lc = LineCol::of("ab", 99);
        assert_eq!(lc.line, 1);
        assert_eq!(lc.column, 3);
    }

    #[test]
    fn empty_source_renders_without_panic() {
        let d = Diagnostic::parse("expected `int main()`", Span::eof(0));
        let r = d.render("empty.cpp", "");
        assert!(r.contains("empty.cpp:1:1"));
        assert!(r.contains("parse error"));
    }

    #[test]
    fn crlf_line_is_trimmed() {
        let src = "int main() {}\r\n";
        assert_eq!(nth_line(src, 1), Some("int main() {}"));
    }

    #[test]
    fn out_of_range_span_clamps() {
        let src = "ab";
        let d = Diagnostic::lexical("bad", Span::new(50, 60));
        // Must not panic; caret stays within the line.
        let r = d.render("x.cpp", src);
        assert!(r.contains("x.cpp:1:3"));
    }

    #[test]
    fn caret_points_at_span() {
        let src = "return 1 + 2;";
        let d = Diagnostic::semantic("here", Span::new(7, 8));
        let r = d.render("x.cpp", src);
        let caret_line = r.lines().last().unwrap();
        assert_eq!(caret_line, "       ^");
    }
}
