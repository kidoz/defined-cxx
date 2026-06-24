//! Checked stack bytecode: instruction set, local metadata, and a deterministic
//! textual dump.
//!
//! The compiler lowers the AST to a [`BytecodeProgram`]. Each [`Instr`] carries
//! the source [`Span`] relevant to a failure so the VM can locate a trap. The
//! VM never trusts arbitrary programs: [`crate::verifier`] validates structure
//! before execution.
//!
//! ## Operand-stack contract
//!
//! The stack holds `i32` values. Pop/push counts are fixed per opcode (see
//! [`Op::pops`] / [`Op::pushes`]). Array opcodes use this documented order:
//!
//! - [`Op::LoadArray`]: pops the index, pushes the loaded value.
//! - [`Op::StoreArray`]: pops the value (top) then the index, pushes the stored
//!   value (so assignment is expression-like).
//! - [`Op::StoreScalar`]: pops the value, pushes it back.

use crate::span::Span;
use std::fmt::Write as _;

/// A documented implementation limit on array length, in elements.
pub const MAX_ARRAY_LEN: i64 = 1_000_000;

/// A stable index into a [`Function::locals`] table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LocalId(pub usize);

/// Whether a local is a scalar or a fixed-length array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalKind {
    /// A single `i32` slot.
    Scalar,
    /// A fixed-length array of `i32` slots.
    Array {
        /// The validated, positive element count.
        len: usize,
    },
}

/// Immutable metadata describing one local.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalMeta {
    /// The local's kind.
    pub kind: LocalKind,
    /// The source name, retained for the dump only.
    pub name: String,
}

/// A bytecode operation.
///
/// Jump targets are instruction indices into the enclosing [`Function::code`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Push a constant `i32`.
    ConstI32(i32),
    /// Discard the top of stack.
    Pop,
    /// Replace the top with `1` if nonzero, else `0`.
    ToBool,

    /// Clear a local's initialization state (lifetime restart).
    ResetLocal(LocalId),
    /// Push a scalar local's value (traps if uninitialized).
    LoadScalar(LocalId),
    /// Store the top into a scalar local; pushes the stored value back.
    StoreScalar(LocalId),
    /// Pop an index, push `local[index]` (bounds + init checked).
    LoadArray(LocalId),
    /// Pop value then index, store into `local[index]`; pushes the stored value.
    StoreArray(LocalId),

    /// Checked negation.
    Neg,
    /// Checked addition.
    Add,
    /// Checked subtraction.
    Sub,
    /// Checked multiplication.
    Mul,
    /// Checked division (traps on `/0` and `INT_MIN / -1`).
    Div,
    /// Checked remainder (traps on `%0` and `INT_MIN % -1`).
    Rem,

    /// `==` (pushes `0`/`1`).
    Eq,
    /// `!=`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,

    /// Unconditional jump.
    Jump(usize),
    /// Pop a value; jump if it is zero (false).
    JumpIfFalse(usize),
    /// Pop a value; jump if it is nonzero (true).
    JumpIfTrue(usize),
    /// Call `func`, consuming `argc` arguments from the stack (leftmost pushed
    /// first); pushes the callee's return value if it returns one.
    Call {
        /// Index into [`BytecodeProgram::functions`].
        func: usize,
        /// Number of argument values consumed from the operand stack.
        argc: usize,
    },
    /// Pop the return value and return it to the caller (or halt, for `main`).
    Return,
    /// Return from a `void` function without a value.
    ReturnVoid,

    /// Pop an `int` and append its decimal text to the output buffer.
    PrintInt,
    /// Pop a value and append its low byte (a character) to the output buffer.
    PrintChar,
    /// Append the pooled string at `index` to the output buffer.
    PrintStr(usize),
}

impl Op {
    /// The number of operand-stack values this op consumes.
    ///
    /// For [`Op::Call`] this is the argument count; the verifier and VM resolve
    /// the push count (0 or 1) against the callee's return type.
    #[must_use]
    pub fn pops(self) -> usize {
        match self {
            Op::ConstI32(_)
            | Op::LoadScalar(_)
            | Op::ResetLocal(_)
            | Op::Jump(_)
            | Op::ReturnVoid
            | Op::PrintStr(_) => 0,
            Op::Pop
            | Op::ToBool
            | Op::StoreScalar(_)
            | Op::LoadArray(_)
            | Op::Neg
            | Op::JumpIfFalse(_)
            | Op::JumpIfTrue(_)
            | Op::Return
            | Op::PrintInt
            | Op::PrintChar => 1,
            Op::StoreArray(_)
            | Op::Add
            | Op::Sub
            | Op::Mul
            | Op::Div
            | Op::Rem
            | Op::Eq
            | Op::Ne
            | Op::Lt
            | Op::Le
            | Op::Gt
            | Op::Ge => 2,
            Op::Call { argc, .. } => argc,
        }
    }

