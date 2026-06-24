//! Library integration tests that drive only the public DefinedCXX API:
//! source-to-result, source-to-trap, lifetime-reset, and compile-diagnostic
//! cases from `ACCEPTANCE_TESTS.md`.
#![forbid(unsafe_code)]

use definedcxx::{Phase, RunError, TrapKind, VmConfig, VmError, compile_source, run_source};

/// Runs a program and returns its captured `std::cout` output as a string.
fn output(src: &str) -> String {
    match run_source(src, VmConfig::default()) {
        Ok(exec) => String::from_utf8(exec.output).expect("utf8 output"),
        Err(e) => panic!("expected success for {src:?}, got {e}"),
    }
}

fn value(src: &str) -> i32 {
    match run_source(src, VmConfig::default()) {
        Ok(exec) => exec.value,
        Err(e) => panic!("expected success for {src:?}, got {e}"),
    }
}

fn trap(src: &str) -> TrapKind {
    match run_source(src, VmConfig::default()) {
        Err(RunError::Runtime(VmError::Trap { kind, .. })) => kind,
        other => panic!("expected trap for {src:?}, got {other:?}"),
    }
}

fn diagnostic_phase(src: &str) -> Phase {
    match compile_source(src) {
        Err(d) => d.phase,
        Ok(_) => panic!("expected a diagnostic for {src:?}"),
    }
}

// --- Section 3: source-to-result ---

#[test]
fn source_to_result_cases() {
    assert_eq!(value("int main() {}"), 0); // A-01
    assert_eq!(value("int main() { return 2 + 3 * 4 - 5; }"), 9); // A-02
    assert_eq!(value("int main() { return -(2 + 3) + +8; }"), 3); // A-03
    assert_eq!(
        value("int main() { return (3 < 4) + (4 == 4) + (9 != 9); }"),
        2
    ); // A-04
    assert_eq!(value("int main() { if (-7) return 11; return 22; }"), 11); // A-05
    assert_eq!(value("int main() { return false && (1 / 0); }"), 0); // A-06
    assert_eq!(value("int main() { return true || (1 / 0); }"), 1); // A-07
    assert_eq!(
        value(
            "int main() { int i = 0; int total = 0; while (i < 10) { total = total + i; i = i + 1; } return total; }"
        ),
        45
    ); // A-08
    assert_eq!(
        value("int main() { int x = 3; { int x = 9; x = x + 1; } return x; }"),
        3
    ); // A-09
    assert_eq!(
        value("int main() { int a[4] = {10, 20}; return a[0] + a[1] + a[2] + a[3]; }"),
        30
    ); // A-10
    assert_eq!(
        value("int main() { int a[3]; a[1] = 17; return a[1]; }"),
        17
    ); // A-11
    assert_eq!(
        value("/* header */ int main() { int a[3] = {1, 2, 3,}; return a[2]; }"),
        3
    ); // A-12
}

// --- Section 4: source-level traps ---

#[test]
fn trap_cases() {
    assert_eq!(
        trap("int main() { return 2147483647 + 1; }"),
        TrapKind::SignedOverflow
    ); // T-01
    assert_eq!(
        trap("int main() { return -2147483648 - 1; }"),
        TrapKind::SignedOverflow
    ); // T-02
    assert_eq!(
        trap("int main() { return 50000 * 50000; }"),
        TrapKind::SignedOverflow
    ); // T-03
    assert_eq!(
        trap("int main() { return -(-2147483648); }"),
        TrapKind::SignedOverflow
    ); // T-04
    assert_eq!(
        trap("int main() { return 1 / 0; }"),
        TrapKind::DivisionByZero
    ); // T-05
    assert_eq!(
        trap("int main() { return 1 % 0; }"),
        TrapKind::RemainderByZero
    ); // T-06
    assert_eq!(
        trap("int main() { return -2147483648 / -1; }"),
        TrapKind::SignedOverflow
    ); // T-07
    assert_eq!(
        trap("int main() { return -2147483648 % -1; }"),
        TrapKind::SignedOverflow
    ); // T-08
    assert_eq!(
        trap("int main() { int x; return x; }"),
        TrapKind::UninitializedRead
    ); // T-09
    assert_eq!(
        trap("int main() { int a[2]; a[0] = 1; return a[1]; }"),
        TrapKind::UninitializedRead
    ); // T-10
    assert_eq!(
        trap("int main() { int a[2]; a[0]=1; return a[0 - 1]; }"),
        TrapKind::OutOfBounds
    ); // T-11
    assert_eq!(
        trap("int main() { int a[2]; a[0]=1; return a[2]; }"),
        TrapKind::OutOfBounds
    ); // T-12
    assert_eq!(
        trap("int main() { int a[2]; a[0 - 1] = 3; return 0; }"),
        TrapKind::OutOfBounds
    ); // T-13
    assert_eq!(
        trap("int main() { int a[2]; a[2] = 3; return 0; }"),
        TrapKind::OutOfBounds
    ); // T-14
}

