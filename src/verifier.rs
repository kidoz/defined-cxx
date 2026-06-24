//! Structural bytecode verifier.
//!
//! The VM never trusts arbitrary [`BytecodeProgram`]s. Verification runs as a
//! separate pass before execution and returns a structured
//! [`BytecodeValidationError`] instead of panicking. For each function it checks
//! that local indices exist and match the opcode kind, that all jump targets
//! name an existing instruction, that call targets and argument counts are
//! valid, that no reachable path under/over-flows the operand stack, that
//! control-flow joins agree on stack depth, and that control cannot fall outside
//! the instruction stream without returning.

use crate::bytecode::{BytecodeProgram, Function, LocalKind, MAX_ARRAY_LEN, Op};
use std::fmt;

/// A structured bytecode-validation failure. Distinct from source diagnostics
/// and runtime traps: invalid bytecode is an internal/validation error.
///
/// Instruction-relative fields (`at`) index into the offending function's code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BytecodeValidationError {
    /// The `main` index is out of range.
    InvalidMain,
    /// A jump targets a non-existent instruction index.
    InvalidJump {
        /// The instruction holding the jump.
        at: usize,
        /// The out-of-range target.
        target: usize,
    },
    /// A call targets a non-existent function index.
    InvalidCall {
        /// The instruction holding the call.
        at: usize,
        /// The out-of-range function index.
        func: usize,
    },
    /// A call passes the wrong number of arguments.
    CallArityMismatch {
        /// The instruction holding the call.
        at: usize,
        /// The callee's declared arity.
        expected: usize,
        /// The argument count supplied.
        found: usize,
    },
    /// A `print_str` references a non-existent string-pool index.
    InvalidString {
        /// The instruction.
        at: usize,
        /// The out-of-range string index.
        index: usize,
    },
    /// An instruction references a local index that does not exist.
    InvalidLocal {
        /// The instruction.
        at: usize,
        /// The out-of-range local index.
        local: usize,
    },
    /// A local's declared array length is zero or exceeds the limit.
    InvalidArrayLength {
        /// The local index.
        local: usize,
        /// The invalid length.
        len: usize,
    },
    /// A scalar op targets an array local, or an array op targets a scalar.
    LocalKindMismatch {
        /// The instruction.
        at: usize,
        /// The mismatched local.
        local: usize,
    },
    /// A path reaches an instruction with fewer stacked values than it pops.
    StackUnderflow {
        /// The instruction.
        at: usize,
    },
    /// Two control-flow edges reach an instruction with different stack depths.
    StackDepthMismatch {
        /// The instruction.
        at: usize,
        /// The depth already recorded.
        expected: usize,
        /// The conflicting depth on another edge.
        found: usize,
    },
    /// Control can fall through past the final instruction without returning.
    InvalidFallthrough {
        /// The instruction that would fall through.
        at: usize,
    },
    /// A function has no instructions, so it cannot return.
    EmptyProgram,
}

impl fmt::Display for BytecodeValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BytecodeValidationError::InvalidMain => f.write_str("invalid `main` function index"),
            BytecodeValidationError::InvalidJump { at, target } => {
                write!(f, "invalid jump at {at}: target {target} does not exist")
            }
            BytecodeValidationError::InvalidCall { at, func } => {
                write!(f, "invalid call at {at}: function {func} does not exist")
            }
            BytecodeValidationError::CallArityMismatch {
                at,
                expected,
                found,
            } => write!(f, "call at {at} passes {found} args, expected {expected}"),
            BytecodeValidationError::InvalidString { at, index } => {
                write!(f, "invalid string index S{index} referenced at {at}")
            }
            BytecodeValidationError::InvalidLocal { at, local } => {
                write!(f, "invalid local L{local} referenced at {at}")
            }
            BytecodeValidationError::InvalidArrayLength { local, len } => {
                write!(f, "invalid array length {len} for local L{local}")
            }
            BytecodeValidationError::LocalKindMismatch { at, local } => {
                write!(f, "local-kind mismatch for L{local} at {at}")
            }
            BytecodeValidationError::StackUnderflow { at } => {
                write!(f, "operand stack underflow at {at}")
            }
            BytecodeValidationError::StackDepthMismatch {
                at,
                expected,
                found,
            } => write!(f, "stack depth mismatch at {at}: {expected} vs {found}"),
            BytecodeValidationError::InvalidFallthrough { at } => {
                write!(f, "control falls through past the end at {at}")
            }
            BytecodeValidationError::EmptyProgram => f.write_str("empty function cannot return"),
        }
    }
}

