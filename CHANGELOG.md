# Changelog

All notable changes to DefinedCXX are documented here. This project adheres to semantic
versioning for its public library API and CLI contract.

## 0.1.0 — initial MVP

First end-to-end release: a safe-Rust checked compiler and reference VM for a small,
documented C++-shaped subset.

### Added

- **Front end:** ASCII lexer (comments, decimal literals with checked accumulation,
  keywords, operators), recursive-descent parser for `int main() { ... }` with the
  conventional C++ precedence ladder, nearest-`if` dangling-else, and trailing-token
  rejection.
- **Semantics & IR:** lexical scopes with shadowing and same-scope redeclaration
  rejection, scalar/array distinction, array-size and initializer validation, and
  AST-to-bytecode lowering with short-circuit control flow for `&&`/`||`.
- **Checked bytecode** with immutable local metadata, a deterministic textual dump, and a
  structural verifier (local indices/kinds, jump targets, operand-stack depth agreement,
  fallthrough).
- **Reference VM** with explicit checked arithmetic, validated array indexing, explicit
  uninitialized state, per-declaration lifetime reset, and a positive instruction-fuel
  limit kept distinct from source-level traps.
- **Public API:** `compile_source`, `run_source`, `VmConfig`, `Execution`, and
  category-preserving `Diagnostic` / `BytecodeValidationError` / `TrapKind` / `RunError`.
- **CLI `defcxx`:** `--check`, `--emit-bytecode`, `--fuel <N>`, `--help`, `--version`, with
  exit codes `0`/`2`/`3` and located diagnostics.
- Examples (`sum`, `overflow`, `bounds`, `uninit`), library/CLI integration tests,
  invalid-bytecode tests, and CI for fmt/clippy/debug-tests/release-tests/rustdoc.

### Notes

- Project identity established as package/library `definedcxx`, binary `defcxx`.
- Built on Rust edition 2024 (minimum supported Rust version 1.96).
- Documented choices: `2147483648` is accepted only as the operand of unary `-`; trailing
  commas in array initializers are accepted; remainder-by-zero is a distinct trap
  category.
