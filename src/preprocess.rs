//! Preprocessor: expands `#include` directives into a single combined source
//! and records a source map so later diagnostics and traps can be rendered
//! against the correct origin (the user file or a bundled header) with correct
//! line/column.
//!
//! Only `#include <name>` and `#include "name"` are supported in this version.
//! Any other `#` directive is rejected with a diagnostic. There are no macros,
//! `#define`s, or conditional compilation. `#include` resolves against the
//! bundled intrinsic prelude ([`crate::prelude`]); an unknown header is a
//! diagnostic, and include cycles are detected.

use crate::diagnostic::{self, Diagnostic, Phase};
use crate::span::Span;
use std::collections::HashSet;

/// The result of preprocessing: the combined source plus a map back to origins.
#[derive(Debug)]
pub struct Preprocessed {
    combined: String,
    map: SourceMap,
    headers: HashSet<String>,
}

impl Preprocessed {
    /// The combined source text that the lexer and parser consume. All spans
    /// produced downstream are offsets into this string.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.combined
    }

    /// Whether the named bundled header (e.g. `"iostream"`) was included.
    #[must_use]
    pub fn included(&self, name: &str) -> bool {
        self.headers.contains(name)
    }

    /// Renders a located message (a diagnostic or a runtime trap) by resolving
    /// the combined-source span back to its origin and drawing a caret.
    #[must_use]
    pub fn render_at(&self, span: Span, label: &str, message: &str) -> String {
        let (origin, local) = self.map.resolve(span.start);
        let local_span = Span::new(local, local.saturating_add(span.len()));
        diagnostic::render_snippet(&origin.label, &origin.text, local_span, label, message)
    }

    /// Renders a compile [`Diagnostic`] against its origin.
    #[must_use]
    pub fn render(&self, diag: &Diagnostic) -> String {
        self.render_at(diag.span, &diag.phase.to_string(), &diag.message)
    }
}

/// A source the combined text was assembled from: the user file or a header.
#[derive(Debug)]
struct Origin {
    label: String,
    text: String,
}

/// A contiguous run of combined text copied verbatim from one origin.
#[derive(Debug)]
struct Segment {
    combined_start: usize,
    combined_end: usize,
    origin: usize,
    origin_start: usize,
}

/// Maps combined-source byte offsets back to `(origin, origin-local offset)`.
#[derive(Debug)]
struct SourceMap {
    origins: Vec<Origin>,
    segments: Vec<Segment>,
}

impl SourceMap {
    /// Resolves a combined offset to its origin and the offset within that
    /// origin. Clamps to the last segment for out-of-range offsets so rendering
    /// never panics.
    fn resolve(&self, offset: usize) -> (&Origin, usize) {
        for seg in &self.segments {
            if offset >= seg.combined_start && offset < seg.combined_end {
                let local = seg.origin_start + (offset - seg.combined_start);
                return (&self.origins[seg.origin], local);
            }
        }
        if let Some(seg) = self.segments.last() {
            let local = seg.origin_start + (seg.combined_end - seg.combined_start);
            return (&self.origins[seg.origin], local);
        }
        (&self.origins[0], 0)
    }
}

/// The maximum nesting depth of `#include` expansion.
const MAX_INCLUDE_DEPTH: usize = 16;

/// Preprocesses `source` (labeled `file_label`) into a [`Preprocessed`] value.
///
/// Preprocess-time diagnostics (unknown header, unsupported directive, include
/// cycle) carry spans in the *user file's* coordinates and render against the
/// original `source`.
pub fn preprocess(file_label: &str, source: &str) -> Result<Preprocessed, Diagnostic> {
    let mut builder = Builder {
        origins: Vec::new(),
        segments: Vec::new(),
        combined: String::new(),
        headers: HashSet::new(),
    };
    let root = builder.add_origin(file_label, source);
    let mut stack = vec![root];
    builder.expand(root, &mut stack)?;
    Ok(Preprocessed {
        combined: builder.combined,
        map: SourceMap {
            origins: builder.origins,
            segments: builder.segments,
        },
        headers: builder.headers,
    })
}