// --- Section 5: lifetime-reset cases ---

#[test]
fn lifetime_reset_cases() {
    // L-01: scalar declaration inside a loop resets initialization.
    assert_eq!(
        trap(
            "int main() { int i = 0; while (i < 2) { int x; if (i == 0) x = 7; else return x; i = i + 1; } return 0; }"
        ),
        TrapKind::UninitializedRead
    );
    // L-02: array declaration inside a loop resets every element.
    assert_eq!(
        trap(
            "int main() { int i = 0; while (i < 2) { int a[2]; if (i == 0) a[1] = 9; else return a[1]; i = i + 1; } return 0; }"
        ),
        TrapKind::UninitializedRead
    );
}

// --- Section 6: compile diagnostics ---

#[test]
fn diagnostic_cases() {
    assert_eq!(diagnostic_phase(""), Phase::Parse); // D-01
    assert_eq!(diagnostic_phase("int main() { @ }"), Phase::Lexical); // D-02
    assert_eq!(
        diagnostic_phase("int main() { /* unterminated"),
        Phase::Lexical
    ); // D-03
    // D-04/D-05: with functions now first-class (0.2.0), a lone non-`main`
    // function and a duplicate `main` are semantic errors (no `main` / already
    // defined) rather than parse errors. They are still rejected (exit 2).
    assert_eq!(diagnostic_phase("int other() {}"), Phase::Semantic); // D-04
    assert_eq!(
        diagnostic_phase("int main() {} int main() {}"),
        Phase::Semantic
    ); // D-05
    assert_eq!(diagnostic_phase("int main() { return 1 }"), Phase::Parse); // D-06
    assert_eq!(
        diagnostic_phase("int main() { return x; }"),
        Phase::Semantic
    ); // D-07
    assert_eq!(
        diagnostic_phase("int main() { int x; int x; }"),
        Phase::Semantic
    ); // D-08
    assert_eq!(
        diagnostic_phase("int main() { int x; return x[0]; }"),
        Phase::Semantic
    ); // D-09
    assert_eq!(
        diagnostic_phase("int main() { int a[2]; return a; }"),
        Phase::Semantic
    ); // D-10
    assert_eq!(
        diagnostic_phase("int main() { int a[0]; }"),
        Phase::Semantic
    ); // D-11
    assert_eq!(
        diagnostic_phase("int main() { int a[2] = {1, 2, 3}; }"),
        Phase::Semantic
    ); // D-12
    assert_eq!(
        diagnostic_phase("int main() { int x = {1}; }"),
        Phase::Semantic
    ); // D-13
    assert_eq!(
        diagnostic_phase("int main() { int a[2] = 3; }"),
        Phase::Semantic
    ); // D-14
    // D-15: documented rule — `2147483648` as a bare literal is a semantic
    // out-of-range error; larger magnitudes are lexical.
    assert_eq!(
        diagnostic_phase("int main() { return 2147483648; }"),
        Phase::Semantic
    );
    assert_eq!(
        diagnostic_phase("int main() { return 9999999999; }"),
        Phase::Lexical
    );
}

// --- Section 8: fuel ---

#[test]
fn fuel_exhaustion_is_a_trap() {
    let src = "int main() { int i = 0; while (i < 1000000000) { i = i + 1; } return i; }";
    match run_source(
        src,
        VmConfig {
            fuel: 100,
            ..VmConfig::default()
        },
    ) {
        Err(RunError::Runtime(VmError::Trap { kind, .. })) => {
            assert_eq!(kind, TrapKind::FuelExhausted);
        }
        other => panic!("expected fuel trap, got {other:?}"),
    }
}

// --- 0.2.0: functions, parameters, calls ---

#[test]
fn function_call_with_arguments() {
    let src =
        "int add(int a, int b) { return a + b; } int main() { return add(2, 3) + add(10, 20); }";
    assert_eq!(value(src), 35);
}

#[test]
fn recursion_factorial() {
    let src = "int fac(int n) { if (n <= 1) return 1; return n * fac(n - 1); } int main() { return fac(5); }";
    assert_eq!(value(src), 120);
}

#[test]
fn mutual_recursion_even_odd() {
    let src = "
        int is_even(int n);
        int is_odd(int n) { if (n == 0) return 0; return is_even(n - 1); }
        int is_even(int n) { if (n == 0) return 1; return is_odd(n - 1); }
        int main() { return is_even(10) + is_odd(7); }";
    assert_eq!(value(src), 2);
}

#[test]
fn void_function_runs() {
    // A void function with side-effect-free body; main still returns a value.
    let src = "void noop() { return; } int main() { noop(); return 42; }";
    assert_eq!(value(src), 42);
}

