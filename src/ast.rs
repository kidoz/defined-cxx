//! Syntax tree for the DefinedCXX MVP subset.
//!
//! Every node carries the [`Span`] of the construct it represents so that
//! semantic diagnostics and runtime traps can point at the original source.
//! Integer literals store a non-negative magnitude (`0..=2147483648`); the
//! value `2147483648` is only legal as the operand of unary `-` and is checked
//! during lowering.

use crate::span::Span;

/// A source-level type that can appear in a function signature.
///
/// The subset grows over later stages; for now functions return and take
/// `int` or `void`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    /// Signed 32-bit `int`.
    Int,
    /// `char`: an integer character value that promotes to `int` in arithmetic.
    Char,
    /// `void` (no value); valid as a return type only.
    Void,
    /// `const char*`: an opaque string-literal handle usable only as an output
    /// (`std::cout <<`) operand. Not a general pointer.
    ConstCharPtr,
    /// The `std::cout` output-stream intrinsic type (the result of `<<`).
    Ostream,
}

/// A function parameter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    /// The parameter's declared type.
    pub ty: Type,
    /// The parameter's name.
    pub name: String,
    /// The span of the parameter name.
    pub name_span: Span,
}

/// A function definition or prototype.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    /// The return type.
    pub ret: Type,
    /// The function name.
    pub name: String,
    /// The span of the function name.
    pub name_span: Span,
    /// The parameters, in order.
    pub params: Vec<Param>,
    /// The body statements for a definition, or `None` for a prototype (`;`).
    pub body: Option<Vec<Stmt>>,
    /// The span of the whole function.
    pub span: Span,
}

/// A parsed translation unit: a sequence of function definitions/prototypes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    /// The functions in source order.
    pub functions: Vec<Function>,
    /// The span of the whole translation unit.
    pub span: Span,
}

/// Unary operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    /// `+` (identity; still range-checked as an `i32`).
    Pos,
    /// `-` (checked negation).
    Neg,
    /// `!` (logical not; yields `0`/`1`).
    Not,
}

/// Binary operators, grouped by the precedence the parser assigns them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    /// `*`
    Mul,
    /// `/`
    Div,
    /// `%`
    Rem,
    /// `+`
    Add,
    /// `-`
    Sub,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
    /// `==`
    Eq,
    /// `!=`
    Ne,
    /// `&&` (short-circuiting)
    And,
    /// `||` (short-circuiting)
    Or,
    /// `<<` (stream output; only valid with `std::cout`)
    Shl,
}

/// An expression node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expr {
    /// What the expression is.
    pub kind: ExprKind,
    /// The source span the expression covers.
    pub span: Span,
}

impl Expr {
    /// Creates an expression node.
    #[must_use]
    pub fn new(kind: ExprKind, span: Span) -> Self {
        Self { kind, span }
    }
}

/// The shape of an [`Expr`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExprKind {
    /// A decimal integer-literal magnitude (`0..=2147483648`).
    Int(i64),
    /// A character literal's decoded byte value, of type `char`.
    Char(i32),
    /// A string literal's decoded bytes, of type `const char*`.
    Str(Vec<u8>),
    /// `true` or `false`.
    Bool(bool),
    /// A scalar variable read.
    Var(String),
    /// An array-element read `name[index]`.
    Index {
        /// The array's name.
        name: String,
        /// The index expression.
        index: Box<Expr>,
    },
    /// A unary operation.
    Unary {
        /// The operator.
        op: UnOp,
        /// The operand.
        operand: Box<Expr>,
    },
    /// A binary operation.
    Binary {
        /// The operator.
        op: BinOp,
        /// The left operand.
        lhs: Box<Expr>,
        /// The right operand.
        rhs: Box<Expr>,
    },
    /// A function call `name(args...)`.
    Call {
        /// The called function's name.
        name: String,
        /// The argument expressions, in order.
        args: Vec<Expr>,
    },
    /// A scope-qualified name such as `std::cout` or `std::endl`.
    Qualified {
        /// The namespace part (e.g. `std`).
        namespace: String,
        /// The member name (e.g. `cout`).
        name: String,
    },
}

/// The target of an assignment statement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LValue {
    /// A scalar variable `name`.
    Scalar {
        /// The variable's name.
        name: String,
        /// The span of the name.
        span: Span,
    },
    /// An array element `name[index]`.
    Index {
        /// The array's name.
        name: String,
        /// The span of the name.
        name_span: Span,
        /// The index expression.
        index: Expr,
    },
}

/// A statement node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stmt {
    /// What the statement is.
    pub kind: StmtKind,
    /// The source span the statement covers.
    pub span: Span,
}

impl Stmt {
    /// Creates a statement node.
    #[must_use]
    pub fn new(kind: StmtKind, span: Span) -> Self {
        Self { kind, span }
    }
}

/// The shape of a [`Stmt`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StmtKind {
    /// A nested block `{ ... }`.
    Block(Vec<Stmt>),
    /// A scalar declaration `int name (= init)?;` or `char name (= init)?;`.
    DeclScalar {
        /// The declared scalar type (`int` or `char`).
        ty: Type,
        /// The declared name.
        name: String,
        /// The span of the name.
        name_span: Span,
        /// The optional scalar initializer.
        init: Option<Expr>,
    },
    /// An array declaration `int name[len] (= { ... })?;`.
    DeclArray {
        /// The declared name.
        name: String,
        /// The span of the name.
        name_span: Span,
        /// The declared length magnitude (validated during lowering).
        len: i64,
        /// The span of the length token.
        len_span: Span,
        /// The optional braced initializer expressions.
        init: Option<Vec<Expr>>,
    },
    /// An assignment `lvalue = value;`.
    Assign {
        /// The assignment target.
        target: LValue,
        /// The assigned value.
        value: Expr,
    },
    /// A bare expression statement `expr;`.
    Expr(Expr),
    /// `return expr;` or `return;` (the latter for `void` functions).
    Return(Option<Expr>),
    /// `if (cond) then (else els)?`.
    If {
        /// The condition.
        cond: Expr,
        /// The then-branch.
        then_branch: Box<Stmt>,
        /// The optional else-branch.
        else_branch: Option<Box<Stmt>>,
    },
    /// `while (cond) body`.
    While {
        /// The loop condition.
        cond: Expr,
        /// The loop body.
        body: Box<Stmt>,
    },
    /// The empty statement `;`.
    Empty,
}
