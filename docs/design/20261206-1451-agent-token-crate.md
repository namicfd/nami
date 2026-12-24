# ADR-20261206-1451: The bots' tokens come from the `agent-token` crate, in pure Rust

- Date: 2026-12-06
- Deciders: maintainer
- Amends: ADR-0001 (the tooling crates: `rsa`, `base64ct` and their dependencies, for
  `agent-token` only); ADR-0023 (Enforcement: the mint is the `agent-token` crate, which the
  key-job rule names `target/debug/agent-token`); ADR-20261204-1501 (point 1: the expect budget
  rises by one more, for the JWT's clock); ADR-0021, ADR-0022, ADR-0032 and ADR-20261205-0519
  (where they name the script, point 5)
- Summary: `xtask/agent-token.sh` is gone. Agents mint a token with
  `GH_TOKEN=$(cargo run -q --locked -p agent-token)`, git's credential helper runs the same
  crate, and the CI key jobs build it and run `target/debug/agent-token`. It signs the apps'
  JWTs with the pure-Rust `rsa` crate, so bash, openssl and jq leave the tools that minting
  and its tests need; curl stays.
- Changed: 2026-12-22, #1103, ruled by the maintainer: Amends and point 5 name the ADRs that still
  name the script
- Changed: 2026-12-23, #1122, ruled by the maintainer: Enforcement of point 5, which no longer rests
  on the freeze of ADRs that ADR-20261222-1352 ended
- Changed: 2026-12-23, #1178, ruled by the maintainer: Enforcement, which files of the crate have a
  code owner (ADR-20261222-1353)
- Changed: 2026-12-23, #1197, ruled by the maintainer: Amends and point 4, the expect budget is
  not 6

## Context

`xtask/agent-token.sh` minted every bot token: the agents' (`nami-agent`) and the CI apps'
(`nami-ci`, `nami-reviewer`, ADR-0023). It ran bash, signed the JWT with openssl, read
GitHub's answers with jq and called GitHub with curl, and its tests ran bash and openssl too.
The hermetic-bazel plan pins every host tool that a test runs, so each of these would be one
more package to pin; the maintainer asked to drop them instead (2026-12-06), with the script
rewritten in Rust and a crate that signs RS256.

No crate could be added without this ADR: ADR-0001 asks for one, and `deny.toml` allows only
the crates it lists. Pure-Rust RSA is the `rsa` crate. Its versions before 0.10 carry
RUSTSEC-2023-0071, the Marvin timing attack; 0.10.0 moved to `crypto-bigint` and is listed as
patched. `ring` and `aws-lc-rs` sign too, but build C and assembly, which would add a C
toolchain to the tools.

## Decision

1. **The crate.** The workspace package `agent-token`, in `xtask/agent-token/`, replaces
   `xtask/agent-token.sh`, which is deleted. It has the script's commands (`token`, `env`,
   `git-credential get`, `jwt`, `request`), reads the same variables, prints the same output
   on stdout and refuses the same cases on stderr, prefixed `agent-token: `, with a non-zero
   exit. It depends on no workspace package, so an edit that breaks xtask never stops an
   agent from reaching GitHub; it parses the little JSON it needs itself.
2. **The callers.** Agents run `GH_TOKEN=$(cargo run -q --locked -p agent-token)`. Git's
   credential helper, in `.claude/settings.json` and in the exports of `env`, is
   `cargo run --quiet --locked --manifest-path "$(git rev-parse --show-toplevel)/Cargo.toml"
   --package agent-token -- git-credential`. A CI job that holds an app's key builds
   `agent-token` with xtask, from the same clean checkout, and mints with
   `target/debug/agent-token`. Old and new never run side by side (ADR-20261205-0442): there
   is no fallback to the script.
