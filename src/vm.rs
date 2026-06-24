//! The safe-Rust reference VM.
//!
//! The VM executes a program that has already passed [`crate::verifier`]. All
//! source arithmetic uses explicit checked operations, array indices are
//! validated before any access, and a trapping instruction never leaves an
//! observable partial update. Execution is bounded by a positive instruction
//! fuel; exhaustion is a resource-limit trap kept distinct from source UB.

use crate::bytecode::{BytecodeProgram, LocalKind, Op};
use crate::span::Span;
use std::fmt;

/// The category of a runtime stop.
///
/// Source-level undefined operations become [`TrapKind`] values; fuel
/// exhaustion is a resource limit. These are kept distinct from compile
/// diagnostics and bytecode-validation errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrapKind {
    /// A checked signed-integer operation overflowed.
    SignedOverflow,
    /// Division by zero.
    DivisionByZero,
    /// Remainder by zero.
    RemainderByZero,
    /// A read of an uninitialized scalar or array element.
    UninitializedRead,
    /// An array index was negative or `>=` the length.
    OutOfBounds,
    /// The instruction-fuel limit was reached.
    FuelExhausted,
}

impl TrapKind {
    /// A stable, substring-testable message for the trap.
    #[must_use]
    pub fn message(self) -> &'static str {
        match self {
            TrapKind::SignedOverflow => "signed integer overflow",
            TrapKind::DivisionByZero => "division by zero",
            TrapKind::RemainderByZero => "remainder by zero",
            TrapKind::UninitializedRead => "read of uninitialized value",
            TrapKind::OutOfBounds => "array index out of bounds",
            TrapKind::FuelExhausted => "execution-fuel limit exhausted",
        }
    }

    /// Whether this trap is a resource limit rather than source-level UB.
    #[must_use]
    pub fn is_resource_limit(self) -> bool {
        matches!(self, TrapKind::FuelExhausted)
    }
}

impl fmt::Display for TrapKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

/// A located runtime failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VmError {
    /// A source-level trap or resource limit at a known span.
    Trap {
        /// The trap category.
        kind: TrapKind,
        /// The source span of the failing operation.
        span: Span,
    },
    /// A defensive internal failure (should be unreachable for verified
    /// bytecode; surfaced instead of panicking).
    Internal {
        /// A description of the inconsistency.
        message: String,
        /// The span of the offending instruction.
        span: Span,
    },
}

impl fmt::Display for VmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VmError::Trap { kind, .. } => write!(f, "{kind}"),
            VmError::Internal { message, .. } => write!(f, "internal VM error: {message}"),
        }
    }
}

impl std::error::Error for VmError {}

/// Configuration for a VM run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VmConfig {
    /// The positive instruction-fuel budget. One unit is consumed per
    /// dispatched instruction.
    pub fuel: u64,
}

impl Default for VmConfig {
    fn default() -> Self {
        Self { fuel: 10_000_000 }
    }
}

/// The result of a successful execution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Execution {
    /// The `i32` value returned by `main`.
    pub value: i32,
    /// The number of instructions dispatched (deterministic for a given input
    /// and fuel).
    pub steps: u64,
}

/// One local's runtime storage.
#[derive(Clone, Debug)]
enum LocalValue {
    Scalar(Option<i32>),
    Array(Vec<Option<i32>>),
}

/// Executes a verified program with the given configuration.
///
/// The caller MUST verify the program first. The VM still guards defensively
/// against any verification gap by returning [`VmError::Internal`] rather than
/// panicking.
pub fn run(program: &BytecodeProgram, config: VmConfig) -> Result<Execution, VmError> {
    Vm::new(program, config).run()
}

struct Vm<'a> {
    code: &'a [crate::bytecode::Instr],
    pc: usize,
    stack: Vec<i32>,
    locals: Vec<LocalValue>,
    remaining_fuel: u64,
    executed: u64,
}

impl<'a> Vm<'a> {
    fn new(program: &'a BytecodeProgram, config: VmConfig) -> Self {
        let locals = program
            .locals
            .iter()
            .map(|m| match m.kind {
                LocalKind::Scalar => LocalValue::Scalar(None),
                LocalKind::Array { len } => LocalValue::Array(vec![None; len]),
            })
            .collect();
        Self {
            code: &program.code,
            pc: 0,
            stack: Vec::new(),
            locals,
            remaining_fuel: config.fuel,
            executed: 0,
        }
    }

    fn pop(&mut self, span: Span) -> Result<i32, VmError> {
        self.stack.pop().ok_or_else(|| VmError::Internal {
            message: "operand stack underflow".into(),
            span,
        })
    }

