# DefinedCXX task shortcuts. Run `just` or `just --list` to see recipes.
# Requires `just` (https://github.com/casey/just); it is a dev tool only and
# is not a dependency of the crate.

# Show available recipes.
default:
    @just --list

# Format all sources in place.
format:
    cargo fmt --all

# Check formatting without modifying files (CI-style).
format-check:
    cargo fmt --all -- --check

# Lint with Clippy, denying all warnings.
lint:
    cargo clippy --all-targets --all-features -- -D warnings

# Build the release binary.
build:
    cargo build --release --locked

# Run the compiler on a source file, e.g. `just run examples/sum.cpp`.
run source *args:
    cargo run --quiet -- {{args}} {{source}}

# Run the full test suite (debug and release).
test:
    cargo test --locked
    cargo test --release --locked

# Build the documentation, denying warnings.
doc:
    RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --document-private-items

# Run every required release gate, in order.
gates: format-check lint test doc
    cargo build --release --locked --offline