3. **The dependencies** (amends ADR-0001's tooling list). `agent-token`, and no other crate,
   may depend on `rsa =0.10.0` (default features off; `encoding` and `pkcs1v15` on) and
   `base64ct =1.8.3` (`alloc`), and through them on the `sha2` that `rsa` re-exports and the
   crates that `deny.toml` lists under this ADR, and `libc`, which it lists under
   ADR-20261206-1448. The code owner approved the 28 crates, `libc` included, on 2026-12-06. A later version of any of them is an edit of `Cargo.lock` and `deny.toml`, which
   the code owner reviews; a new crate needs a new ADR, as before. Another crate can take one
  of them up only through a manifest edit, which the code owner reviews too.
4. **The clock** (amends ADR-20261204-1501, point 1). A JWT's `iat` and `exp` are wall-clock
   times that GitHub checks, so `agent-token` reads the clock once per JWT, through one
   `#[expect(clippy::disallowed_methods)]` on `jwt::now`, with that reason. It
   takes one place in the expect budget.
5. **Earlier ADRs.** Where ADR-0021, ADR-0022, ADR-0023, ADR-0032 and ADR-20261205-0519 name
   `xtask/agent-token.sh`, read the `agent-token` crate. In the key-job rule (tidy's
   `workflow-key-job`, ADR-0023, Enforcement), the program that mints is
   `target/debug/agent-token`, and it joins the script in the rule's list of harmless programs.
   The script's path stays there: a step that runs it fails at run time, since no file has that
   path, and `main`'s passing fixture mints with it, which the ratchet holds (ADR-0022). The cost:
   a later change that puts a file at that path passes the rule with that file unchecked. Dropping
   the entry takes two pull requests: one that changes the passing fixture to mint with the
   binary, then one that drops the entry. A step that names `agent-token` in any other spelling,
   such as `cargo run -p agent-token`, is checked as a mint too; only a step that does nothing but
   `cargo build` it is not.

## Enforcement

- Point 1: the crate's tests (`xtask/agent-token/tests/agent_token.rs`), ported from the
  script's: the JWT verifies against the key in both PEM forms, the refusals of ADR-0023 hold
  for every command and app, no app signs with another's key, and a refusal prints no token.
  The keys are throwaways generated by the test; GitHub is a fake that records each call.
  The binary's unit tests (`src/main.rs`) hold a success to its output alone on stdout with
  exit 0, and a refusal to stderr, after `agent-token: `, with exit 1 and nothing on stdout.
  `.github/CODEOWNERS` covers the crate's sources, its manifest and its `BUILD.bazel`, and not its
  tests (ADR-20261222-1353).
- Point 2: the test `env_sets_the_variables_that_the_settings_set`, in `tests/agent_token.rs`, runs
  `env` and holds its exports, besides `GH_TOKEN`, equal to the `env` block of
  `.claude/settings.json`, the helper included. Tidy's
  `workflow-key-job` requires the mint in a key job to be `target/debug/agent-token`.
- Point 3: `deny.toml`'s `bans.allow`, `[advisories]` and `[licenses]`, through `cargo deny`;
  every crate is MIT or Apache-2.0, and none has an open advisory. Each manifest pins its
  version exactly. That no other crate depends on them is held by the code owner's review of
  every manifest (`.github/CODEOWNERS`), not by `cargo deny`: its `wrappers`, which limit a
  crate to named dependents, apply only to a denied crate, and a crate may not be both allowed
  and denied.
- Point 4: tidy's `expect-budget`, against `xtask/expect-budget.txt`.
- Point 5: none; it says how to read the older ADRs' text.

## Consequences

- Minting needs cargo and curl. Bash, openssl and jq are no longer needed to mint a token or
  to test it; the hermetic-bazel plan can drop them from its pin list where nothing else
  needs them.
- Cost at the call site: in a checkout where `agent-token` is built, a call costs cargo's
  up-to-date check, about 0.15 s on the maintainer's machine. The first call in a new
  worktree builds the crate and its dependencies, about 3 s there with sccache. A call waits
  while another cargo holds the build directory of the same checkout.
- `env` no longer writes the checkout's absolute path into the helper: git finds the checkout
  at run time, as the settings do, so git must run inside a nami checkout.
- The crate refuses a key file that is not an RSA key in PEM form (PKCS1 or PKCS8), and a token
  whose characters could break the shell quoting of `env` or a credential line; the script
  passed both on to openssl and the shell.
- `rsa` 0.10 is new: its constant-time code replaced the old one in that release. It signs
  only on the agents' machines and in CI, where the timing of a signature is not observable
  from the network.
- The CI key jobs build one more small crate; no job restores a cache (ADR-0023, rule 5).

## Alternatives considered

- **`ring` or `aws-lc-rs`.** Rejected: they build C and assembly, which adds a C toolchain to
  the tools that the hermetic build pins.
- **RS256 written by hand in xtask.** Rejected: our own big-number arithmetic and DER parsing,
  not constant-time, for one signature.
- **The command inside xtask** (`cargo xtask agent-token`). Rejected by the code owner: a
  broken xtask would lock the agents out of GitHub, and the CI key jobs would build all of
  xtask's tooling to mint.
- **xtask's `json` module, moved into a shared crate.** Not chosen: a third crate and a change
  to every importer of `xtask::json`, for a parser that needs only to check a text, compact it
  and read three top-level fields.
- **An HTTP client crate instead of curl.** Rejected: HTTPS in Rust needs rustls, and rustls
  needs `ring` or `aws-lc-rs`.

## Evidence

- RUSTSEC-2023-0071 lists `rsa >= 0.10.0` as patched (advisory database of 2026-12-04).
- `cargo deny check` with the 28 crates allowed: advisories, bans, licenses and sources ok.
- No crate in the new graph has a build script that compiles C; `cmov` and `sha2` use Rust's
  inline `asm!`, which rustc builds.
- One end-to-end run on the maintainer's machine (2026-12-06): a token minted by the crate, a
  harmless `gh api` call with it, and the credential helper's answer, all succeeded.