    fn run(mut self) -> Result<Execution, VmError> {
        loop {
            let Some(instr) = self.code.get(self.pc) else {
                // Verification guarantees a return is reached first.
                let span = self.code.last().map_or(Span::point(0), |i| i.span);
                return Err(VmError::Internal {
                    message: "program counter left the instruction stream".into(),
                    span,
                });
            };
            let instr = *instr;
            let span = instr.span;

            if self.remaining_fuel == 0 {
                return Err(VmError::Trap {
                    kind: TrapKind::FuelExhausted,
                    span,
                });
            }
            self.remaining_fuel -= 1;
            self.executed = self.executed.saturating_add(1);

            match instr.op {
                Op::ConstI32(v) => {
                    self.stack.push(v);
                    self.pc += 1;
                }
                Op::Pop => {
                    self.pop(span)?;
                    self.pc += 1;
                }
                Op::ToBool => {
                    let x = self.pop(span)?;
                    self.stack.push(i32::from(x != 0));
                    self.pc += 1;
                }
                Op::ResetLocal(l) => {
                    match self.locals.get_mut(l.0) {
                        Some(LocalValue::Scalar(slot)) => *slot = None,
                        Some(LocalValue::Array(slots)) => slots.iter_mut().for_each(|s| *s = None),
                        None => return Err(self.internal("reset of missing local", span)),
                    }
                    self.pc += 1;
                }
                Op::LoadScalar(l) => {
                    let value = match self.locals.get(l.0) {
                        Some(LocalValue::Scalar(Some(v))) => *v,
                        Some(LocalValue::Scalar(None)) => {
                            return Err(trap(TrapKind::UninitializedRead, span));
                        }
                        _ => return Err(self.internal("scalar load on non-scalar", span)),
                    };
                    self.stack.push(value);
                    self.pc += 1;
                }
                Op::StoreScalar(l) => {
                    let v = self.pop(span)?;
                    match self.locals.get_mut(l.0) {
                        Some(LocalValue::Scalar(slot)) => *slot = Some(v),
                        _ => return Err(self.internal("scalar store on non-scalar", span)),
                    }
                    self.stack.push(v);
                    self.pc += 1;
                }
                Op::LoadArray(l) => {
                    let idx = self.pop(span)?;
                    let value = {
                        let Some(LocalValue::Array(slots)) = self.locals.get(l.0) else {
                            return Err(self.internal("array load on non-array", span));
                        };
                        let uidx = checked_index(idx, slots.len(), span)?;
                        match slots[uidx] {
                            Some(v) => v,
                            None => return Err(trap(TrapKind::UninitializedRead, span)),
                        }
                    };
                    self.stack.push(value);
                    self.pc += 1;
                }
                Op::StoreArray(l) => {
                    // Stack order: index below value. Pop value (top), then index.
                    let v = self.pop(span)?;
                    let idx = self.pop(span)?;
                    {
                        let Some(LocalValue::Array(slots)) = self.locals.get_mut(l.0) else {
                            return Err(VmError::Internal {
                                message: "array store on non-array".into(),
                                span,
                            });
                        };
                        let uidx = checked_index(idx, slots.len(), span)?;
                        slots[uidx] = Some(v);
                    }
                    self.stack.push(v);
                    self.pc += 1;
                }
                Op::Neg => {
                    let x = self.pop(span)?;
                    let r = x
                        .checked_neg()
                        .ok_or_else(|| trap(TrapKind::SignedOverflow, span))?;
                    self.stack.push(r);
                    self.pc += 1;
                }
                Op::Add => {
                    self.binary_checked(span, |a, b| a.checked_add(b), TrapKind::SignedOverflow)?
                }
                Op::Sub => {
                    self.binary_checked(span, |a, b| a.checked_sub(b), TrapKind::SignedOverflow)?
                }
                Op::Mul => {
                    self.binary_checked(span, |a, b| a.checked_mul(b), TrapKind::SignedOverflow)?
                }
                Op::Div => {
                    let (a, b) = self.pop2(span)?;
                    if b == 0 {
                        return Err(trap(TrapKind::DivisionByZero, span));
                    }
                    let r = a
                        .checked_div(b)
                        .ok_or_else(|| trap(TrapKind::SignedOverflow, span))?;
                    self.stack.push(r);
                    self.pc += 1;
                }
                Op::Rem => {
                    let (a, b) = self.pop2(span)?;
                    if b == 0 {
                        return Err(trap(TrapKind::RemainderByZero, span));
                    }
                    let r = a
                        .checked_rem(b)
                        .ok_or_else(|| trap(TrapKind::SignedOverflow, span))?;
                    self.stack.push(r);
                    self.pc += 1;
                }
                Op::Eq => self.compare(span, |a, b| a == b)?,
                Op::Ne => self.compare(span, |a, b| a != b)?,
                Op::Lt => self.compare(span, |a, b| a < b)?,
                Op::Le => self.compare(span, |a, b| a <= b)?,
                Op::Gt => self.compare(span, |a, b| a > b)?,
                Op::Ge => self.compare(span, |a, b| a >= b)?,
                Op::Jump(t) => self.pc = t,
                Op::JumpIfFalse(t) => {
                    let c = self.pop(span)?;
                    self.pc = if c == 0 { t } else { self.pc + 1 };
                }
                Op::JumpIfTrue(t) => {
                    let c = self.pop(span)?;
                    self.pc = if c != 0 { t } else { self.pc + 1 };
                }
                Op::Return => {
                    let value = self.pop(span)?;
                    return Ok(Execution {
                        value,
                        steps: self.executed,
                    });
                }
            }
        }
    }