impl std::error::Error for BytecodeValidationError {}

/// Verifies a program, returning `Ok(())` if it is safe to execute.
pub fn verify(program: &BytecodeProgram) -> Result<(), BytecodeValidationError> {
    if program.main >= program.functions.len() {
        return Err(BytecodeValidationError::InvalidMain);
    }
    for func in &program.functions {
        structural_pass(program, func)?;
        stack_pass(program, func)?;
    }
    Ok(())
}

/// Per-instruction checks independent of reachability: local indices/kinds,
/// array lengths, jump-target existence, and call validity.
fn structural_pass(
    program: &BytecodeProgram,
    func: &Function,
) -> Result<(), BytecodeValidationError> {
    for (i, meta) in func.locals.iter().enumerate() {
        if let LocalKind::Array { len } = meta.kind
            && (len == 0 || len as i64 > MAX_ARRAY_LEN)
        {
            return Err(BytecodeValidationError::InvalidArrayLength { local: i, len });
        }
    }

    let n = func.code.len();
    for (at, instr) in func.code.iter().enumerate() {
        match instr.op {
            Op::ResetLocal(l) => check_local_exists(func, at, l.0)?,
            Op::LoadScalar(l) | Op::StoreScalar(l) => {
                check_local_kind(func, at, l.0, /* want_array */ false)?;
            }
            Op::LoadArray(l) | Op::StoreArray(l) => {
                check_local_kind(func, at, l.0, /* want_array */ true)?;
            }
            Op::Jump(t) | Op::JumpIfFalse(t) | Op::JumpIfTrue(t) if t >= n => {
                return Err(BytecodeValidationError::InvalidJump { at, target: t });
            }
            Op::Call { func: callee, argc } => {
                let Some(target) = program.functions.get(callee) else {
                    return Err(BytecodeValidationError::InvalidCall { at, func: callee });
                };
                if target.arity != argc {
                    return Err(BytecodeValidationError::CallArityMismatch {
                        at,
                        expected: target.arity,
                        found: argc,
                    });
                }
            }
            Op::PrintStr(index) if index >= program.strings.len() => {
                return Err(BytecodeValidationError::InvalidString { at, index });
            }
            _ => {}
        }
    }
    Ok(())
}

fn check_local_exists(
    func: &Function,
    at: usize,
    local: usize,
) -> Result<(), BytecodeValidationError> {
    if local < func.locals.len() {
        Ok(())
    } else {
        Err(BytecodeValidationError::InvalidLocal { at, local })
    }
}

fn check_local_kind(
    func: &Function,
    at: usize,
    local: usize,
    want_array: bool,
) -> Result<(), BytecodeValidationError> {
    let Some(meta) = func.locals.get(local) else {
        return Err(BytecodeValidationError::InvalidLocal { at, local });
    };
    let is_array = matches!(meta.kind, LocalKind::Array { .. });
    if is_array == want_array {
        Ok(())
    } else {
        Err(BytecodeValidationError::LocalKindMismatch { at, local })
    }
}

/// The `(pops, pushes)` effect of an op, resolving [`Op::Call`] against the
/// callee's return type.
fn effect(op: Op, program: &BytecodeProgram) -> (usize, usize) {
    match op {
        Op::Call { func, .. } => {
            let pushes = program
                .functions
                .get(func)
                .map(|f| usize::from(f.returns_value))
                .unwrap_or(0);
            (op.pops(), pushes)
        }
        _ => (op.pops(), op.pushes()),
    }
}

