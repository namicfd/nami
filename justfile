# Entry points for humans and agents. Each recipe is a one-liner; logic lives in `cargo xtask`.
# `just check` mirrors the cheap part of the blocking CI gate (ADR-0009).

set shell := ["bash", "-euo", "pipefail", "-c"]

# List the recipes.
default:
    @just --list

# Fast gate, run before every commit (target: under 60 s). A failure of any of its recipes ends
# with the way-out sentence, which `cargo xtask way-out` prints and tidy prints itself (ADR-0033,
# point 8).
check: fmt-check tidy clippy doc test

# Full gate: the fast gate plus supply-chain checks, compiler-level lints, and the tests of
# `crates/` and `apps/` in the release-checked and release profiles.
check-full: check deny dylint test-checked test-release

# Format all code, `lints/` and its UI tests included, with the rustfmt of the nightly that
# lints/rust-toolchain.toml pins (ADR-0033).
fmt:
    cargo xtask fmt

# Fail if any file is not formatted, with the same rustfmt as `just fmt`.
fmt-check:
    cargo xtask fmt --check || cargo xtask way-out

# Style rules that clippy cannot express (ADR-0006).
tidy:
    cargo xtask tidy

# All lints, warnings denied (ADR-0006): the workspace, then the dylint library in `lints/`, its
# own workspace, on the nightly that lints/rust-toolchain.toml pins, and last the lints of its
# `[lints.clippy]` table on its UI cases, which no cargo target holds (`cargo xtask ui-clippy`).
clippy:
    cargo clippy --workspace --all-targets --locked --quiet -- -D warnings || cargo xtask way-out
    cd lints || cargo xtask way-out; cargo clippy --all-targets --locked --quiet -- -D warnings || cargo xtask way-out
    cargo xtask ui-clippy --rustup lints/Cargo.toml clippy.toml lints/ui/*.rs || cargo xtask way-out

# Rustdoc on every workspace crate, private items included, with warnings denied (the strict-rust
# plan, task `rustdoc-gate`). The first command leaves out a binary named like its package's
# library, such as xtask's, so the second documents the binaries; that both write to one directory
# is a warning of cargo, which `--quiet` hides: nothing reads the pages.
doc:
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items --locked --quiet || cargo xtask way-out
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --bins --no-deps --document-private-items --locked --quiet || cargo xtask way-out

# Unit and property tests, then doctests (nextest skips doctests), with TMPDIR set to a link to a
# fresh directory, so that a path below it resolves elsewhere, as on macOS
# (`xtask/src/test_run.rs`).
test:
    cargo xtask test || cargo xtask way-out

# Tests of `crates/` and `apps/` with optimisations and debug assertions on (ADR-0004). The
# tools' tests run in the dev profile only, in `just test` (ADR-20261222-1807).
test-checked:
    cargo nextest run --workspace --exclude agent-token --exclude task-model --exclude xtask \
      --locked --no-tests=pass --cargo-profile release-checked

# The same tests in the release profile, debug assertions off (ADR-0004): an `assert!` that
# must stay on in release fails here if it becomes a `debug_assert!`.
test-release:
    cargo nextest run --workspace --exclude agent-token --exclude task-model --exclude xtask \
      --locked --no-tests=pass --cargo-profile release

# Lints that need the compiler; `cargo xtask rules` lists them (ADR-0006, ADR-0018).
# Uses the nightly pinned in lints/. The wrapper makes cargo re-lint after a lint changes.
dylint:
    cargo xtask dylint

# Bans, licenses and sources (ADR-0001), offline: no advisories check, so no database
# (ADR-20261204-1031). Then each app under `apps/` against `apps/deny.toml` (ADR-20261201-2115,
# point 3). The checks resolve the crates of every target offline, so the fetch downloads them
# first: a build downloads only its own platform's.
deny:
    cargo fetch --locked
    cargo xtask deny
    for manifest in apps/*/Cargo.toml; do \
      cargo deny --locked --offline --manifest-path "$manifest" --config apps/deny.toml check \
        bans licenses sources; \
    done

# Build `base` and `kernels` for a target with no `std`, as CI's `bare metal` job does: a
# dependency or a `cfg` that pulls in `std` fails (ADR-0003). It adds the target to the pinned
# toolchain first, which rust-toolchain.toml does not list.
bare-metal:
    rustup target add x86_64-unknown-none
    cargo build --locked -p base -p kernels --target x86_64-unknown-none

# Check that the installed tools are the versions that CI pins.
doctor:
    cargo xtask doctor

# Task tracking (ADR-0011): status, ready, claim <id>, release <id>, validate.
task *arguments:
    cargo xtask task {{arguments}}