    /// The number of operand-stack values this op produces.
    ///
    /// Not authoritative for [`Op::Call`] (returns `0` here); the verifier and
    /// VM use the callee's return type instead.
    #[must_use]
    pub fn pushes(self) -> usize {
        match self {
            Op::Pop
            | Op::ResetLocal(_)
            | Op::Jump(_)
            | Op::JumpIfFalse(_)
            | Op::JumpIfTrue(_)
            | Op::Return
            | Op::ReturnVoid
            | Op::Call { .. }
            | Op::PrintInt
            | Op::PrintChar
            | Op::PrintStr(_) => 0,
            Op::ConstI32(_)
            | Op::ToBool
            | Op::LoadScalar(_)
            | Op::StoreScalar(_)
            | Op::LoadArray(_)
            | Op::StoreArray(_)
            | Op::Neg
            | Op::Add
            | Op::Sub
            | Op::Mul
            | Op::Div
            | Op::Rem
            | Op::Eq
            | Op::Ne
            | Op::Lt
            | Op::Le
            | Op::Gt
            | Op::Ge => 1,
        }
    }

    /// Whether control may fall through to the next instruction after this op.
    #[must_use]
    pub fn falls_through(self) -> bool {
        !matches!(self, Op::Jump(_) | Op::Return | Op::ReturnVoid)
    }

    /// The explicit jump target of this op, if any (for both conditional and
    /// unconditional jumps).
    #[must_use]
    pub fn jump_target(self) -> Option<usize> {
        match self {
            Op::Jump(t) | Op::JumpIfFalse(t) | Op::JumpIfTrue(t) => Some(t),
            _ => None,
        }
    }

    /// A stable mnemonic used by the dump and tests.
    #[must_use]
    pub fn mnemonic(self) -> &'static str {
        match self {
            Op::ConstI32(_) => "const",
            Op::Pop => "pop",
            Op::ToBool => "to_bool",
            Op::ResetLocal(_) => "reset_local",
            Op::LoadScalar(_) => "load_scalar",
            Op::StoreScalar(_) => "store_scalar",
            Op::LoadArray(_) => "load_array",
            Op::StoreArray(_) => "store_array",
            Op::Neg => "neg.checked",
            Op::Add => "add.checked",
            Op::Sub => "sub.checked",
            Op::Mul => "mul.checked",
            Op::Div => "div.checked",
            Op::Rem => "rem.checked",
            Op::Eq => "eq",
            Op::Ne => "ne",
            Op::Lt => "lt",
            Op::Le => "le",
            Op::Gt => "gt",
            Op::Ge => "ge",
            Op::Jump(_) => "jump",
            Op::JumpIfFalse(_) => "jump_if_false",
            Op::JumpIfTrue(_) => "jump_if_true",
            Op::Call { .. } => "call",
            Op::Return => "return",
            Op::ReturnVoid => "return_void",
            Op::PrintInt => "print_int",
            Op::PrintChar => "print_char",
            Op::PrintStr(_) => "print_str",
        }
    }
}

/// A bytecode instruction: an [`Op`] plus the source span relevant to failures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instr {
    /// The operation.
    pub op: Op,
    /// The source span used to locate a trap or diagnostic.
    pub span: Span,
}

impl Instr {
    /// Creates an instruction.
    #[must_use]
    pub fn new(op: Op, span: Span) -> Self {
        Self { op, span }
    }
}

/// One function's checked code and immutable local metadata.
///
/// The first [`arity`](Function::arity) locals are the parameters, in order;
/// they are initialized from the call arguments, not by a `reset_local`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    /// The function name (for the dump and call resolution).
    pub name: String,
    /// The number of parameters (the first `arity` entries of `locals`).
    pub arity: usize,
    /// Whether the function returns a value (`int`) rather than `void`.
    pub returns_value: bool,
    /// Local metadata, indexed by [`LocalId`].
    pub locals: Vec<LocalMeta>,
    /// The instruction stream.
    pub code: Vec<Instr>,
}

/// A complete checked program: a set of functions and the index of `main`.
///
/// Function and local order is stable, so the [`dump`](BytecodeProgram::dump) is
/// deterministic and independent of hash iteration order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BytecodeProgram {
    /// The functions, in source order.
    pub functions: Vec<Function>,
    /// Index into [`functions`](BytecodeProgram::functions) of `int main()`.
    pub main: usize,
    /// The string-literal pool, indexed by [`Op::PrintStr`].
    pub strings: Vec<Vec<u8>>,
}

