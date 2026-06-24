//! ASCII tokenizer for the DefinedCXX MVP subset.
//!
//! The lexer is a single forward pass over the source bytes. It never indexes
//! outside the source. Decimal literals are accumulated with checked arithmetic
//! into an `i64`; the maximum accepted magnitude is `2147483648`, exactly one
//! past `i32::MAX`, which the parser/compiler accept only as the operand of
//! unary `-`. Any larger magnitude is a lexical diagnostic, never a wrapping
//! value.

use crate::diagnostic::Diagnostic;
use crate::span::Span;
use crate::token::{Token, TokenKind};

/// The largest integer-literal magnitude the lexer will accept.
///
/// This is `-i32::MIN`; the value `2147483648` is only legal as the operand of
/// unary `-` (producing `-2147483648`), which the compiler enforces.
pub const MAX_INT_LITERAL: i64 = 2_147_483_648;

/// Tokenizes the entire source, returning tokens followed by a single
/// [`TokenKind::Eof`], or the first lexical [`Diagnostic`].
pub fn tokenize(source: &str) -> Result<Vec<Token>, Diagnostic> {
    Lexer::new(source).run()
}

struct Lexer<'a> {
    src: &'a [u8],
    pos: usize,
}

impl<'a> Lexer<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            src: source.as_bytes(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn peek_next(&self) -> Option<u8> {
        self.src.get(self.pos + 1).copied()
    }

    fn span_from(&self, start: usize) -> Span {
        Span::new(start, self.pos)
    }

    fn run(mut self) -> Result<Vec<Token>, Diagnostic> {
        let mut tokens = Vec::new();
        loop {
            self.skip_trivia()?;
            let start = self.pos;
            let Some(b) = self.peek() else {
                tokens.push(Token::new(TokenKind::Eof, Span::eof(self.src.len())));
                return Ok(tokens);
            };
            let kind = match b {
                b'0'..=b'9' => self.lex_number(start)?,
                b'A'..=b'Z' | b'a'..=b'z' | b'_' => self.lex_ident(start),
                b'\'' => self.lex_char(start)?,
                b'"' => self.lex_string(start)?,
                _ => self.lex_punct(start, b)?,
            };
            tokens.push(Token::new(kind, self.span_from(start)));
        }
    }

    /// Skips ASCII whitespace and comments. Returns a diagnostic for an
    /// unterminated block comment.
    fn skip_trivia(&mut self) -> Result<(), Diagnostic> {
        loop {
            match self.peek() {
                Some(b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c) => {
                    self.pos += 1;
                }
                Some(b'/') if self.peek_next() == Some(b'/') => {
                    self.pos += 2;
                    while let Some(c) = self.peek() {
                        if c == b'\n' {
                            break;
                        }
                        self.pos += 1;
                    }
                }
                Some(b'/') if self.peek_next() == Some(b'*') => {
                    let start = self.pos;
                    self.pos += 2;
                    loop {
                        match self.peek() {
                            Some(b'*') if self.peek_next() == Some(b'/') => {
                                self.pos += 2;
                                break;
                            }
                            Some(_) => self.pos += 1,
                            None => {
                                return Err(Diagnostic::lexical(
                                    "unterminated block comment",
                                    Span::new(start, self.src.len()),
                                ));
                            }
                        }
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn lex_number(&mut self, start: usize) -> Result<TokenKind, Diagnostic> {
        let mut value: i64 = 0;
        while let Some(c @ b'0'..=b'9') = self.peek() {
            self.pos += 1;
            let digit = i64::from(c - b'0');
            value = match value.checked_mul(10).and_then(|v| v.checked_add(digit)) {
                Some(v) if v <= MAX_INT_LITERAL => v,
                _ => {
                    // Consume any remaining digits so the span covers the whole literal.
                    while let Some(b'0'..=b'9') = self.peek() {
                        self.pos += 1;
                    }
                    return Err(Diagnostic::lexical(
                        "integer literal exceeds the supported range",
                        self.span_from(start),
                    ));
                }
            };
        }
        // Reject identifiers immediately following digits (e.g. `12ab`).
        if let Some(b'A'..=b'Z' | b'a'..=b'z' | b'_') = self.peek() {
            while let Some(b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_') = self.peek() {
                self.pos += 1;
            }
            return Err(Diagnostic::lexical(
                "invalid digit in integer literal",
                self.span_from(start),
            ));
        }
        Ok(TokenKind::Int(value))
    }

    fn lex_ident(&mut self, start: usize) -> TokenKind {
        while let Some(b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_') = self.peek() {
            self.pos += 1;
        }
        // Source is ASCII in the identifier range, so this slice is valid UTF-8.
        let text = std::str::from_utf8(&self.src[start..self.pos]).unwrap_or("");
        TokenKind::keyword(text).unwrap_or(TokenKind::Ident)
    }

    /// Scans from just after an opening quote up to and including the matching
    /// closing `quote`, handling `\`-escapes. A newline or EOF first is an
    /// unterminated-literal error.
    fn scan_quoted(&mut self, start: usize, quote: u8) -> Result<(), Diagnostic> {
        loop {
            match self.peek() {
                None | Some(b'\n') => {
                    return Err(Diagnostic::lexical(
                        "unterminated character or string literal",
                        Span::new(start, self.pos),
                    ));
                }
                Some(b'\\') => {
                    self.pos += 1;
                    if self.peek().is_none() {
                        return Err(Diagnostic::lexical(
                            "unterminated character or string literal",
                            Span::new(start, self.pos),
                        ));
                    }
                    self.pos += 1;
                }
                Some(c) if c == quote => {
                    self.pos += 1;
                    return Ok(());
                }
                Some(_) => self.pos += 1,
            }
        }
    }

    fn lex_char(&mut self, start: usize) -> Result<TokenKind, Diagnostic> {
        self.pos += 1; // opening `'`
        self.scan_quoted(start, b'\'')?;
        let spelling = std::str::from_utf8(&self.src[start..self.pos]).unwrap_or("");
        decode_char_literal(spelling)
            .map(TokenKind::CharLit)
            .map_err(|(off, msg)| Diagnostic::lexical(msg, self.escape_span(start, off)))
    }

    fn lex_string(&mut self, start: usize) -> Result<TokenKind, Diagnostic> {
        self.pos += 1; // opening `"`
        self.scan_quoted(start, b'"')?;
        let spelling = std::str::from_utf8(&self.src[start..self.pos]).unwrap_or("");
        // Validate now; the parser re-decodes the bytes from the same span.
        decode_string_literal(spelling)
            .map(|_| TokenKind::StrLit)
            .map_err(|(off, msg)| Diagnostic::lexical(msg, self.escape_span(start, off)))
    }

    /// A one-byte span at `start + off`, clamped into the literal.
    fn escape_span(&self, start: usize, off: usize) -> Span {
        let at = (start + off).min(self.pos);
        Span::new(at, (at + 1).min(self.pos.max(at)))
    }

    fn lex_punct(&mut self, start: usize, b: u8) -> Result<TokenKind, Diagnostic> {
        // Single-character punctuation and two-character operators.
        let kind = match b {
            b'(' => single(self, TokenKind::LParen),
            b')' => single(self, TokenKind::RParen),
            b'{' => single(self, TokenKind::LBrace),
            b'}' => single(self, TokenKind::RBrace),
            b'[' => single(self, TokenKind::LBracket),
            b']' => single(self, TokenKind::RBracket),
            b';' => single(self, TokenKind::Semicolon),
            b',' => single(self, TokenKind::Comma),
            b'+' => single(self, TokenKind::Plus),
            b'-' => single(self, TokenKind::Minus),
            b'*' => single(self, TokenKind::Star),
            b'/' => single(self, TokenKind::Slash),
            b'%' => single(self, TokenKind::Percent),
            b'=' => self.one_or_two(b'=', TokenKind::EqEq, TokenKind::Assign),
            b'!' => self.one_or_two(b'=', TokenKind::Ne, TokenKind::Bang),
            b'<' => self.lex_lt(),
            b'>' => self.one_or_two(b'=', TokenKind::Ge, TokenKind::Gt),
            b'&' => self.pair_only(b'&', TokenKind::AmpAmp, start)?,
            b'|' => self.pair_only(b'|', TokenKind::PipePipe, start)?,
            b':' => self.pair_only(b':', TokenKind::ColonColon, start)?,
            _ => {
                self.pos += 1;
                return Err(Diagnostic::lexical(
                    format!("unsupported character `{}`", display_byte(b)),
                    self.span_from(start),
                ));
            }
        };
        Ok(kind)
    }

    /// Lexes `<`, `<=`, or `<<` starting at the current `<`.
    fn lex_lt(&mut self) -> TokenKind {
        self.pos += 1;
        match self.peek() {
            Some(b'=') => {
                self.pos += 1;
                TokenKind::Le
            }
            Some(b'<') => {
                self.pos += 1;
                TokenKind::Shl
            }
            _ => TokenKind::Lt,
        }
    }

    /// Lexes a two-character operator where the second char is required
    /// (`&&`, `||`, `::`). A lone `&`, `|`, or `:` is unsupported in the MVP.
    fn pair_only(
        &mut self,
        second: u8,
        both: TokenKind,
        start: usize,
    ) -> Result<TokenKind, Diagnostic> {
        self.pos += 1;
        if self.peek() == Some(second) {
            self.pos += 1;
            Ok(both)
        } else {
            Err(Diagnostic::lexical(
                format!("unsupported character `{}`", display_byte(self.src[start])),
                self.span_from(start),
            ))
        }
    }

    /// Lexes either a two-character operator (`first` followed by `second`) or
    /// the single-character fallback.
    fn one_or_two(&mut self, second: u8, two: TokenKind, one: TokenKind) -> TokenKind {
        self.pos += 1;
        if self.peek() == Some(second) {
            self.pos += 1;
            two
        } else {
            one
        }
    }
}

fn single(lexer: &mut Lexer<'_>, kind: TokenKind) -> TokenKind {
    lexer.pos += 1;
    kind
}

fn display_byte(b: u8) -> String {
    if b.is_ascii_graphic() {
        (b as char).to_string()
    } else {
        format!("\\x{b:02x}")
    }
}

/// Decodes the escapes in `s` (the bytes between quotes) into raw bytes.
///
/// `base` is the offset of `s` within the surrounding literal, used to report
/// error positions. Supports `\n \t \r \\ \" \' \0`.
fn decode_escapes(s: &str, base: usize) -> Result<Vec<u8>, (usize, String)> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 1;
            let Some(&e) = bytes.get(i) else {
                return Err((base + i, "trailing `\\` in literal".to_string()));
            };
            let decoded = match e {
                b'n' => b'\n',
                b't' => b'\t',
                b'r' => b'\r',
                b'\\' => b'\\',
                b'\'' => b'\'',
                b'"' => b'"',
                b'0' => 0,
                _ => return Err((base + i, format!("unknown escape `\\{}`", e as char))),
            };
            out.push(decoded);
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Ok(out)
}

/// Decodes a character literal spelling (including the surrounding `'`) into its
/// signed byte value, or an `(offset, message)` error.
pub(crate) fn decode_char_literal(spelling: &str) -> Result<i32, (usize, String)> {
    // `scan_quoted` guarantees an opening and a closing quote.
    let content = &spelling[1..spelling.len() - 1];
    let bytes = decode_escapes(content, 1)?;
    match bytes.len() {
        0 => Err((0, "empty character literal".to_string())),
        1 => Ok(i32::from(bytes[0] as i8)),
        _ => Err((
            1,
            "character literal must contain exactly one character".to_string(),
        )),
    }
}

/// Decodes a string-literal spelling (including the surrounding `"`) into its
/// bytes, or an `(offset, message)` error.
pub(crate) fn decode_string_literal(spelling: &str) -> Result<Vec<u8>, (usize, String)> {
    let content = &spelling[1..spelling.len() - 1];
    decode_escapes(content, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        tokenize(src).unwrap().into_iter().map(|t| t.kind).collect()
    }

    #[test]
    fn empty_source_is_just_eof() {
        assert_eq!(kinds(""), vec![TokenKind::Eof]);
    }

    #[test]
    fn keywords_and_idents() {
        assert_eq!(
            kinds("int x return"),
            vec![
                TokenKind::KwInt,
                TokenKind::Ident,
                TokenKind::KwReturn,
                TokenKind::Eof
            ]
        );
    }

    #[test]
    fn two_char_operators() {
        assert_eq!(
            kinds("== != <= >= && ||"),
            vec![
                TokenKind::EqEq,
                TokenKind::Ne,
                TokenKind::Le,
                TokenKind::Ge,
                TokenKind::AmpAmp,
                TokenKind::PipePipe,
                TokenKind::Eof
            ]
        );
    }

    #[test]
    fn assign_vs_equality() {
        assert_eq!(
            kinds("= =="),
            vec![TokenKind::Assign, TokenKind::EqEq, TokenKind::Eof]
        );
    }

    #[test]
    fn slash_is_division_outside_comments() {
        assert_eq!(
            kinds("1 / 2"),
            vec![
                TokenKind::Int(1),
                TokenKind::Slash,
                TokenKind::Int(2),
                TokenKind::Eof
            ]
        );
    }

    #[test]
    fn line_comment_consumed() {
        assert_eq!(
            kinds("1 // hello\n2"),
            vec![TokenKind::Int(1), TokenKind::Int(2), TokenKind::Eof]
        );
    }

    #[test]
    fn block_comment_consumed() {
        assert_eq!(kinds("/* a */ 7"), vec![TokenKind::Int(7), TokenKind::Eof]);
    }

    #[test]
    fn unterminated_block_comment_errs() {
        let err = tokenize("/* nope").unwrap_err();
        assert!(err.message.contains("unterminated"));
    }

    #[test]
    fn max_literal_accepted() {
        assert_eq!(
            kinds("2147483648"),
            vec![TokenKind::Int(2_147_483_648), TokenKind::Eof]
        );
    }

    #[test]
    fn oversized_literal_rejected() {
        let err = tokenize("2147483649").unwrap_err();
        assert!(err.message.contains("range"));
        let err = tokenize("99999999999999").unwrap_err();
        assert!(err.message.contains("range"));
    }

    #[test]
    fn unsupported_char_rejected() {
        let err = tokenize("@").unwrap_err();
        assert!(err.message.contains("unsupported character"));
    }

    #[test]
    fn lone_ampersand_rejected() {
        assert!(tokenize("1 & 2").is_err());
    }

    #[test]
    fn digit_followed_by_letter_rejected() {
        assert!(tokenize("12ab").is_err());
    }

    #[test]
    fn spans_point_at_spelling() {
        let toks = tokenize("  42").unwrap();
        assert_eq!(toks[0].span, Span::new(2, 4));
    }

    #[test]
    fn char_literals() {
        assert_eq!(kinds("'a'"), vec![TokenKind::CharLit(97), TokenKind::Eof]);
        assert_eq!(kinds("'\\n'"), vec![TokenKind::CharLit(10), TokenKind::Eof]);
        assert_eq!(kinds("'\\0'"), vec![TokenKind::CharLit(0), TokenKind::Eof]);
        assert_eq!(kinds("'\\''"), vec![TokenKind::CharLit(39), TokenKind::Eof]);
    }

    #[test]
    fn bad_char_literals_rejected() {
        assert!(tokenize("''").is_err()); // empty
        assert!(tokenize("'ab'").is_err()); // too many
        assert!(tokenize("'\\q'").is_err()); // unknown escape
        assert!(tokenize("'a").is_err()); // unterminated
    }

    #[test]
    fn string_literals_lex_and_decode() {
        assert_eq!(kinds("\"hi\""), vec![TokenKind::StrLit, TokenKind::Eof]);
        assert_eq!(
            decode_string_literal("\"a\\n\\tb\"").unwrap(),
            vec![b'a', b'\n', b'\t', b'b']
        );
        assert_eq!(
            decode_string_literal("\"\\\"quoted\\\"\"").unwrap(),
            b"\"quoted\"".to_vec()
        );
    }

    #[test]
    fn unterminated_string_rejected() {
        assert!(tokenize("\"oops").is_err());
        assert!(tokenize("\"line\nbreak\"").is_err());
    }
}
