# ADR-20261202-1842: Retry the advisory-database download up to three times, then fail

- Status: Superseded by ADR-20261204-1031
- Date: 2026-12-02
- Deciders: maintainer
- Amends: ADR-0009 ("Only infrastructure failures ... are retried, automatically and once"),
  for the RustSec advisory-database download of `just deny` only
- Summary: `just deny` (`cargo xtask deny`) downloads the RustSec advisory database with
  `cargo deny fetch db`, tries a failed download up to three times in all, 10 s and then 20 s
  apart, retries only a failed download, and fails when every try fails; then
  `cargo deny --offline check` runs the four checks against that database, never a stale one.

## Context

`just deny` ran `cargo deny --locked check`, which downloads the advisory database from
github.com on every run. On 2026-12-02 a transient DNS failure in that download failed a local
`just check-full`, although nothing in the workspace was wrong. The download is the only part
of the check that needs the network once the crates are on disk; cargo-deny 0.22.1 can split it
off (`cargo deny fetch db`, about 0.9 s) and check with the global `--offline` flag.

The maintainer asked, through a proxy session on 2026-12-02, for the download to be retried
up to 3 times with a short backoff (10 s, 20 s), then to fail closed: no fallback to the
database already on disk. ADR-0009 allows an infrastructure failure to be retried "once", and
`deny` runs in the blocking gate (`ci.yml`), so three tries need this amendment.

## Decision

1. **Download first, then check offline.** `cargo xtask deny` runs
   `cargo deny --locked fetch db`, then `cargo deny --locked --offline check`. The check covers
   licenses, advisories, bans and sources with the same `deny.toml` as before.
2. **Up to three tries, only for the download.** A try that fails with cargo-deny's download
   error (`failed to fetch advisory database`) is followed by a wait of 10 s after the first and
   20 s after the second. Any other failure of `fetch db`, such as an unreadable `deny.toml` or
   a missing cargo-deny, fails at once.
3. **Fail closed.** When the third try fails, the command fails and nothing is checked. The
   database left on disk by an earlier run is never used.
4. **Only here.** This amends ADR-0009's "once" for this download alone. Every other retry
   rule of ADR-0009 and ADR-20261202-0658 stands.

## Enforcement

- `xtask/src/deny.rs`: `next_step` decides each step, and its unit tests pin the three tries,
  the waits, the failure after the last try and the immediate failure of a non-download error.
  `fetch` returns an error after its loop, so it cannot fall through to the check.
- The `justfile`'s `deny` recipe is `cargo xtask deny`, and `ci.yml` runs `just deny`.

## Consequences

- A transient network failure costs up to 30 s more before it fails, instead of failing the
  gate at once; a real outage of github.com still fails it.
- The offline check reads the workspace's crates from cargo's cache. In CI and in
  `just check-full`, clippy has already downloaded them. A standalone `just deny` on a machine
  that never built the workspace fails, loudly, until a build downloads them.
- Yanked-crate detection reads cargo's cached index, as the online check already did: both log
  `cached index metadata loaded`.
- The download error is matched by its text. If a cargo-deny upgrade rewords it, a failed
  download fails at once instead of being retried: the failure stays closed.

## Alternatives considered

- **Retry once (ADR-0009 as written).** It meets the rule without an amendment, but the
  maintainer asked for three tries.
- **A shell loop in the `justfile`.** The first version of this change. TIGER_STYLE's Tooling
  rule makes project scripts `cargo xtask` subcommands and recipes one-liners.
- **Fall back to the database on disk.** Rejected by the maintainer: a check against a stale
  database could pass a crate with a new advisory.

## Evidence

- cargo-deny 0.22.1 at `-L info`: `fetch db` logs only the database download; the online and
  the offline check give the same diagnostics and the same summary for all four checks; with
  `--offline` and no database on disk, `check advisories` exits 1.
- With the network blocked (`HTTPS_PROXY=http://127.0.0.1:1`), the download fails with
  `failed to fetch advisory database ...`; PR #291 records the runs.
