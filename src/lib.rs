//! DefinedCXX — a safe-Rust, end-to-end checked compiler and reference VM for a
//! small, documented C++-shaped language subset.
//!
//! For every accepted program the implementation does exactly one of:
//! executes per the documented subset semantics and returns an `i32`, reports a
//! source [`Diagnostic`], stops at a documented resource limit, or traps before
//! a covered C++ undefined operation runs on the host. See the crate `README`
//! and `SECURITY.md` for the precise guarantee boundary.
//!
//! This is **not** a full C++20 compiler; see the documented non-goals.
#![forbid(unsafe_code)]

pub mod ast;
pub mod bytecode;
pub mod compiler;
pub mod diagnostic;
pub mod lexer;
pub mod parser;
pub mod prelude;
pub mod preprocess;
pub mod span;
pub mod token;
pub mod verifier;
pub mod vm;

pub use bytecode::BytecodeProgram;
pub use diagnostic::{Diagnostic, Phase};
pub use preprocess::{Preprocessed, preprocess};
pub use span::Span;
pub use verifier::BytecodeValidationError;
pub use vm::{Execution, TrapKind, VmConfig, VmError};

use std::fmt;

/// Compiles already-preprocessed source to checked bytecode, or returns the
/// first source [`Diagnostic`] (whose span is in combined-source coordinates;
/// render it with [`Preprocessed::render`]).
pub fn compile_preprocessed(pp: &Preprocessed) -> Result<BytecodeProgram, Diagnostic> {
    compiler::compile_with(pp.source(), pp.included("iostream"))
}

/// Compiles source text to checked bytecode, or returns the first source
/// [`Diagnostic`].
///
/// This preprocesses (`#include` expansion), then runs the lexer, parser, and
/// semantic/lowering pass. The returned program has not yet been verified;
/// prefer [`run_source`] for execution, which verifies before running. The
/// input is labeled `<input>`; use [`preprocess()`] + [`compile_preprocessed`]
/// when you need origin-accurate diagnostic rendering.
pub fn compile_source(source: &str) -> Result<BytecodeProgram, Diagnostic> {
    let pp = preprocess::preprocess("<input>", source)?;
    compiler::compile_with(pp.source(), pp.included("iostream"))
}

/// Compiles, verifies, and executes source text, returning the result or a
/// categorized [`RunError`].
pub fn run_source(source: &str, config: VmConfig) -> Result<Execution, RunError> {
    let pp = preprocess::preprocess("<input>", source).map_err(RunError::Compile)?;
    let program =
        compiler::compile_with(pp.source(), pp.included("iostream")).map_err(RunError::Compile)?;
    verifier::verify(&program).map_err(RunError::Invalid)?;
    vm::run(&program, config).map_err(RunError::Runtime)
}

/// A categorized failure from [`run_source`].
///
/// The three categories are kept distinct and map to the documented CLI exit
/// codes via [`RunError::exit_code`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunError {
    /// A lexical, parse, or semantic source diagnostic.
    Compile(Diagnostic),
    /// The compiled bytecode failed verification (an internal inconsistency for
    /// source input; never expected from [`compile_source`]).
    Invalid(BytecodeValidationError),
    /// A runtime trap, resource limit, or internal VM error.
    Runtime(VmError),
}

impl RunError {
    /// The CLI exit code for this failure: `2` for compile/validation/internal
    /// errors, `3` for a runtime safety or execution-limit trap.
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        match self {
            RunError::Compile(_) | RunError::Invalid(_) => 2,
            RunError::Runtime(VmError::Internal { .. }) => 2,
            RunError::Runtime(VmError::Trap { .. }) => 3,
        }
    }

    /// Renders the failure against the given file name and source text, with a
    /// source location and caret where one applies.
    #[must_use]
    pub fn render(&self, file: &str, source: &str) -> String {
        match self {
            RunError::Compile(d) => d.render(file, source),
            RunError::Invalid(e) => format!("{file}: internal bytecode error: {e}"),
            RunError::Runtime(VmError::Trap { kind, span }) => {
                let label = if kind.is_resource_limit() {
                    "resource limit"
                } else {
                    "runtime trap"
                };
                diagnostic::render_snippet(file, source, *span, label, kind.message())
            }
            RunError::Runtime(VmError::Internal { message, span }) => {
                diagnostic::render_snippet(file, source, *span, "internal error", message)
            }
        }
    }
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::Compile(d) => write!(f, "{d}"),
            RunError::Invalid(e) => write!(f, "{e}"),
            RunError::Runtime(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for RunError {}
