//! Tokens and keywords for the DefinedCXX MVP subset.

use crate::span::Span;

/// A lexical token: a kind plus the source span of its spelling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Token {
    /// What the token is.
    pub kind: TokenKind,
    /// Where the token's spelling appears in the source.
    pub span: Span,
}

impl Token {
    /// Creates a token.
    #[must_use]
    pub fn new(kind: TokenKind, span: Span) -> Self {
        Self { kind, span }
    }
}

/// The set of token kinds accepted by the MVP lexer.
///
/// Integer literals carry their parsed magnitude as an `i64` so that the value
/// `2147483648` (one past `i32::MAX`) can be represented and handled by the
/// documented unary-minus boundary rule. Oversized literals never reach this
/// enum; they are lexical errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    // Literals and identifiers.
    /// A decimal integer literal magnitude (always `>= 0`, `<= 2147483648`).
    Int(i64),
    /// A character literal, carrying its decoded byte value (`'a'`, `'\n'`).
    CharLit(i32),
    /// A string literal `"..."`; its decoded bytes are read from the span.
    StrLit,
    /// An identifier `[A-Za-z_][A-Za-z0-9_]*` that is not a keyword.
    Ident,

    // Keywords.
    /// `int`
    KwInt,
    /// `char`
    KwChar,
    /// `void`
    KwVoid,
    /// `return`
    KwReturn,
    /// `if`
    KwIf,
    /// `else`
    KwElse,
    /// `while`
    KwWhile,
    /// `true`
    KwTrue,
    /// `false`
    KwFalse,

    // Punctuation.
    /// `(`
    LParen,
    /// `)`
    RParen,
    /// `{`
    LBrace,
    /// `}`
    RBrace,
    /// `[`
    LBracket,
    /// `]`
    RBracket,
    /// `;`
    Semicolon,
    /// `,`
    Comma,

    // Operators.
    /// `=`
    Assign,
    /// `+`
    Plus,
    /// `-`
    Minus,
    /// `*`
    Star,
    /// `/`
    Slash,
    /// `%`
    Percent,
    /// `!`
    Bang,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
    /// `==`
    EqEq,
    /// `!=`
    Ne,
    /// `&&`
    AmpAmp,
    /// `||`
    PipePipe,
    /// `<<` (stream output operator)
    Shl,
    /// `::` (scope resolution, e.g. `std::cout`)
    ColonColon,

    /// Synthetic end-of-input marker with a zero-width span.
    Eof,
}

impl TokenKind {
    /// Returns the keyword token kind for an identifier spelling, if any.
    #[must_use]
    pub fn keyword(text: &str) -> Option<TokenKind> {
        Some(match text {
            "int" => TokenKind::KwInt,
            "char" => TokenKind::KwChar,
            "void" => TokenKind::KwVoid,
            "return" => TokenKind::KwReturn,
            "if" => TokenKind::KwIf,
            "else" => TokenKind::KwElse,
            "while" => TokenKind::KwWhile,
            "true" => TokenKind::KwTrue,
            "false" => TokenKind::KwFalse,
            _ => return None,
        })
    }

    /// A short human-readable description used in parser diagnostics.
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            TokenKind::Int(_) => "integer literal",
            TokenKind::CharLit(_) => "character literal",
            TokenKind::StrLit => "string literal",
            TokenKind::Ident => "identifier",
            TokenKind::KwInt => "`int`",
            TokenKind::KwChar => "`char`",
            TokenKind::KwVoid => "`void`",
            TokenKind::KwReturn => "`return`",
            TokenKind::KwIf => "`if`",
            TokenKind::KwElse => "`else`",
            TokenKind::KwWhile => "`while`",
            TokenKind::KwTrue => "`true`",
            TokenKind::KwFalse => "`false`",
            TokenKind::LParen => "`(`",
            TokenKind::RParen => "`)`",
            TokenKind::LBrace => "`{`",
            TokenKind::RBrace => "`}`",
            TokenKind::LBracket => "`[`",
            TokenKind::RBracket => "`]`",
            TokenKind::Semicolon => "`;`",
            TokenKind::Comma => "`,`",
            TokenKind::Assign => "`=`",
            TokenKind::Plus => "`+`",
            TokenKind::Minus => "`-`",
            TokenKind::Star => "`*`",
            TokenKind::Slash => "`/`",
            TokenKind::Percent => "`%`",
            TokenKind::Bang => "`!`",
            TokenKind::Lt => "`<`",
            TokenKind::Le => "`<=`",
            TokenKind::Gt => "`>`",
            TokenKind::Ge => "`>=`",
            TokenKind::EqEq => "`==`",
            TokenKind::Ne => "`!=`",
            TokenKind::AmpAmp => "`&&`",
            TokenKind::PipePipe => "`||`",
            TokenKind::Shl => "`<<`",
            TokenKind::ColonColon => "`::`",
            TokenKind::Eof => "end of input",
        }
    }
}
