# ADR-20261206-1448: Rustix for process groups

- Date: 2026-12-06
- Deciders: maintainer
- Amends: ADR-0001
- Summary: xtask may depend on `rustix`, default features off, with only `process` and `std`, to
  kill a process group by a direct call. Its graph, `rustix`, `bitflags`, `linux-raw-sys`,
  `libc`, `errno`, `windows-sys` and `windows-link`, joins `deny.toml`'s allow-list.

## Context

The Claude Code hooks run checks under a deadline, each in a process group of its own, and kill
the whole group when the deadline passes (`xtask/src/hook.rs`). The kill ran the host's `kill`
program, and the hook's tests ran `cat` and `mkfifo`. The hermetic Bazel plan pins every host
tool that a build or test needs, so each of these would be one more pinned tool.

The standard library can put a child in a group of its own but cannot signal the group. The C
call that can, `kill(-pgid, SIGKILL)`, needs `unsafe`, which ADR-0014 keeps in `alloc-guard`
until M7's `fabric`. `nix` is not in `Cargo.lock`. `rustix` 1.1.6 is, through `taskui`, but
`deny.toml` excludes `taskui`, so `cargo deny` rejects `rustix` and the six crates under it in
xtask: ADR-0001's tooling list names only `syn`, `quote` and `proc-macro2` for it (and, for the
dylint library, whatever that library needs).

## Decision

The maintainer decided, as relayed by his proxy on 2026-12-06: option 1, "Add `rustix` to xtask
with only the `process` feature (default features off, plus `std` if it's needed). Add the 7
crates to deny.toml's allow-list."

1. **xtask may depend on `rustix`.** Its default features stay off; it has `process`, for
   `kill_process_group`, and `std`, for `Pid::from_child`. This adds `rustix` to ADR-0001's
   tooling crates, which are still never in nami's crates.
2. **Its graph joins the allow-list.** `rustix`, `bitflags`, `linux-raw-sys`, `libc`, `errno`,
   `windows-sys` and `windows-link` are added to `bans.allow` in `deny.toml`. `cargo deny`
   checks every target, so the crates that only some targets build are listed too.
3. **A process group is killed by the call.** The hooks kill a group with
   `rustix::process::kill_process_group`, never by running a `kill` program.

## Enforcement

1. and 2. `cargo deny` (`just check-full`, CI) fails on any crate not in `bans.allow`, and
CODEOWNERS sends every manifest, `Cargo.lock` and `deny.toml` to the code owner.

3. Review: no check bans running a `kill` program.

## Consequences

- No xtask test runs the `kill` program or `mkfifo` any more, and the hook's tests no longer run
  `cat`, so the hermetic Bazel plan need not pin `kill`. Other xtask tests still run `cat`.
- The allow-list grows by seven crates for one system call. `rustix` keeps its `unsafe` inside
  itself, and nami's own crates still have none outside `alloc-guard`.
- Every version is already in `Cargo.lock`, through `taskui`, so nothing new is downloaded.
- xtask pins `rustix` exactly, `=1.1.6`, as it pins its other tooling crates, and a lock holds one
  version of `rustix` 1.x. So the pin holds the whole workspace's `rustix` at 1.1.6, `taskui`'s
  graph included: a bump of `rustix` for `taskui` needs an edit to xtask's pin in the code-owned
  `xtask/Cargo.toml`.

## Alternatives considered

- **nami's own `unsafe` call to `killpg`.** Rejected: it would amend ADR-0014, whose point is
  that `unsafe` lives in one crate.
- **The shell's built-in `kill`, run as `sh -c 'kill -KILL -- -<pgid>'`.** Rejected: it still
  runs a process, and the built-ins differ: dash, Ubuntu's `/bin/sh`, refuses that `--` form
  ("Illegal number"), so the hook would depend on which shell `sh` is.
- **Killing only the child.** Rejected: its children, such as cargo's `rustc` or the gate's
  `just` recipes, would outlive the deadline.

## Evidence

- With `rustix` added to xtask, `cargo deny check bans licenses` failed with `not-allowed` for
  exactly the seven crates above; the licences passed.