    fn pop2(&mut self, span: Span) -> Result<(i32, i32), VmError> {
        let b = self.pop(span)?;
        let a = self.pop(span)?;
        Ok((a, b))
    }

    fn binary_checked(
        &mut self,
        span: Span,
        f: impl Fn(i32, i32) -> Option<i32>,
        on_none: TrapKind,
    ) -> Result<(), VmError> {
        let (a, b) = self.pop2(span)?;
        let r = f(a, b).ok_or_else(|| trap(on_none, span))?;
        self.stack.push(r);
        self.pc += 1;
        Ok(())
    }

    fn compare(&mut self, span: Span, f: impl Fn(i32, i32) -> bool) -> Result<(), VmError> {
        let (a, b) = self.pop2(span)?;
        self.stack.push(i32::from(f(a, b)));
        self.pc += 1;
        Ok(())
    }

    fn internal(&self, message: &str, span: Span) -> VmError {
        VmError::Internal {
            message: message.to_string(),
            span,
        }
    }
}

fn trap(kind: TrapKind, span: Span) -> VmError {
    VmError::Trap { kind, span }
}

/// Validates an `i32` array index against `len` and returns it as a `usize`.
///
/// Checks nonnegativity, then a checked conversion, then the upper bound — never
/// relying on `Vec` indexing panics as a language trap.
fn checked_index(idx: i32, len: usize, span: Span) -> Result<usize, VmError> {
    if idx < 0 {
        return Err(trap(TrapKind::OutOfBounds, span));
    }
    let uidx = usize::try_from(idx).map_err(|_| trap(TrapKind::OutOfBounds, span))?;
    if uidx >= len {
        return Err(trap(TrapKind::OutOfBounds, span));
    }
    Ok(uidx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::compile;
    use crate::verifier::verify;

    fn run_src(src: &str) -> Result<Execution, VmError> {
        let prog = compile(src).expect("compile");
        verify(&prog).expect("verify");
        run(&prog, VmConfig::default())
    }

    fn value(src: &str) -> i32 {
        run_src(src).expect("run").value
    }

    fn trap_kind(src: &str) -> TrapKind {
        match run_src(src) {
            Err(VmError::Trap { kind, .. }) => kind,
            other => panic!("expected trap, got {other:?}"),
        }
    }

    // --- source-to-result acceptance cases ---

    #[test]
    fn a01_fallthrough_zero() {
        assert_eq!(value("int main() {}"), 0);
    }

    #[test]
    fn a02_precedence() {
        assert_eq!(value("int main() { return 2 + 3 * 4 - 5; }"), 9);
    }

    #[test]
    fn a03_unary_and_parens() {
        assert_eq!(value("int main() { return -(2 + 3) + +8; }"), 3);
    }

    #[test]
    fn a04_comparisons_normalize() {
        assert_eq!(
            value("int main() { return (3 < 4) + (4 == 4) + (9 != 9); }"),
            2
        );
    }

    #[test]
    fn a05_truth_conversion() {
        assert_eq!(value("int main() { if (-7) return 11; return 22; }"), 11);
    }

    #[test]
    fn a06_short_circuit_and() {
        assert_eq!(value("int main() { return false && (1 / 0); }"), 0);
    }

    #[test]
    fn a07_short_circuit_or() {
        assert_eq!(value("int main() { return true || (1 / 0); }"), 1);
    }

    #[test]
    fn a08_loop() {
        let src = "int main() { int i = 0; int total = 0; while (i < 10) { total = total + i; i = i + 1; } return total; }";
        assert_eq!(value(src), 45);
    }

    #[test]
    fn a09_shadowing() {
        assert_eq!(
            value("int main() { int x = 3; { int x = 9; x = x + 1; } return x; }"),
            3
        );
    }

    #[test]
    fn a10_partial_array_zero_fill() {
        assert_eq!(
            value("int main() { int a[4] = {10, 20}; return a[0]+a[1]+a[2]+a[3]; }"),
            30
        );
    }

    #[test]
    fn a11_array_store_load() {
        assert_eq!(
            value("int main() { int a[3]; a[1] = 17; return a[1]; }"),
            17
        );
    }

    #[test]
    fn a12_comments_trailing_comma() {
        assert_eq!(
            value("/* h */ int main() { int a[3] = {1,2,3,}; return a[2]; }"),
            3
        );
    }

    // --- trap cases ---

    #[test]
    fn t01_add_overflow() {
        assert_eq!(
            trap_kind("int main() { return 2147483647 + 1; }"),
            TrapKind::SignedOverflow
        );
    }

    #[test]
    fn t02_sub_overflow() {
        assert_eq!(
            trap_kind("int main() { return -2147483648 - 1; }"),
            TrapKind::SignedOverflow
        );
    }

    #[test]
    fn t03_mul_overflow() {
        assert_eq!(
            trap_kind("int main() { return 50000 * 50000; }"),
            TrapKind::SignedOverflow
        );
    }

    #[test]
    fn t04_neg_overflow() {
        // unary negation of INT_MIN: -(-2147483648)
        assert_eq!(
            trap_kind("int main() { return -(-2147483648); }"),
            TrapKind::SignedOverflow
        );
    }

    #[test]
    fn t05_div_zero() {
        assert_eq!(
            trap_kind("int main() { return 1 / 0; }"),
            TrapKind::DivisionByZero
        );
    }

    #[test]
    fn t06_rem_zero() {
        assert_eq!(
            trap_kind("int main() { return 1 % 0; }"),
            TrapKind::RemainderByZero
        );
    }

    #[test]
    fn t07_div_overflow() {
        assert_eq!(
            trap_kind("int main() { return -2147483648 / -1; }"),
            TrapKind::SignedOverflow
        );
    }

    #[test]
    fn t08_rem_overflow() {
        assert_eq!(
            trap_kind("int main() { return -2147483648 % -1; }"),
            TrapKind::SignedOverflow
        );
    }

    #[test]
    fn t09_uninit_scalar() {
        assert_eq!(
            trap_kind("int main() { int x; return x; }"),
            TrapKind::UninitializedRead
        );
    }

    #[test]
    fn t10_uninit_array_element() {
        assert_eq!(
            trap_kind("int main() { int a[2]; a[0] = 1; return a[1]; }"),
            TrapKind::UninitializedRead
        );
    }

    #[test]
    fn t11_load_negative_index() {
        assert_eq!(
            trap_kind("int main() { int a[2]; a[0]=1; return a[0 - 1]; }"),
            TrapKind::OutOfBounds
        );
    }

    #[test]
    fn t12_load_index_at_length() {
        assert_eq!(
            trap_kind("int main() { int a[2]; a[0]=1; return a[2]; }"),
            TrapKind::OutOfBounds
        );
    }

    #[test]
    fn t13_store_negative_index() {
        assert_eq!(
            trap_kind("int main() { int a[2]; a[0 - 1] = 3; return 0; }"),
            TrapKind::OutOfBounds
        );
    }

    #[test]
    fn t14_store_index_at_length() {
        assert_eq!(
            trap_kind("int main() { int a[2]; a[2] = 3; return 0; }"),
            TrapKind::OutOfBounds
        );
    }

    // --- lifetime reset cases ---

    #[test]
    fn l01_scalar_reset_in_loop() {
        let src = "int main() { int i = 0; while (i < 2) { int x; if (i == 0) x = 7; else return x; i = i + 1; } return 0; }";
        assert_eq!(trap_kind(src), TrapKind::UninitializedRead);
    }

    #[test]
    fn l02_array_reset_in_loop() {
        let src = "int main() { int i = 0; while (i < 2) { int a[2]; if (i == 0) a[1] = 9; else return a[1]; i = i + 1; } return 0; }";
        assert_eq!(trap_kind(src), TrapKind::UninitializedRead);
    }

    // --- fuel ---

    #[test]
    fn fuel_exhaustion_is_resource_limit() {
        let prog =
            compile("int main() { int i = 0; while (i < 1000000000) { i = i + 1; } return i; }")
                .expect("compile");
        verify(&prog).expect("verify");
        let err = run(&prog, VmConfig { fuel: 1000 }).expect_err("should exhaust");
        match err {
            VmError::Trap { kind, .. } => {
                assert_eq!(kind, TrapKind::FuelExhausted);
                assert!(kind.is_resource_limit());
            }
            other => panic!("expected fuel trap, got {other:?}"),
        }
    }

    #[test]
    fn deterministic_step_count() {
        let prog = compile("int main() { int i = 0; while (i < 5) { i = i + 1; } return i; }")
            .expect("compile");
        verify(&prog).expect("verify");
        let a = run(&prog, VmConfig::default()).expect("run");
        let b = run(&prog, VmConfig::default()).expect("run");
        assert_eq!(a, b);
    }
}
