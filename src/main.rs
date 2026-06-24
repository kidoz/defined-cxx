//! DefinedCXX command-line front end (`defcxx`).
//!
//! A thin adapter over the library: it parses arguments, reads one source file,
//! invokes compilation/execution, renders diagnostics with the original file
//! name, and maps outcomes to the documented exit codes. It contains no
//! compiler semantics.
//!
//! ## Exit codes
//!
//! - `0`: help/version, a successful `--check`, or a successful execution.
//! - `2`: a CLI usage error, a file I/O error, or a source compile diagnostic.
//! - `3`: a runtime safety trap or an execution-limit trap.
#![forbid(unsafe_code)]

use definedcxx::{VmConfig, VmError, compile_preprocessed, preprocess, verifier, vm};
use std::process::ExitCode;

const VERSION_LINE: &str = "defcxx 0.2.0";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    ExitCode::from(run(&args) as u8)
}

/// Drives the CLI and returns the process exit code.
fn run(args: &[String]) -> i32 {
    let options = match parse_args(args) {
        Ok(ParseOutcome::Run(opts)) => opts,
        Ok(ParseOutcome::Help) => {
            print!("{}", help_text());
            return 0;
        }
        Ok(ParseOutcome::Version) => {
            println!("{VERSION_LINE}");
            return 0;
        }
        Err(usage) => {
            eprintln!("error: {usage}");
            eprintln!("try `defcxx --help`");
            return 2;
        }
    };

    let source = match std::fs::read_to_string(&options.path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: cannot read `{}`: {e}", options.path);
            return 2;
        }
    };

    // Preprocess (`#include` expansion). Preprocess diagnostics are in the user
    // file's coordinates and render against the original source.
    let pp = match preprocess(&options.path, &source) {
        Ok(pp) => pp,
        Err(diag) => {
            eprintln!("{}", diag.render(&options.path, &source));
            return 2;
        }
    };

    // Compile (lex + parse + semantic analysis) over the combined source.
    // Downstream spans are in combined coordinates, so render via `pp`.
    let program = match compile_preprocessed(&pp) {
        Ok(p) => p,
        Err(diag) => {
            eprintln!("{}", pp.render(&diag));
            return 2;
        }
    };

    if options.emit_bytecode {
        print!("{}", program.dump());
    }

    if options.check {
        // Semantic check only: must not execute.
        println!("accepted: {}", options.path);
        return 0;
    }

    if let Err(e) = verifier::verify(&program) {
        eprintln!("{}: internal bytecode error: {e}", options.path);
        return 2;
    }
    match vm::run(&program, options.vm_config()) {
        Ok(exec) => {
            // Program `std::cout` output goes to stdout; the return value is a
            // tool diagnostic on stderr so piped output stays clean.
            use std::io::Write as _;
            let _ = std::io::stdout().write_all(&exec.output);
            eprintln!("program returned {}", exec.value);
            0
        }
        Err(VmError::Trap { kind, span }) => {
            let label = if kind.is_resource_limit() {
                "resource limit"
            } else {
                "runtime trap"
            };
            eprintln!("{}", pp.render_at(span, label, kind.message()));
            // Both source-level traps and resource limits map to exit code 3.
            3
        }
        Err(VmError::Internal { message, span }) => {
            eprintln!("{}", pp.render_at(span, "internal error", &message));
            2
        }
    }
}

/// Parsed command-line options for a compile/run invocation.
struct Options {
    path: String,
    check: bool,
    emit_bytecode: bool,
    fuel: u64,
}

impl Options {
    fn vm_config(&self) -> VmConfig {
        VmConfig {
            fuel: self.fuel,
            ..VmConfig::default()
        }
    }
}

/// The result of argument parsing.
enum ParseOutcome {
    Run(Options),
    Help,
    Version,
}

/// Parses arguments without any third-party dependency.
fn parse_args(args: &[String]) -> Result<ParseOutcome, String> {
    let mut check = false;
    let mut emit_bytecode = false;
    let mut fuel: u64 = VmConfig::default().fuel;
    let mut path: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "-h" | "--help" => return Ok(ParseOutcome::Help),
            "-V" | "--version" => return Ok(ParseOutcome::Version),
            "--check" => check = true,
            "--emit-bytecode" => emit_bytecode = true,
            "--fuel" => {
                i += 1;
                let Some(value) = args.get(i) else {
                    return Err("`--fuel` requires a positive integer value".into());
                };
                fuel = parse_fuel(value)?;
            }
            _ if arg.starts_with("--fuel=") => {
                fuel = parse_fuel(&arg["--fuel=".len()..])?;
            }
            _ if arg.starts_with('-') && arg != "-" => {
                return Err(format!("unknown option `{arg}`"));
            }
            _ => {
                if path.is_some() {
                    return Err("exactly one source file is required".into());
                }
                path = Some(arg.to_string());
            }
        }
        i += 1;
    }

    let Some(path) = path else {
        return Err("a source file is required".into());
    };
    Ok(ParseOutcome::Run(Options {
        path,
        check,
        emit_bytecode,
        fuel,
    }))
}

/// Parses and validates a `--fuel` value: must be a positive integer.
fn parse_fuel(value: &str) -> Result<u64, String> {
    match value.parse::<u64>() {
        Ok(0) => Err("`--fuel` must be greater than zero".into()),
        Ok(n) => Ok(n),
        Err(_) => Err(format!("invalid `--fuel` value `{value}`")),
    }
}

fn help_text() -> String {
    format!(
        "{VERSION_LINE}\n\
         DefinedCXX: a safe-Rust checked compiler for a small C++-shaped subset.\n\
         \n\
         USAGE:\n    \
         defcxx [OPTIONS] <source.cpp>\n\
         \n\
         OPTIONS:\n    \
         --check             Parse and semantically check without executing\n    \
         --emit-bytecode     Print checked bytecode before execution\n    \
         --fuel <N>          Set positive VM instruction fuel\n    \
         -h, --help          Print help\n    \
         -V, --version       Print version\n\
         \n\
         EXIT CODES:\n    \
         0  help/version, successful check, or successful execution\n    \
         2  CLI usage error, file I/O error, or source compile diagnostic\n    \
         3  runtime safety trap or execution-limit trap\n"
    )
}
