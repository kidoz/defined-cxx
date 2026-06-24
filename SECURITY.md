# Security and safety guarantee

DefinedCXX is a safe-Rust compiler and reference VM for a small, documented C++-shaped
subset. This document states what the project guarantees, what it does not, and how to
report issues.

## The guarantee

For a program that DefinedCXX **accepts**, the reference VM does exactly one of:

1. executes per the documented subset semantics and returns an `i32`;
2. rejects the program with a lexical, parse, or semantic diagnostic;
3. stops at a documented resource limit (instruction fuel); or
4. **traps before** performing a covered operation that would be undefined in ordinary
   C++ execution.

Covered undefined operations that become deterministic traps:

- signed integer overflow (`+`, `-`, `*`, unary `-`, and `INT_MIN / -1`, `INT_MIN % -1`);
- division by zero and remainder by zero;
- reads of uninitialized scalars or array elements;
- out-of-bounds (negative or `>=` length) array loads and stores.

All source arithmetic uses explicit Rust checked operations; behavior is identical in
debug and release builds and does not depend on profile overflow checks. Array indices are
validated for nonnegativity and bounds before any access — `Vec` panics are never used as
language traps. A trapping instruction never leaves an observable partial state change.

## Trust boundary

The guarantee applies only to:

- syntax and semantics explicitly accepted by this MVP;
- the checked bytecode produced by the compiler or accepted by its structural verifier;
- execution by the DefinedCXX reference VM;
- first-party crates, which all declare `#![forbid(unsafe_code)]`.

The VM does **not** trust arbitrary bytecode: verification runs as a separate pass before
every execution path and returns a structured validation error instead of panicking.

The guarantee does **not** claim that the Rust compiler, its standard library, the
operating system, the hardware, or any external tool is defect-free, and it does **not**
claim full C++20 conformance or elimination of every form of undefined behavior. It
demonstrates an end-to-end checked architecture for a defined subset.

## First-party code policy

- No first-party `unsafe`, FFI, inline assembly, build scripts, procedural macros, or
  dynamically loaded code in the trusted path.
- No third-party runtime dependencies.
- Determinism: no path depends on network access, wall-clock time, thread scheduling,
  locale, or hash-iteration order.

## Reporting

This is an experimental research project. Please open an issue describing the input, the
observed behavior, and the expected behavior. A reproducible source program (or a directly
constructed bytecode test) that causes a Rust panic in a covered path, or that bypasses a
documented trap, is especially valuable.
