# Entry points for humans and agents. Each recipe is a one-liner; logic lives in `cargo xtask`.
# `just check` mirrors the cheap part of the blocking CI gate (ADR-0009).

set shell := ["bash", "-euo", "pipefail", "-c"]

# List the recipes.
default:
    @just --list

# Fast gate, run before every commit (target: under 60 s).
check: fmt-check tidy clippy test

# Full gate: the fast gate plus supply-chain checks, compiler-level lints and release-checked tests.
check-full: check deny dylint test-checked

# Format all code, `lints/` and its UI tests included, with the rustfmt of the nightly that
# lints/rust-toolchain.toml pins (ADR-0033).
fmt:
    cargo xtask fmt

# Fail if any file is not formatted, with the same rustfmt as `just fmt`.
fmt-check:
    cargo xtask fmt --check

# Style rules that clippy cannot express (ADR-0006).
tidy:
    cargo xtask tidy

# All lints, warnings denied (ADR-0006).
clippy:
    cargo clippy --workspace --all-targets --locked --quiet -- -D warnings

# Unit and property tests, then doctests (nextest skips doctests). The xtask unit tests run once
# more as threads of one process, as `cargo test` and `cargo mutants` run them, so that state
# that two tests share fails here and not only there (ADR-0009).
test:
    cargo nextest run --workspace --locked --no-tests=pass
    @out=$(cargo test --workspace --doc --locked --quiet 2>&1) || { echo "$out"; exit 1; }
    @out=$(cargo test -p xtask --lib --locked --quiet 2>&1) || { echo "$out"; exit 1; }

# Tests with optimisations and debug assertions on (ADR-0004).
test-checked:
    cargo nextest run --workspace --locked --no-tests=pass --cargo-profile release-checked

# Lints that need the compiler: no recursion, no naive float sums (ADR-0006, ADR-0018).
# Uses the nightly pinned in lints/. The wrapper makes cargo re-lint after a lint changes.
dylint:
    cargo xtask dylint

# Licenses, advisories, bans and sources (ADR-0001). Downloads the advisory database, retrying,
# then checks offline; fails if every download fails (ADR-20261202-1842). Then checks each app
# under `apps/` against `apps/deny.toml`, offline with that database (ADR-20261201-2115,
# point 3). The checks resolve the crates of every target offline, so the fetch downloads them
# first: a build downloads only its own platform's.
deny:
    cargo fetch --locked
    cargo xtask deny
    for manifest in apps/*/Cargo.toml; do \
      cargo deny --locked --offline --manifest-path "$manifest" --config apps/deny.toml check; \
    done

# Check that the installed tools are the versions that CI pins.
doctor:
    cargo xtask doctor

# Task tracking (ADR-0011): status, ready, claim <id>, release <id>, validate.
task *arguments:
    cargo xtask task {{arguments}}