/// Reachability + abstract operand-stack-depth propagation over one function's
/// control-flow graph.
fn stack_pass(program: &BytecodeProgram, func: &Function) -> Result<(), BytecodeValidationError> {
    let code = &func.code;
    let n = code.len();
    if n == 0 {
        return Err(BytecodeValidationError::EmptyProgram);
    }

    let mut entry_depth: Vec<Option<usize>> = vec![None; n];
    let mut worklist: Vec<usize> = Vec::new();
    entry_depth[0] = Some(0);
    worklist.push(0);

    while let Some(i) = worklist.pop() {
        let Some(depth) = entry_depth[i] else {
            continue;
        };
        let op = code[i].op;
        let (pops, pushes) = effect(op, program);
        if depth < pops {
            return Err(BytecodeValidationError::StackUnderflow { at: i });
        }
        let out_depth = depth - pops + pushes;

        let mut push_edge =
            |succ: usize, d: usize, wl: &mut Vec<usize>| -> Result<(), BytecodeValidationError> {
                match entry_depth[succ] {
                    None => {
                        entry_depth[succ] = Some(d);
                        wl.push(succ);
                        Ok(())
                    }
                    Some(existing) if existing == d => Ok(()),
                    Some(existing) => Err(BytecodeValidationError::StackDepthMismatch {
                        at: succ,
                        expected: existing,
                        found: d,
                    }),
                }
            };

        match op {
            Op::Return | Op::ReturnVoid => { /* terminators: no successor */ }
            Op::Jump(t) => push_edge(t, out_depth, &mut worklist)?,
            Op::JumpIfFalse(t) | Op::JumpIfTrue(t) => {
                push_edge(t, out_depth, &mut worklist)?;
                let next = i + 1;
                if next >= n {
                    return Err(BytecodeValidationError::InvalidFallthrough { at: i });
                }
                push_edge(next, out_depth, &mut worklist)?;
            }
            _ => {
                let next = i + 1;
                if next >= n {
                    return Err(BytecodeValidationError::InvalidFallthrough { at: i });
                }
                push_edge(next, out_depth, &mut worklist)?;
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytecode::{Instr, LocalId, LocalMeta};
    use crate::span::Span;

    fn instr(op: Op) -> Instr {
        Instr::new(op, Span::point(0))
    }

    fn scalar_local() -> LocalMeta {
        LocalMeta {
            kind: LocalKind::Scalar,
            name: "x".into(),
        }
    }

    fn array_local(len: usize) -> LocalMeta {
        LocalMeta {
            kind: LocalKind::Array { len },
            name: "a".into(),
        }
    }

    /// A single-function program from locals and ops, returning a value.
    fn prog(locals: Vec<LocalMeta>, ops: Vec<Op>) -> BytecodeProgram {
        BytecodeProgram {
            functions: vec![Function {
                name: "main".into(),
                arity: 0,
                returns_value: true,
                locals,
                code: ops.into_iter().map(instr).collect(),
            }],
            main: 0,
            strings: Vec::new(),
        }
    }

    #[test]
    fn minimal_valid_program() {
        let p = prog(vec![], vec![Op::ConstI32(0), Op::Return]);
        assert!(verify(&p).is_ok());
    }

    #[test]
    fn b01_jump_target_equals_count() {
        let p = prog(vec![], vec![Op::Jump(2), Op::ConstI32(0)]);
        assert!(matches!(
            verify(&p),
            Err(BytecodeValidationError::InvalidJump { .. })
        ));
    }

    #[test]
    fn b02_jump_target_past_count() {
        let p = prog(vec![], vec![Op::Jump(99)]);
        assert!(matches!(
            verify(&p),
            Err(BytecodeValidationError::InvalidJump { .. })
        ));
    }

    #[test]
    fn b03_local_index_out_of_range() {
        let p = prog(vec![], vec![Op::LoadScalar(LocalId(5)), Op::Return]);
        assert!(matches!(
            verify(&p),
            Err(BytecodeValidationError::InvalidLocal { .. }
                | BytecodeValidationError::LocalKindMismatch { .. })
        ));
    }

    #[test]
    fn b04_scalar_load_on_array() {
        let p = prog(
            vec![array_local(2)],
            vec![Op::LoadScalar(LocalId(0)), Op::Return],
        );
        assert!(matches!(
            verify(&p),
            Err(BytecodeValidationError::LocalKindMismatch { .. })
        ));
    }

    #[test]
    fn b05_array_load_on_scalar() {
        let p = prog(
            vec![scalar_local()],
            vec![Op::ConstI32(0), Op::LoadArray(LocalId(0)), Op::Return],
        );
        assert!(matches!(
            verify(&p),
            Err(BytecodeValidationError::LocalKindMismatch { .. })
        ));
    }

    #[test]
    fn b06_pop_on_empty_stack() {
        let p = prog(vec![], vec![Op::Pop, Op::ConstI32(0), Op::Return]);
        assert!(matches!(
            verify(&p),
            Err(BytecodeValidationError::StackUnderflow { at: 0 })
        ));
    }

    #[test]
    fn b07_binary_with_one_value() {
        let p = prog(vec![], vec![Op::ConstI32(1), Op::Add, Op::Return]);
        assert!(matches!(
            verify(&p),
            Err(BytecodeValidationError::StackUnderflow { at: 1 })
        ));
    }

    #[test]
    fn b08_join_with_different_depths() {
        let bad = prog(
            vec![],
            vec![
                Op::ConstI32(1),
                Op::JumpIfTrue(4),
                Op::ConstI32(2),
                Op::Jump(4),
                Op::Return,
            ],
        );
        assert!(matches!(
            verify(&bad),
            Err(BytecodeValidationError::StackDepthMismatch { .. })
        ));
    }

    #[test]
    fn b09_fallthrough_past_end() {
        let p = prog(vec![], vec![Op::ConstI32(0)]);
        assert!(matches!(
            verify(&p),
            Err(BytecodeValidationError::InvalidFallthrough { at: 0 })
        ));
    }

    #[test]
    fn b10_return_without_value() {
        let p = prog(vec![], vec![Op::Return]);
        assert!(matches!(
            verify(&p),
            Err(BytecodeValidationError::StackUnderflow { at: 0 })
        ));
    }

    #[test]
    fn empty_function_rejected() {
        let p = prog(vec![], vec![]);
        assert!(matches!(
            verify(&p),
            Err(BytecodeValidationError::EmptyProgram)
        ));
    }

    #[test]
    fn invalid_array_length_rejected() {
        let p = prog(vec![array_local(0)], vec![Op::ConstI32(0), Op::Return]);
        assert!(matches!(
            verify(&p),
            Err(BytecodeValidationError::InvalidArrayLength { .. })
        ));
    }

    #[test]
    fn invalid_call_target_rejected() {
        let p = prog(
            vec![],
            vec![Op::Call { func: 9, argc: 0 }, Op::ConstI32(0), Op::Return],
        );
        assert!(matches!(
            verify(&p),
            Err(BytecodeValidationError::InvalidCall { .. })
        ));
    }

    #[test]
    fn call_arity_mismatch_rejected() {
        // Call self (main, arity 0) with one argument.
        let p = prog(
            vec![],
            vec![
                Op::ConstI32(1),
                Op::Call { func: 0, argc: 1 },
                Op::Pop,
                Op::ConstI32(0),
                Op::Return,
            ],
        );
        assert!(matches!(
            verify(&p),
            Err(BytecodeValidationError::CallArityMismatch { .. })
        ));
    }

    #[test]
    fn compiler_output_verifies() {
        for src in [
            "int main() {}",
            "int main() { return 2 + 3 * 4 - 5; }",
            "int main() { int i = 0; while (i < 3) { i = i + 1; } return i; }",
            "int add(int a, int b) { return a + b; } int main() { return add(2, 3); }",
            "void f() { return; } int main() { f(); return 0; }",
            "int fac(int n) { if (n <= 1) return 1; return n * fac(n - 1); } int main() { return fac(5); }",
        ] {
            let prog = crate::compiler::compile(src).expect("compile");
            verify(&prog).unwrap_or_else(|e| panic!("verify failed for {src:?}: {e}"));
        }
    }
}