struct Builder {
    origins: Vec<Origin>,
    segments: Vec<Segment>,
    combined: String,
    headers: HashSet<String>,
}

impl Builder {
    fn add_origin(&mut self, label: &str, text: &str) -> usize {
        let id = self.origins.len();
        self.origins.push(Origin {
            label: label.to_string(),
            text: text.to_string(),
        });
        id
    }

    /// Appends `[start, end)` of origin `id`'s text to the combined output as a
    /// single segment.
    fn emit(&mut self, id: usize, start: usize, end: usize) {
        if start >= end {
            return;
        }
        let text = self.origins[id].text[start..end].to_string();
        let combined_start = self.combined.len();
        self.combined.push_str(&text);
        self.segments.push(Segment {
            combined_start,
            combined_end: self.combined.len(),
            origin: id,
            origin_start: start,
        });
    }

    /// Expands origin `id`, copying non-directive runs verbatim and splicing in
    /// `#include` targets. `stack` holds the active include chain for cycle
    /// detection.
    fn expand(&mut self, id: usize, stack: &mut Vec<usize>) -> Result<(), Diagnostic> {
        if stack.len() > MAX_INCLUDE_DEPTH {
            return Err(Diagnostic::new(
                Phase::Lexical,
                format!("`#include` nesting exceeds the limit of {MAX_INCLUDE_DEPTH}"),
                Span::point(0),
            ));
        }
        let text = self.origins[id].text.clone();
        let bytes = text.as_bytes();
        let mut run_start = 0usize;
        let mut line_start = 0usize;

        loop {
            // Find the end of the current line (exclusive of '\n').
            let mut i = line_start;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            let line_end = i;
            let has_newline = i < bytes.len();
            let next_line = if has_newline { i + 1 } else { bytes.len() };

            match parse_directive(&text, line_start, line_end) {
                None => { /* ordinary line, stays part of the current run */ }
                Some(Ok(Directive::Include { name })) => {
                    self.emit(id, run_start, line_start);
                    self.include(&name, line_start, line_end, stack)?;
                    run_start = next_line;
                }
                Some(Err(diag)) => return Err(diag),
            }

            if !has_newline {
                break;
            }
            line_start = next_line;
        }
        self.emit(id, run_start, bytes.len());
        Ok(())
    }

    fn include(
        &mut self,
        name: &str,
        line_start: usize,
        line_end: usize,
        stack: &mut Vec<usize>,
    ) -> Result<(), Diagnostic> {
        let span = Span::new(line_start, line_end);
        let Some(header_text) = crate::prelude::lookup(name) else {
            return Err(Diagnostic::new(
                Phase::Lexical,
                format!("no bundled header named `{name}`"),
                span,
            ));
        };
        let label = format!("<{name}>");
        if stack.iter().any(|&oid| self.origins[oid].label == label) {
            return Err(Diagnostic::new(
                Phase::Lexical,
                format!("cyclic `#include` of `{name}`"),
                span,
            ));
        }
        self.headers.insert(name.to_string());
        let header_id = self.add_origin(&label, header_text);
        stack.push(header_id);
        self.expand(header_id, stack)?;
        stack.pop();
        Ok(())
    }
}

enum Directive {
    Include { name: String },
}

