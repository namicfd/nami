# Entry points for humans and agents. Recipes stay short; logic lives in `cargo xtask`.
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

# Unit and property tests, then doctests (nextest skips doctests).
test:
    cargo nextest run --workspace --locked --no-tests=pass
    @out=$(cargo test --workspace --doc --locked --quiet 2>&1) || { echo "$out"; exit 1; }

# Tests with optimisations and debug assertions on (ADR-0004).
test-checked:
    cargo nextest run --workspace --locked --no-tests=pass --cargo-profile release-checked

# Lints that need the compiler: no recursion, no naive float sums (ADR-0006, ADR-0018).
# Uses the nightly pinned in lints/. The wrapper makes cargo re-lint after a lint changes.
dylint:
    cargo xtask dylint

# Licenses, advisories, bans and sources (ADR-0001). Download the advisory database, retrying,
# then check offline; the offline check needs the workspace's crates downloaded already, as a
# build does. If every download fails, fail: never check against a stale database.
deny:
    #!/usr/bin/env bash
    set -euo pipefail
    for attempt in 1 2 3; do
        cargo deny --locked fetch db && break
        if [ "$attempt" -eq 3 ]; then
            echo "error: RustSec advisory database unreachable after 3 attempts" >&2
            exit 1
        fi
        sleep $((attempt * 10))
    done
    cargo deny --locked --offline check

# Check that the installed tools are the versions that CI pins.
doctor:
    cargo xtask doctor

# Task tracking (ADR-0011): status, ready, claim <id>, release <id>, validate.
task *arguments:
    cargo xtask task {{arguments}}
