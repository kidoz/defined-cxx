# DefinedCXX

[![Language: Rust](https://img.shields.io/badge/language-Rust-orange.svg?logo=rust)](https://www.rust-lang.org)
[![Edition: 2024](https://img.shields.io/badge/edition-2024-orange.svg?logo=rust)](https://doc.rust-lang.org/edition-guide/rust-2024/index.html)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

DefinedCXX is an experimental, **C++20+-direction** compiler and reference VM written
in **safe Rust** (`#![forbid(unsafe_code)]`, zero third-party dependencies). It accepts a
small, deliberately documented C++-shaped subset and demonstrates that covered
source-level *undefined* operations can become deterministic diagnostics or traps instead
of being handed to unchecked host behavior.

> DefinedCXX is **not** a full C++20 compiler. It implements a tiny subset (one `int
> main()`, `int` scalars and arrays, arithmetic, comparisons, `if`/`while`). See
> [Non-goals](#non-goals).

## The guarantee

For an **accepted** source program, the reference VM does exactly one of:

1. executes per the documented subset semantics and returns an `i32`;
2. rejects the program with a lexical, parse, or semantic diagnostic;
3. stops at a documented resource limit (instruction fuel); or
4. **traps before** performing a covered operation that would be undefined in ordinary
   C++ — signed overflow, division/remainder by zero, an uninitialized read, or an
   out-of-bounds array access.

The guarantee covers the accepted subset, the checked bytecode, the DefinedCXX VM, and
first-party safe-Rust code only. It does not claim the Rust compiler, standard library,
OS, or hardware are defect-free. See [`SECURITY.md`](SECURITY.md) for the full trust
boundary.

## Build and run

```sh
cargo build --release
./target/release/defcxx examples/sum.cpp          # -> program returned 28
./target/release/defcxx --check examples/sum.cpp  # -> accepted: examples/sum.cpp
./target/release/defcxx --emit-bytecode examples/sum.cpp
```

Trapping examples (each exits with code `3`):

```sh
./target/release/defcxx examples/overflow.cpp   # signed integer overflow
./target/release/defcxx examples/bounds.cpp     # array index out of bounds
./target/release/defcxx examples/uninit.cpp     # read of uninitialized value
```

### CLI

```text
defcxx [OPTIONS] <source.cpp>

OPTIONS:
    --check             Parse and semantically check without executing
    --emit-bytecode     Print checked bytecode before execution
    --fuel <N>          Set positive VM instruction fuel
    -h, --help          Print help
    -V, --version       Print version
```

| Exit code | Meaning |
|---:|---|
| `0` | help/version, successful `--check`, or successful execution |
| `2` | CLI usage error, file I/O error, or source compile diagnostic |
| `3` | runtime safety trap or execution-limit trap |

## Supported language subset

- One translation unit: `int main() { ... }` (no parameters, includes, or other
  functions).
- Types: signed 32-bit `int` only; `true`/`false` are `int` `1`/`0`.
- Locals: scalar `int` and fixed-length `int[N]` arrays (positive `N`); reads of
  uninitialized scalars or elements trap. Declarations restart a local's lifetime each
  time control reaches them (including inside loops).
- Expressions: integer literals, `true`/`false`, scalar and array reads, parentheses,
  unary `+ - !`, `* / %`, `+ -`, `< <= > >=`, `== !=`, and short-circuiting `&& ||`, with
  conventional C++ precedence. Comparisons and logical results normalize to `0`/`1`.
- Statements: blocks, declarations, assignments, expression statements, `return`,
  `if`/`else` (nearest-`if` dangling-else), `while`, and the empty statement.
- Integer-literal boundary: `2147483648` is accepted only as the operand of unary `-`
  (yielding `-2147483648`); any other literal outside the `i32` range is rejected.

All source arithmetic uses explicit checked semantics; release and debug behavior agree.

## Pipeline

`source → lexer → parser → AST → semantic analysis → checked bytecode → verifier → VM`.
The VM never trusts arbitrary bytecode: a structural verifier validates locals, jump
targets, and operand-stack discipline before execution.

## Non-goals

For 0.1.0 there is intentionally **no**: preprocessor/includes/macros; functions other
than `main`; floating point or other scalar types; pointers, references, casts, or dynamic
allocation; structs/classes, templates, exceptions, or the standard library; native
backends (LLVM/Cranelift/Wasm); FFI, inline assembly, or binary plugins. Unsupported
constructs are diagnosed, not partially interpreted. See
[`docs/IMPLEMENTATION_STATUS.md`](docs/IMPLEMENTATION_STATUS.md).

## Development

Safe Rust only (`#![forbid(unsafe_code)]`), zero third-party dependencies. The required
gates are:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --locked
cargo test --release --locked
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --document-private-items
cargo build --release --locked --offline
```

## License

[MIT](LICENSE).
