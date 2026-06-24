# DefinedCXX

[![Language: Rust](https://img.shields.io/badge/language-Rust-orange.svg?logo=rust)](https://www.rust-lang.org)
[![Edition: 2024](https://img.shields.io/badge/edition-2024-orange.svg?logo=rust)](https://doc.rust-lang.org/edition-guide/rust-2024/index.html)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)
[![Version: 0.2.0](https://img.shields.io/badge/version-0.2.0-informational.svg)](CHANGELOG.md)

DefinedCXX is an experimental, **C++20+-direction** compiler and reference VM written
in **safe Rust** (`#![forbid(unsafe_code)]`, zero third-party dependencies). It accepts a
small, deliberately documented C++-shaped subset and demonstrates that covered
source-level *undefined* operations can become deterministic diagnostics or traps instead
of being handed to unchecked host behavior.

> DefinedCXX is **not** a full C++20 compiler. It implements a small subset — multiple
> functions, `int`/`char`, arrays, arithmetic, control flow, and `std::cout` output via a
> bundled `<iostream>` — with every covered undefined operation turned into a diagnostic
> or trap. See [Non-goals](#non-goals).

## The guarantee

For an **accepted** source program, the reference VM does exactly one of:

1. executes per the documented subset semantics and returns an `i32`;
2. rejects the program with a lexical, parse, or semantic diagnostic;
3. stops at a documented resource limit (instruction fuel, call depth, or output size); or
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
./target/release/defcxx examples/hello.cpp        # -> Hello, world!
./target/release/defcxx examples/factorial.cpp    # -> 5! = 120
./target/release/defcxx examples/sum.cpp          # -> program returned 28
./target/release/defcxx --check examples/sum.cpp  # -> accepted: examples/sum.cpp
./target/release/defcxx --emit-bytecode examples/sum.cpp
```

Program `std::cout` output is written to stdout; the `program returned N` line is a tool
diagnostic on stderr, so piping program output stays clean.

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

- **Functions:** a required `int main()`, plus additional `int`/`char`/`void` functions
  with parameters, prototypes, and calls; recursion and mutual recursion (a checked call
  stack with a configurable depth limit). Non-`void`, non-`main` functions must return on
  every path; `main` falls through to `return 0`.
- **Types:** signed 32-bit `int` and `char` (an integer character value that promotes to
  `int` in arithmetic); `true`/`false` are `int` `1`/`0`.
- **Locals:** scalar `int`/`char` and fixed-length `int[N]` arrays (positive `N`); reads
  of uninitialized scalars or elements trap. Declarations restart a local's lifetime each
  time control reaches them (including inside loops).
- **Literals:** decimal integers, character literals (`'a'`, `'\n'`, `'\0'`, …), and
  string literals (`"..."` with `\n \t \r \\ \" \' \0`).
- **Expressions:** the above literals, scalar/array reads, calls, parentheses, unary
  `+ - !`, `* / %`, `+ -`, `< <= > >=`, `== !=`, and short-circuiting `&& ||`, with
  conventional C++ precedence. Comparisons and logical results normalize to `0`/`1`.
- **Statements:** blocks, declarations, assignments, expression statements, `return`
  (with or without a value), `if`/`else` (nearest-`if` dangling-else), `while`, and the
  empty statement.
- **Preprocessor:** `#include <iostream>` / `#include "..."` of the bundled headers only
  (no macros or conditionals).
- **Output:** `std::cout << ...` of strings, `int` (decimal), and `char`, plus
  `std::endl`, chained left-to-right. These are compiler intrinsics enabled by
  `#include <iostream>`; output is captured deterministically and size-bounded.
- **Integer-literal boundary:** `2147483648` is accepted only as the operand of unary `-`
  (yielding `-2147483648`); any other literal outside the `i32` range is rejected.

All source arithmetic uses explicit checked semantics; release and debug behavior agree.

## Pipeline

`source → preprocessor → lexer → parser → AST → semantic analysis → checked bytecode →
verifier → VM`. The VM never trusts arbitrary bytecode: a structural verifier validates
locals, jump/call targets, string-pool indices, and operand-stack discipline before
execution.

## Non-goals

Intentionally **not** supported: macros / `#define` / conditional compilation; real system
headers; floating point or other scalar types; general pointers, references, or casts;
dynamic allocation; structs/classes, templates, exceptions, or the broader standard
library; `cin`/input; general operator overloading or user namespaces (`std::cout` and
`operator<<` are intrinsics, not a stream library); native backends (LLVM/Cranelift/Wasm);
FFI, inline assembly, or binary plugins. Unsupported constructs are diagnosed, not
partially interpreted.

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