impl BytecodeProgram {
    /// Renders a deterministic, human-readable textual dump.
    ///
    /// Lists each function (signature, locals, instructions) in order. Never
    /// depends on hash-map ordering.
    #[must_use]
    pub fn dump(&self) -> String {
        let mut out = String::new();
        if !self.strings.is_empty() {
            out.push_str("strings:\n");
            for (i, s) in self.strings.iter().enumerate() {
                let _ = writeln!(out, "  {i:>4}: {:?}", String::from_utf8_lossy(s));
            }
        }
        for (fi, func) in self.functions.iter().enumerate() {
            let ret = if func.returns_value { "int" } else { "void" };
            let marker = if fi == self.main { " [main]" } else { "" };
            let _ = writeln!(out, "fn {} {}/{}{}", func.name, ret, func.arity, marker);
            out.push_str("  locals:\n");
            for (i, local) in func.locals.iter().enumerate() {
                let kind = match local.kind {
                    LocalKind::Scalar => "scalar".to_string(),
                    LocalKind::Array { len } => format!("array[{len}]"),
                };
                let param = if i < func.arity { " (param)" } else { "" };
                let _ = writeln!(out, "    {i:>4}: {kind} {}{param}", local.name);
            }
            out.push_str("  code:\n");
            for (i, instr) in func.code.iter().enumerate() {
                let mut line = format!("    {i:>4}  {}", instr.op.mnemonic());
                match instr.op {
                    Op::ConstI32(v) => {
                        let _ = write!(line, " {v}");
                    }
                    Op::ResetLocal(l)
                    | Op::LoadScalar(l)
                    | Op::StoreScalar(l)
                    | Op::LoadArray(l)
                    | Op::StoreArray(l) => {
                        let _ = write!(line, " L{}", l.0);
                    }
                    Op::Jump(t) | Op::JumpIfFalse(t) | Op::JumpIfTrue(t) => {
                        let _ = write!(line, " -> {t}");
                    }
                    Op::Call { func, argc } => {
                        let name = self.functions.get(func).map_or("?", |f| f.name.as_str());
                        let _ = write!(line, " {name}/{argc}");
                    }
                    Op::PrintStr(idx) => {
                        let _ = write!(line, " S{idx}");
                    }
                    _ => {}
                }
                while line.len() < 40 {
                    line.push(' ');
                }
                let _ = write!(line, "@{}..{}", instr.span.start, instr.span.end);
                out.push_str(&line);
                out.push('\n');
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pop_push_counts_are_consistent() {
        assert_eq!(Op::Add.pops(), 2);
        assert_eq!(Op::Add.pushes(), 1);
        assert_eq!(Op::StoreArray(LocalId(0)).pops(), 2);
        assert_eq!(Op::StoreArray(LocalId(0)).pushes(), 1);
        assert_eq!(Op::Return.pops(), 1);
        assert_eq!(Op::Return.pushes(), 0);
    }

    #[test]
    fn fallthrough_and_targets() {
        assert!(!Op::Jump(3).falls_through());
        assert!(!Op::Return.falls_through());
        assert!(Op::JumpIfFalse(3).falls_through());
        assert_eq!(Op::JumpIfTrue(7).jump_target(), Some(7));
        assert_eq!(Op::Add.jump_target(), None);
    }

    #[test]
    fn call_pops_argc_and_falls_through() {
        assert_eq!(Op::Call { func: 0, argc: 2 }.pops(), 2);
        assert!(Op::Call { func: 0, argc: 2 }.falls_through());
        assert!(!Op::ReturnVoid.falls_through());
        assert_eq!(Op::ReturnVoid.pops(), 0);
    }

    #[test]
    fn dump_is_deterministic() {
        let prog = BytecodeProgram {
            functions: vec![Function {
                name: "main".into(),
                arity: 0,
                returns_value: true,
                locals: vec![LocalMeta {
                    kind: LocalKind::Scalar,
                    name: "x".into(),
                }],
                code: vec![
                    Instr::new(Op::ConstI32(7), Span::new(0, 1)),
                    Instr::new(Op::StoreScalar(LocalId(0)), Span::new(0, 1)),
                    Instr::new(Op::Return, Span::new(2, 3)),
                ],
            }],
            main: 0,
            strings: Vec::new(),
        };
        let a = prog.dump();
        let b = prog.dump();
        assert_eq!(a, b);
        assert!(a.contains("fn main int/0 [main]"));
        assert!(a.contains("const 7"));
        assert!(a.contains("store_scalar L0"));
        assert!(a.contains("return"));
    }
}
