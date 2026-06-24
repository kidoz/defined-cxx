# Changelog

All notable changes to DefinedCXX are documented here. This project adheres to semantic
versioning for its public library API and CLI contract.

## 0.2.0 — base C++ with bundled headers

Extends the MVP toward base C++: a preprocessor, user-defined functions, `char` and string
literals, and `std::cout` output via a bundled `<iostream>`. All 0.1.0 guarantees hold;
new runtime surfaces are bounded, deterministic resource limits.

### Added

- **Preprocessor:** `#include <name>` / `#include "name"` expansion of a bundled intrinsic
  prelude, with a source map so diagnostics and traps render against the right origin
  (user file vs header). Unknown headers, unsupported directives, and include cycles are
  diagnostics. No macros or conditionals.
- **Functions:** multiple functions with `int`/`char`/`void` returns, parameters,
  prototypes, and calls; recursion and mutual recursion. A VM call stack with a
  configurable max depth (`CallDepthExceeded`). Definite-return checking for non-`void`,
  non-`main` functions.
- **`char` type and literals:** `char` variables/params/returns (promoting to `int` in
  arithmetic) and character literals with escapes.
- **String literals:** `"..."` with escapes, interned into a per-program string pool.
- **`<iostream>` intrinsics:** `std::cout << ...` for strings, `int`, and `char`, plus
  `std::endl`, chained left-to-right; `<<` and `::` tokens and qualified-name parsing.
  `std::cout` requires `#include <iostream>`. Output is captured in the VM, size-bounded
  (`OutputLimitExceeded`), and written to stdout by the CLI (the return-value line moves to
  stderr).
- New ops (`call`, `return_void`, `print_int`/`print_char`/`print_str`), verifier checks
  for call targets/arity and string-pool indices, and `Execution::output`.
- Examples `hello.cpp` and `factorial.cpp`.

### Changed

- `BytecodeProgram` is now a set of functions plus a string pool (was a single code/locals
  pair). `Execution` carries captured `output`. `VmConfig` gains `max_call_depth` and
  `max_output_bytes`.
- With functions first-class, a lone non-`main` function or a duplicate `main` is a
  semantic error (was a parse error); both are still rejected with exit code `2`.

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
