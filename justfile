# Entry points for humans and agents. Most recipes are one command; logic lives in `cargo xtask`.
# `just check` mirrors the cheap part of the blocking CI gate (ADR-0009).

set shell := ["bash", "-euo", "pipefail", "-c"]

# List the recipes.
default:
    @just --list

# Fast gate, run before every commit (target: under 60 s). A failure of any of its recipes ends
# with the way-out sentence, which `cargo xtask way-out` prints and tidy prints itself (ADR-0033,
# point 8).
check: fmt-check tidy clippy test

# Full gate: the fast gate plus supply-chain checks, compiler-level lints and release-checked tests.
check-full: check deny dylint test-checked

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

# All lints, warnings denied (ADR-0006).
clippy:
    cargo clippy --workspace --all-targets --locked --quiet -- -D warnings || cargo xtask way-out

# Unit and property tests, then doctests (nextest skips doctests). TMPDIR is a symbolic link to a
# fresh directory below the platform's own, as on macOS, where it lies below /var, a link to
# /private/var: a test that compares a path below TMPDIR with the same path resolved, such as a
# shell's $PWD, fails on every platform, not only on macOS. The directory goes as the recipe
# ends, also when it fails. The trap's `|| true` is there because a failing `chmod`, such as
# on a file of another user, would end the trap under bash's `-e` before `rm` runs.
test:
    @{ scratch="$(mktemp -d)" && \
      trap 'chmod -R u+w "$scratch" || true; rm -rf "$scratch"' EXIT && \
      mkdir "$scratch/real" && ln -s "$scratch/real" "$scratch/tmp" && \
      export TMPDIR="$scratch/tmp"; } || cargo xtask way-out && \
      { cargo nextest run --workspace --locked --no-tests=pass || cargo xtask way-out; } && \
      { out=$(cargo test --workspace --doc --locked --quiet 2>&1) || \
        { echo "$out"; cargo xtask way-out; }; }

# Tests with optimisations and debug assertions on (ADR-0004).
test-checked:
    cargo nextest run --workspace --locked --no-tests=pass --cargo-profile release-checked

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