/// Parses a `#`-directive on the line `[line_start, line_end)`.
///
/// Returns `None` for a non-directive line, `Some(Ok(..))` for a valid
/// `#include`, and `Some(Err(..))` for an unsupported or malformed directive.
fn parse_directive(
    text: &str,
    line_start: usize,
    line_end: usize,
) -> Option<Result<Directive, Diagnostic>> {
    let line = &text[line_start..line_end];
    let trimmed = line.trim_start();
    if !trimmed.starts_with('#') {
        return None;
    }
    let span = Span::new(line_start, line_end);
    let rest = trimmed[1..].trim_start();

    // `include` must be a whole word (followed by space, `<`, `"`, or nothing).
    let after_include = rest
        .strip_prefix("include")
        .filter(|a| a.is_empty() || a.starts_with([' ', '\t', '<', '"']));

    if let Some(after) = after_include {
        match parse_include_target(after.trim()) {
            Some(name) => Some(Ok(Directive::Include { name })),
            None => Some(Err(Diagnostic::new(
                Phase::Lexical,
                "malformed `#include`: expected `<header>` or `\"header\"`",
                span,
            ))),
        }
    } else {
        let word = rest.split_whitespace().next().unwrap_or("");
        Some(Err(Diagnostic::new(
            Phase::Lexical,
            format!("unsupported preprocessor directive `#{word}`"),
            span,
        )))
    }
}

/// Parses an `#include` target into the header name, or `None` if malformed.
fn parse_include_target(s: &str) -> Option<String> {
    if let Some(rest) = s.strip_prefix('<') {
        let name = rest.split('>').next()?;
        Some(name.trim().to_string())
    } else if let Some(rest) = s.strip_prefix('"') {
        let name = rest.split('"').next()?;
        Some(name.trim().to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn combined(src: &str) -> String {
        preprocess("test.cpp", src)
            .expect("preprocess")
            .source()
            .to_string()
    }

    #[test]
    fn no_directives_is_identity() {
        let src = "int main() { return 0; }";
        assert_eq!(combined(src), src);
    }

    #[test]
    fn include_splices_header_and_drops_directive() {
        let out = combined("#include <iostream>\nint main() {}");
        // The directive line is gone; header comment is present before the code.
        assert!(!out.contains("#include"));
        assert!(out.contains("intrinsic prelude"));
        assert!(out.contains("int main() {}"));
    }

    #[test]
    fn unknown_header_is_error() {
        let err = preprocess("t.cpp", "#include <nope>\nint main(){}").unwrap_err();
        assert!(err.message.contains("no bundled header"));
        assert_eq!(err.phase, Phase::Lexical);
    }

    #[test]
    fn unsupported_directive_is_error() {
        let err = preprocess("t.cpp", "#define X 1\nint main(){}").unwrap_err();
        assert!(err.message.contains("unsupported preprocessor directive"));
    }

    #[test]
    fn malformed_include_is_error() {
        let err = preprocess("t.cpp", "#include iostream\nint main(){}").unwrap_err();
        assert!(err.message.contains("malformed"));
    }

    #[test]
    fn includes_x_is_not_include() {
        // `#includes` is an unsupported directive, not an include.
        let err = preprocess("t.cpp", "#includes <iostream>\nint main(){}").unwrap_err();
        assert!(err.message.contains("unsupported"));
    }

    #[test]
    fn diagnostic_after_include_maps_to_user_line() {
        // A semantic error on line 2 of the user file must render with the user
        // label and line 2, even though a header was spliced in before it.
        let pp = preprocess("user.cpp", "#include <iostream>\nint main() { return x; }")
            .expect("preprocess");
        // Find the offset of `x` in the combined source.
        let off = pp.source().find("return x").unwrap() + "return ".len();
        let rendered = pp.render_at(Span::new(off, off + 1), "semantic error", "use of `x`");
        assert!(rendered.contains("user.cpp:2:"), "got: {rendered}");
    }

    #[test]
    fn error_inside_header_uses_header_label() {
        // Resolve an offset that lands inside the spliced header text.
        let pp = preprocess("user.cpp", "#include <iostream>\nint main() {}").expect("pp");
        let off = pp.source().find("intrinsic").unwrap();
        let rendered = pp.render_at(Span::new(off, off + 1), "x", "y");
        assert!(rendered.contains("<iostream>:"), "got: {rendered}");
    }
}
