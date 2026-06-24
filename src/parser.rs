//! Recursive-descent parser for the DefinedCXX MVP subset.
//!
//! The parser accepts exactly one translation unit, `int main() { ... }`, and
//! rejects any trailing tokens. It owns syntax only: it may build a
//! syntactically valid variable or array access before name resolution, but it
//! performs no semantic checks. One function per precedence level implements the
//! conventional C++ ordering; binary operators are left-associative and unary
//! operators are right-associative. `else` binds to the nearest unmatched `if`.

use crate::ast::{
    BinOp, Expr, ExprKind, Function, LValue, Param, Program, Stmt, StmtKind, Type, UnOp,
};
use crate::diagnostic::Diagnostic;
use crate::span::Span;
use crate::token::{Token, TokenKind};

/// Parses a token stream into a [`Program`], or returns the first parse
/// [`Diagnostic`].
pub fn parse(source: &str, tokens: &[Token]) -> Result<Program, Diagnostic> {
    Parser {
        source,
        tokens,
        pos: 0,
    }
    .parse_program()
}

struct Parser<'a> {
    source: &'a str,
    tokens: &'a [Token],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Token {
        // The lexer always terminates the stream with `Eof`, so indexing the
        // last token is safe; fall back defensively without panicking.
        self.tokens
            .get(self.pos)
            .copied()
            .unwrap_or_else(|| Token::new(TokenKind::Eof, Span::eof(self.source.len())))
    }

    fn kind(&self) -> TokenKind {
        self.peek().kind
    }

    fn span(&self) -> Span {
        self.peek().span
    }

    fn at(&self, kind: TokenKind) -> bool {
        self.kind() == kind
    }

    fn bump(&mut self) -> Token {
        let t = self.peek();
        if self.pos < self.tokens.len() {
            self.pos += 1;
        }
        t
    }

    fn text(&self, span: Span) -> &'a str {
        let span = span.clamp_to(self.source.len());
        &self.source[span.start..span.end]
    }

    fn expect(&mut self, kind: TokenKind, what: &str) -> Result<Token, Diagnostic> {
        if self.at(kind) {
            Ok(self.bump())
        } else {
            Err(Diagnostic::parse(
                format!("expected {what}, found {}", self.kind().describe()),
                self.span(),
            ))
        }
    }

    fn parse_program(&mut self) -> Result<Program, Diagnostic> {
        let start = self.span();
        let mut functions = Vec::new();
        while !self.at(TokenKind::Eof) {
            functions.push(self.parse_function()?);
        }
        if functions.is_empty() {
            return Err(Diagnostic::parse(
                "expected at least one function definition such as `int main() { ... }`",
                start,
            ));
        }
        let end = self.span();
        Ok(Program {
            functions,
            span: start.join(end),
        })
    }

    /// Parses one type keyword (`int`, `char`, or `void`).
    fn parse_type(&mut self) -> Result<Type, Diagnostic> {
        match self.kind() {
            TokenKind::KwInt => {
                self.bump();
                Ok(Type::Int)
            }
            TokenKind::KwChar => {
                self.bump();
                Ok(Type::Char)
            }
            TokenKind::KwVoid => {
                self.bump();
                Ok(Type::Void)
            }
            other => Err(Diagnostic::parse(
                format!(
                    "expected a type (`int`, `char`, or `void`), found {}",
                    other.describe()
                ),
                self.span(),
            )),
        }
    }

    /// Parses a function definition (`... { ... }`) or prototype (`... ;`).
    fn parse_function(&mut self) -> Result<Function, Diagnostic> {
        let start = self.span();
        let ret = self.parse_type()?;
        let name_tok = self.expect(TokenKind::Ident, "a function name")?;
        let name = self.text(name_tok.span).to_string();
        self.expect(TokenKind::LParen, "`(`")?;
        let params = self.parse_params()?;
        self.expect(TokenKind::RParen, "`)`")?;

        if self.at(TokenKind::Semicolon) {
            let semi = self.bump().span;
            return Ok(Function {
                ret,
                name,
                name_span: name_tok.span,
                params,
                body: None,
                span: start.join(semi),
            });
        }
        let open = self.expect(TokenKind::LBrace, "`{` or `;`")?;
        let (body, close) = self.parse_block_rest(open.span)?;
        Ok(Function {
            ret,
            name,
            name_span: name_tok.span,
            params,
            body: Some(body),
            span: start.join(close),
        })
    }

    /// Parses a (possibly empty) parameter list. `(void)` denotes no parameters.
    fn parse_params(&mut self) -> Result<Vec<Param>, Diagnostic> {
        let mut params = Vec::new();
        if self.at(TokenKind::RParen) {
            return Ok(params);
        }
        loop {
            let ty_span = self.span();
            let ty = self.parse_type()?;
            if ty == Type::Void {
                if params.is_empty() && self.at(TokenKind::RParen) {
                    return Ok(params); // `(void)` == no parameters
                }
                return Err(Diagnostic::parse(
                    "`void` is not a valid parameter type",
                    ty_span,
                ));
            }
            let name_tok = self.expect(TokenKind::Ident, "a parameter name")?;
            params.push(Param {
                ty,
                name: self.text(name_tok.span).to_string(),
                name_span: name_tok.span,
            });
            if self.at(TokenKind::Comma) {
                self.bump();
            } else {
                break;
            }
        }
        Ok(params)
    }

    /// Parses statements up to and including the closing `}`, given the span of
    /// the already-consumed `{`. Returns the statements and the `}` span.
    fn parse_block_rest(&mut self, open: Span) -> Result<(Vec<Stmt>, Span), Diagnostic> {
        let mut stmts = Vec::new();
        loop {
            if self.at(TokenKind::RBrace) {
                let close = self.bump().span;
                return Ok((stmts, close));
            }
            if self.at(TokenKind::Eof) {
                return Err(Diagnostic::parse(
                    "unterminated block: expected `}`",
                    Span::new(open.start, self.span().end),
                ));
            }
            stmts.push(self.parse_stmt()?);
        }
    }

    fn parse_stmt(&mut self) -> Result<Stmt, Diagnostic> {
        match self.kind() {
            TokenKind::LBrace => self.parse_block(),
            TokenKind::KwInt | TokenKind::KwChar => self.parse_declaration(),
            TokenKind::KwReturn => self.parse_return(),
            TokenKind::KwIf => self.parse_if(),
            TokenKind::KwWhile => self.parse_while(),
            TokenKind::Semicolon => {
                let span = self.bump().span;
                Ok(Stmt::new(StmtKind::Empty, span))
            }
            _ => self.parse_assign_or_expr(),
        }
    }

    fn parse_block(&mut self) -> Result<Stmt, Diagnostic> {
        let open = self.bump().span;
        let (stmts, close) = self.parse_block_rest(open)?;
        Ok(Stmt::new(StmtKind::Block(stmts), open.join(close)))
    }

    fn parse_declaration(&mut self) -> Result<Stmt, Diagnostic> {
        let kw = self.span();
        let ty = self.parse_type()?; // `int` or `char`
        let name_tok = self.expect(TokenKind::Ident, "an identifier")?;
        let name = self.text(name_tok.span).to_string();

        if self.at(TokenKind::LBracket) {
            // Only `int` arrays are supported in this version.
            if ty != Type::Int {
                return Err(Diagnostic::semantic(
                    "only `int` arrays are supported",
                    name_tok.span,
                ));
            }
            self.bump();
            let len_tok = self.peek();
            let TokenKind::Int(len) = len_tok.kind else {
                return Err(Diagnostic::parse(
                    format!(
                        "expected an array length, found {}",
                        len_tok.kind.describe()
                    ),
                    len_tok.span,
                ));
            };
            self.bump();
            self.expect(TokenKind::RBracket, "`]`")?;
            let init = if self.at(TokenKind::Assign) {
                self.bump();
                Some(self.parse_array_initializer()?)
            } else {
                None
            };
            let semi = self.expect(TokenKind::Semicolon, "`;`")?;
            return Ok(Stmt::new(
                StmtKind::DeclArray {
                    name,
                    name_span: name_tok.span,
                    len,
                    len_span: len_tok.span,
                    init,
                },
                kw.join(semi.span),
            ));
        }

        let init = if self.at(TokenKind::Assign) {
            self.bump();
            if self.at(TokenKind::LBrace) {
                return Err(Diagnostic::semantic(
                    "a scalar cannot use a braced initializer",
                    self.span(),
                ));
            }
            Some(self.parse_expr()?)
        } else if self.at(TokenKind::LBrace) {
            return Err(Diagnostic::semantic(
                "a scalar cannot use a braced initializer",
                self.span(),
            ));
        } else {
            None
        };
        let semi = self.expect(TokenKind::Semicolon, "`;`")?;
        Ok(Stmt::new(
            StmtKind::DeclScalar {
                ty,
                name,
                name_span: name_tok.span,
                init,
            },
            kw.join(semi.span),
        ))
    }

    /// Parses `{ (expr (, expr)* ,?)? }` for an array initializer.
    fn parse_array_initializer(&mut self) -> Result<Vec<Expr>, Diagnostic> {
        if self.at(TokenKind::LBrace) {
            self.bump();
        } else {
            return Err(Diagnostic::semantic(
                "an array initializer must be a braced list `{ ... }`",
                self.span(),
            ));
        }
        let mut elems = Vec::new();
        if self.at(TokenKind::RBrace) {
            self.bump();
            return Ok(elems);
        }
        loop {
            elems.push(self.parse_expr()?);
            if self.at(TokenKind::Comma) {
                self.bump();
                // Trailing comma: `{1, 2,}` is accepted.
                if self.at(TokenKind::RBrace) {
                    self.bump();
                    return Ok(elems);
                }
            } else {
                self.expect(TokenKind::RBrace, "`,` or `}`")?;
                return Ok(elems);
            }
        }
    }

    /// Parses a (possibly empty) comma-separated argument list, stopping at the
    /// closing `)` (which the caller consumes).
    fn parse_call_args(&mut self) -> Result<Vec<Expr>, Diagnostic> {
        let mut args = Vec::new();
        if self.at(TokenKind::RParen) {
            return Ok(args);
        }
        loop {
            args.push(self.parse_expr()?);
            if self.at(TokenKind::Comma) {
                self.bump();
            } else {
                break;
            }
        }
        Ok(args)
    }

    fn parse_return(&mut self) -> Result<Stmt, Diagnostic> {
        let kw = self.bump().span;
        if self.at(TokenKind::Semicolon) {
            let semi = self.bump().span;
            return Ok(Stmt::new(StmtKind::Return(None), kw.join(semi)));
        }
        let value = self.parse_expr()?;
        let semi = self.expect(TokenKind::Semicolon, "`;`")?;
        Ok(Stmt::new(StmtKind::Return(Some(value)), kw.join(semi.span)))
    }

    fn parse_if(&mut self) -> Result<Stmt, Diagnostic> {
        let kw = self.bump().span;
        self.expect(TokenKind::LParen, "`(`")?;
        let cond = self.parse_expr()?;
        self.expect(TokenKind::RParen, "`)`")?;
        let then_branch = Box::new(self.parse_stmt()?);
        // `else` binds to the nearest unmatched `if`: greedily consume it here.
        let (else_branch, end) = if self.at(TokenKind::KwElse) {
            self.bump();
            let e = self.parse_stmt()?;
            let span = e.span;
            (Some(Box::new(e)), span)
        } else {
            (None, then_branch.span)
        };
        Ok(Stmt::new(
            StmtKind::If {
                cond,
                then_branch,
                else_branch,
            },
            kw.join(end),
        ))
    }

    fn parse_while(&mut self) -> Result<Stmt, Diagnostic> {
        let kw = self.bump().span;
        self.expect(TokenKind::LParen, "`(`")?;
        let cond = self.parse_expr()?;
        self.expect(TokenKind::RParen, "`)`")?;
        let body = self.parse_stmt()?;
        let span = kw.join(body.span);
        Ok(Stmt::new(
            StmtKind::While {
                cond,
                body: Box::new(body),
            },
            span,
        ))
    }

    /// Parses an expression statement, promoting it to an assignment when a
    /// single `=` follows a valid lvalue. `==` is never treated as assignment
    /// because it is consumed inside the equality level of `parse_expr`.
    fn parse_assign_or_expr(&mut self) -> Result<Stmt, Diagnostic> {
        let expr = self.parse_expr()?;
        if self.at(TokenKind::Assign) {
            self.bump();
            let target = lvalue_of(&expr)?;
            let value = self.parse_expr()?;
            let semi = self.expect(TokenKind::Semicolon, "`;`")?;
            let span = expr.span.join(semi.span);
            Ok(Stmt::new(StmtKind::Assign { target, value }, span))
        } else {
            let semi = self.expect(TokenKind::Semicolon, "`;`")?;
            let span = expr.span.join(semi.span);
            Ok(Stmt::new(StmtKind::Expr(expr), span))
        }
    }

    // --- Expression precedence ladder ---

    fn parse_expr(&mut self) -> Result<Expr, Diagnostic> {
        self.logical_or()
    }

    fn logical_or(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.logical_and()?;
        while self.at(TokenKind::PipePipe) {
            self.bump();
            let rhs = self.logical_and()?;
            lhs = binary(BinOp::Or, lhs, rhs);
        }
        Ok(lhs)
    }

    fn logical_and(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.equality()?;
        while self.at(TokenKind::AmpAmp) {
            self.bump();
            let rhs = self.equality()?;
            lhs = binary(BinOp::And, lhs, rhs);
        }
        Ok(lhs)
    }

    fn equality(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.relational()?;
        loop {
            let op = match self.kind() {
                TokenKind::EqEq => BinOp::Eq,
                TokenKind::Ne => BinOp::Ne,
                _ => break,
            };
            self.bump();
            let rhs = self.relational()?;
            lhs = binary(op, lhs, rhs);
        }
        Ok(lhs)
    }

    fn relational(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.shift()?;
        loop {
            let op = match self.kind() {
                TokenKind::Lt => BinOp::Lt,
                TokenKind::Le => BinOp::Le,
                TokenKind::Gt => BinOp::Gt,
                TokenKind::Ge => BinOp::Ge,
                _ => break,
            };
            self.bump();
            let rhs = self.shift()?;
            lhs = binary(op, lhs, rhs);
        }
        Ok(lhs)
    }

    /// Shift level: `<<` (stream output). Sits between relational and additive,
    /// matching C++ precedence; left-associative.
    fn shift(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.additive()?;
        while self.at(TokenKind::Shl) {
            self.bump();
            let rhs = self.additive()?;
            lhs = binary(BinOp::Shl, lhs, rhs);
        }
        Ok(lhs)
    }

    fn additive(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.multiplicative()?;
        loop {
            let op = match self.kind() {
                TokenKind::Plus => BinOp::Add,
                TokenKind::Minus => BinOp::Sub,
                _ => break,
            };
            self.bump();
            let rhs = self.multiplicative()?;
            lhs = binary(op, lhs, rhs);
        }
        Ok(lhs)
    }

    fn multiplicative(&mut self) -> Result<Expr, Diagnostic> {
        let mut lhs = self.unary()?;
        loop {
            let op = match self.kind() {
                TokenKind::Star => BinOp::Mul,
                TokenKind::Slash => BinOp::Div,
                TokenKind::Percent => BinOp::Rem,
                _ => break,
            };
            self.bump();
            let rhs = self.unary()?;
            lhs = binary(op, lhs, rhs);
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> Result<Expr, Diagnostic> {
        let op = match self.kind() {
            TokenKind::Plus => UnOp::Pos,
            TokenKind::Minus => UnOp::Neg,
            TokenKind::Bang => UnOp::Not,
            _ => return self.primary(),
        };
        let op_span = self.bump().span;
        let operand = self.unary()?;
        let span = op_span.join(operand.span);
        Ok(Expr::new(
            ExprKind::Unary {
                op,
                operand: Box::new(operand),
            },
            span,
        ))
    }

    fn primary(&mut self) -> Result<Expr, Diagnostic> {
        let tok = self.peek();
        match tok.kind {
            TokenKind::Int(v) => {
                self.bump();
                Ok(Expr::new(ExprKind::Int(v), tok.span))
            }
            TokenKind::CharLit(v) => {
                self.bump();
                Ok(Expr::new(ExprKind::Char(v), tok.span))
            }
            TokenKind::StrLit => {
                self.bump();
                // The lexer already validated the literal; decode its bytes.
                let bytes = crate::lexer::decode_string_literal(self.text(tok.span))
                    .map_err(|(_, msg)| Diagnostic::parse(msg, tok.span))?;
                Ok(Expr::new(ExprKind::Str(bytes), tok.span))
            }
            TokenKind::KwTrue => {
                self.bump();
                Ok(Expr::new(ExprKind::Bool(true), tok.span))
            }
            TokenKind::KwFalse => {
                self.bump();
                Ok(Expr::new(ExprKind::Bool(false), tok.span))
            }
            TokenKind::Ident => {
                self.bump();
                let name = self.text(tok.span).to_string();
                if self.at(TokenKind::ColonColon) {
                    self.bump();
                    let member = self.expect(TokenKind::Ident, "a name after `::`")?;
                    return Ok(Expr::new(
                        ExprKind::Qualified {
                            namespace: name,
                            name: self.text(member.span).to_string(),
                        },
                        tok.span.join(member.span),
                    ));
                }
                if self.at(TokenKind::LBracket) {
                    self.bump();
                    let index = self.parse_expr()?;
                    let close = self.expect(TokenKind::RBracket, "`]`")?;
                    Ok(Expr::new(
                        ExprKind::Index {
                            name,
                            index: Box::new(index),
                        },
                        tok.span.join(close.span),
                    ))
                } else if self.at(TokenKind::LParen) {
                    self.bump();
                    let args = self.parse_call_args()?;
                    let close = self.expect(TokenKind::RParen, "`)`")?;
                    Ok(Expr::new(
                        ExprKind::Call { name, args },
                        tok.span.join(close.span),
                    ))
                } else {
                    Ok(Expr::new(ExprKind::Var(name), tok.span))
                }
            }
            TokenKind::LParen => {
                self.bump();
                let inner = self.parse_expr()?;
                self.expect(TokenKind::RParen, "`)`")?;
                Ok(inner)
            }
            _ => Err(Diagnostic::parse(
                format!("expected an expression, found {}", tok.kind.describe()),
                tok.span,
            )),
        }
    }
}

fn binary(op: BinOp, lhs: Expr, rhs: Expr) -> Expr {
    let span = lhs.span.join(rhs.span);
    Expr::new(
        ExprKind::Binary {
            op,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        },
        span,
    )
}

/// Converts a parsed expression into an assignment target, or rejects it.
fn lvalue_of(expr: &Expr) -> Result<LValue, Diagnostic> {
    match &expr.kind {
        ExprKind::Var(name) => Ok(LValue::Scalar {
            name: name.clone(),
            span: expr.span,
        }),
        ExprKind::Index { name, index } => Ok(LValue::Index {
            name: name.clone(),
            name_span: expr.span,
            index: (**index).clone(),
        }),
        _ => Err(Diagnostic::parse(
            "invalid assignment target; expected a variable or array element",
            expr.span,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::tokenize;

    fn parse_ok(src: &str) -> Program {
        let toks = tokenize(src).expect("lex");
        parse(src, &toks).expect("parse")
    }

    fn parse_err(src: &str) -> Diagnostic {
        let toks = tokenize(src).expect("lex");
        parse(src, &toks).expect_err("expected parse error")
    }

    /// The body statements of the first function in a parsed program.
    fn body(src: &str) -> Vec<Stmt> {
        parse_ok(src)
            .functions
            .remove(0)
            .body
            .expect("function body")
    }

    #[test]
    fn empty_main_returns_empty_body() {
        assert!(body("int main() {}").is_empty());
    }

    #[test]
    fn empty_file_is_parse_error() {
        let d = parse_err("");
        assert_eq!(d.phase, crate::diagnostic::Phase::Parse);
    }

    #[test]
    fn multiple_functions_parse() {
        let p =
            parse_ok("int add(int a, int b) { return a + b; } int main() { return add(1, 2); }");
        assert_eq!(p.functions.len(), 2);
        assert_eq!(p.functions[0].name, "add");
        assert_eq!(p.functions[0].params.len(), 2);
    }

    #[test]
    fn prototype_has_no_body() {
        let p = parse_ok("int f(int x); int main() {}");
        assert!(p.functions[0].body.is_none());
    }

    #[test]
    fn void_function_and_void_params() {
        let p = parse_ok("void f(void) { return; } int main() {}");
        assert_eq!(p.functions[0].ret, Type::Void);
        assert!(p.functions[0].params.is_empty());
    }

    #[test]
    fn void_param_with_name_rejected() {
        let _ = parse_err("int f(void x) { return 0; } int main() {}");
    }

    #[test]
    fn trailing_tokens_rejected() {
        // A stray `;` at top level is not a function.
        let _ = parse_err("int main() {} ;");
    }

    #[test]
    fn missing_semicolon_rejected() {
        let _ = parse_err("int main() { return 1 }");
    }

    #[test]
    fn call_expression_parses() {
        let stmts = body("int main() { return f(1, 2 + 3); }");
        let StmtKind::Return(Some(e)) = &stmts[0].kind else {
            panic!()
        };
        let ExprKind::Call { name, args } = &e.kind else {
            panic!()
        };
        assert_eq!(name, "f");
        assert_eq!(args.len(), 2);
    }

    #[test]
    fn bare_return_parses() {
        let stmts = body("void f() { return; }\nint main() {}");
        assert!(matches!(stmts[0].kind, StmtKind::Return(None)));
    }

    #[test]
    fn precedence_mul_before_add() {
        let stmts = body("int main() { return 2 + 3 * 4; }");
        let StmtKind::Return(Some(e)) = &stmts[0].kind else {
            panic!()
        };
        let ExprKind::Binary { op, .. } = &e.kind else {
            panic!()
        };
        assert_eq!(*op, BinOp::Add);
    }

    #[test]
    fn left_associativity() {
        let stmts = body("int main() { return 10 - 2 - 3; }");
        let StmtKind::Return(Some(e)) = &stmts[0].kind else {
            panic!()
        };
        let ExprKind::Binary { op, rhs, .. } = &e.kind else {
            panic!()
        };
        assert_eq!(*op, BinOp::Sub);
        assert_eq!(rhs.kind, ExprKind::Int(3));
    }

    #[test]
    fn assignment_vs_equality() {
        let assign = body("int main() { int x; x = 1; }");
        assert!(matches!(assign[1].kind, StmtKind::Assign { .. }));
        let expr = body("int main() { int x; x == 1; }");
        assert!(matches!(expr[1].kind, StmtKind::Expr(_)));
    }

    #[test]
    fn array_index_assignment() {
        let stmts = body("int main() { int a[3]; a[1] = 5; }");
        assert!(matches!(stmts[1].kind, StmtKind::Assign { .. }));
    }

    #[test]
    fn dangling_else_binds_nearest_if() {
        let stmts = body("int main() { if (1) if (0) return 1; else return 2; }");
        let StmtKind::If { else_branch, .. } = &stmts[0].kind else {
            panic!()
        };
        assert!(else_branch.is_none());
    }

    #[test]
    fn trailing_comma_in_array_initializer() {
        let stmts = body("int main() { int a[3] = {1, 2, 3,}; }");
        let StmtKind::DeclArray { init: Some(e), .. } = &stmts[0].kind else {
            panic!()
        };
        assert_eq!(e.len(), 3);
    }

    #[test]
    fn scalar_braced_initializer_rejected() {
        let _ = parse_err("int main() { int x = {1}; }");
    }

    #[test]
    fn array_non_braced_initializer_rejected() {
        let _ = parse_err("int main() { int a[2] = 3; }");
    }
}