#[test]
fn arguments_are_checked() {
    // Overflow inside a callee traps just like in main.
    let src = "int boom(int x) { return x + 1; } int main() { return boom(2147483647); }";
    assert_eq!(trap(src), TrapKind::SignedOverflow);
}

#[test]
fn unbounded_recursion_hits_call_depth() {
    let src = "int rec(int n) { return rec(n) + 1; } int main() { return rec(0); }";
    match run_source(src, VmConfig::default()) {
        Err(RunError::Runtime(VmError::Trap { kind, .. })) => {
            assert_eq!(kind, TrapKind::CallDepthExceeded);
        }
        other => panic!("expected call-depth trap, got {other:?}"),
    }
}

#[test]
fn no_main_is_semantic_error() {
    assert_eq!(
        diagnostic_phase("int helper() { return 0; }"),
        Phase::Semantic
    );
}

#[test]
fn wrong_argument_count_rejected() {
    assert_eq!(
        diagnostic_phase("int f(int a) { return a; } int main() { return f(1, 2); }"),
        Phase::Semantic
    );
}

#[test]
fn non_void_fallthrough_rejected() {
    assert_eq!(
        diagnostic_phase("int f(int a) { a = a + 1; } int main() { return f(1); }"),
        Phase::Semantic
    );
}

#[test]
fn void_value_used_as_int_rejected() {
    assert_eq!(
        diagnostic_phase("void f() {} int main() { return f(); }"),
        Phase::Semantic
    );
}

// --- 0.2.0: char and string literals ---

#[test]
fn char_literal_value() {
    assert_eq!(value("int main() { return 'A'; }"), 65);
}

#[test]
fn char_promotes_in_arithmetic() {
    assert_eq!(value("int main() { return 'a' + 1; }"), 98);
}

#[test]
fn char_variable_and_param() {
    assert_eq!(value("int main() { char c = 'z'; return c; }"), 122);
    assert_eq!(
        value("int ord(char c) { return c; } int main() { return ord('!'); }"),
        33
    );
}

#[test]
fn char_returning_function() {
    assert_eq!(
        value("char first() { return 'Q'; } int main() { return first(); }"),
        81
    );
}

#[test]
fn escape_in_char_literal() {
    assert_eq!(value("int main() { return '\\n'; }"), 10);
}

#[test]
fn char_array_rejected() {
    assert_eq!(
        diagnostic_phase("int main() { char a[3]; }"),
        Phase::Semantic
    );
}

#[test]
fn string_literal_use_rejected_for_now() {
    // Until <iostream> support lands, a string literal cannot be used as a value.
    assert_eq!(
        diagnostic_phase("int main() { return \"hi\"; }"),
        Phase::Semantic
    );
}

// --- 0.2.0: <iostream> output ---

#[test]
fn cout_hello_world() {
    let src = "#include <iostream>\nint main() { std::cout << \"Hello, world!\\n\"; return 0; }";
    assert_eq!(output(src), "Hello, world!\n");
}

#[test]
fn cout_chains_strings_ints_and_endl() {
    let src =
        "#include <iostream>\nint main() { std::cout << \"sum=\" << 28 << std::endl; return 0; }";
    assert_eq!(output(src), "sum=28\n");
}

#[test]
fn cout_prints_char_as_character() {
    let src = "#include <iostream>\nint main() { char c = 'A'; std::cout << c << 66; return 0; }";
    // 'A' prints as the character, 66 prints as the number.
    assert_eq!(output(src), "A66");
}

#[test]
fn cout_from_helper_function() {
    let src = "#include <iostream>\nvoid greet() { std::cout << \"hi\"; } int main() { greet(); greet(); return 0; }";
    assert_eq!(output(src), "hihi");
}

#[test]
fn cout_requires_include() {
    // Without `#include <iostream>`, `std::cout` is not in scope.
    assert_eq!(
        diagnostic_phase("int main() { std::cout << 1; return 0; }"),
        Phase::Semantic
    );
}

#[test]
fn shift_on_non_stream_rejected() {
    assert_eq!(
        diagnostic_phase("#include <iostream>\nint main() { return 1 << 2; }"),
        Phase::Semantic
    );
}

#[test]
fn output_is_deterministic() {
    let src = "#include <iostream>\nint main() { int i = 0; while (i < 3) { std::cout << i; i = i + 1; } return 0; }";
    assert_eq!(output(src), "012");
}

#[test]
fn determinism_across_runs() {
    let src = "int main() { int i = 0; while (i < 100) { i = i + 1; } return i; }";
    let a = run_source(src, VmConfig::default()).expect("run a");
    let b = run_source(src, VmConfig::default()).expect("run b");
    assert_eq!(a, b);
}
