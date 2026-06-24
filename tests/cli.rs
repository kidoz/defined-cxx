//! CLI contract tests: exit codes, output, and rendered diagnostics, exercised
//! against the built `defcxx` binary.
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

/// Path to the binary under test, provided by Cargo.
fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_defcxx")
}

/// Absolute path to a committed example program.
fn example(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join(name)
}

fn run(args: &[&str]) -> Output {
    Command::new(bin())
        .args(args)
        .output()
        .expect("failed to spawn defcxx")
}

fn code(out: &Output) -> i32 {
    out.status.code().expect("process terminated by signal")
}

/// Writes `content` to a uniquely named temp file and runs the binary on it,
/// returning the output. The file is removed afterward.
fn run_source_file(content: &str, extra: &[&str]) -> Output {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("defcxx_cli_{}_{n}.cpp", std::process::id()));
    std::fs::write(&path, content).expect("write temp source");
    let mut args: Vec<&str> = extra.to_vec();
    let path_str = path.to_string_lossy().to_string();
    args.push(&path_str);
    let out = run(&args);
    let _ = std::fs::remove_file(&path);
    out
}

#[test]
fn version_exits_zero() {
    let out = run(&["--version"]);
    assert_eq!(code(&out), 0);
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "defcxx 0.1.0");
}

#[test]
fn help_lists_options_and_exits_zero() {
    let out = run(&["--help"]);
    assert_eq!(code(&out), 0);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("--check"));
    assert!(stdout.contains("--emit-bytecode"));
    assert!(stdout.contains("--fuel <N>"));
}

#[test]
fn successful_run_prints_return_value() {
    let out = run(&[example("sum.cpp").to_str().unwrap()]);
    assert_eq!(code(&out), 0);
    // The return value is a tool diagnostic on stderr; stdout is program output.
    assert!(String::from_utf8_lossy(&out.stderr).contains("program returned 28"));
}

#[test]
fn check_reports_accepted_without_executing() {
    let out = run(&["--check", example("sum.cpp").to_str().unwrap()]);
    assert_eq!(code(&out), 0);
    assert!(String::from_utf8_lossy(&out.stdout).contains("accepted"));
}

#[test]
fn check_does_not_execute_trapping_program() {
    let out = run(&["--check", example("overflow.cpp").to_str().unwrap()]);
    assert_eq!(code(&out), 0);
}

#[test]
fn emit_bytecode_is_deterministic_and_checked() {
    let path = example("sum.cpp");
    let a = run(&["--emit-bytecode", path.to_str().unwrap()]);
    let b = run(&["--emit-bytecode", path.to_str().unwrap()]);
    assert_eq!(code(&a), 0);
    assert_eq!(a.stdout, b.stdout, "bytecode dump must be deterministic");
    assert!(String::from_utf8_lossy(&a.stdout).contains("add.checked"));
    assert!(String::from_utf8_lossy(&a.stderr).contains("program returned 28"));
}

#[test]
fn overflow_traps_with_exit_three() {
    let out = run(&[example("overflow.cpp").to_str().unwrap()]);
    assert_eq!(code(&out), 3);
    assert!(String::from_utf8_lossy(&out.stderr).contains("signed integer overflow"));
}

#[test]
fn bounds_traps_with_exit_three() {
    let out = run(&[example("bounds.cpp").to_str().unwrap()]);
    assert_eq!(code(&out), 3);
    let stderr = String::from_utf8_lossy(&out.stderr).to_lowercase();
    assert!(stderr.contains("out of bounds"));
}

#[test]
fn diagnostic_points_at_failing_expression() {
    let out = run(&[example("overflow.cpp").to_str().unwrap()]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    // Header carries a 1-based line:col, and a caret line follows.
    assert!(stderr.contains("overflow.cpp:3:"));
    assert!(stderr.contains('^'));
}

#[test]
fn fuel_zero_is_usage_error() {
    let out = run(&["--fuel", "0", example("sum.cpp").to_str().unwrap()]);
    assert_eq!(code(&out), 2);
}

#[test]
fn fuel_non_numeric_is_usage_error() {
    let out = run(&["--fuel", "abc", example("sum.cpp").to_str().unwrap()]);
    assert_eq!(code(&out), 2);
}

#[test]
fn missing_source_is_usage_error() {
    assert_eq!(code(&run(&[])), 2);
}

#[test]
fn two_sources_is_usage_error() {
    let out = run(&[
        example("sum.cpp").to_str().unwrap(),
        example("overflow.cpp").to_str().unwrap(),
    ]);
    assert_eq!(code(&out), 2);
}

#[test]
fn unknown_option_is_usage_error() {
    let out = run(&["--nope", example("sum.cpp").to_str().unwrap()]);
    assert_eq!(code(&out), 2);
}

#[test]
fn nonexistent_file_is_io_error() {
    let out = run(&["definitely_missing_source_file.cpp"]);
    assert_eq!(code(&out), 2);
    assert!(!out.stderr.is_empty());
}

#[test]
fn compile_diagnostic_exits_two() {
    let out = run_source_file("int main() { return 1 }", &[]);
    assert_eq!(code(&out), 2);
}

#[test]
fn infinite_loop_with_small_fuel_exits_three() {
    let out = run_source_file(
        "int main() { int i = 0; while (i < 1000000000) { i = i + 1; } return i; }",
        &["--fuel", "200"],
    );
    assert_eq!(code(&out), 3);
}
