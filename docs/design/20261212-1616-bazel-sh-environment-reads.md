# ADR-20261212-1616: ADR-20261204-1907 completes its list of what `bazel/bazel.sh` reads

- Date: 2026-12-12
- Deciders: maintainer
- Amends: ADR-20261204-1907 (point 6, the bullet on `bazel/bazel.sh`, as ADR-20261208-1041
  point 1 left it, and the bullet on actions, as ADR-20261208-1041 point 1 and
  ADR-20261207-0215 point 4 left it; Enforcement, point 6); ADR-20261207-0215 (Summary,
  "inherits no host variable"; point 1, "No test inherits a variable from the host";
  Consequences, the known gaps)
- Summary: Facts only, no rule changes: `bazel/bazel.sh` also reads `HOME`,
  `NAMI_AGENT_SANDBOX` and `PATH`; the cache's directory and `NAMI_BAZEL_JOBS` reach every key
  through `.bazelrc.local` only when they hold whitespace or a newline, which can also pass a
  variable through to an action or a test (#862); the bazelisk it starts
  reads `USE_BAZEL_VERSION` and its `BAZELISK_*` variables, which CI's `env -i` does not pass,
  and `~/.bazeliskrc` through `HOME`, and those choose the Bazel and so reach every key.

## Context

ADR-20261204-1907, point 6, lists what reads the environment, so that the cache builder and
the jobs keep it equal. Since ADR-20261208-1041 dropped mold, its bullet on `bazel/bazel.sh`
names `NAMI_BAZEL_CACHE`, `NAMI_BAZEL_JOBS` and `XDG_CACHE_HOME`. The script on `main` also
reads:

- `HOME`, for the cache's directory when `XDG_CACHE_HOME` is empty or unset
  (`base="${XDG_CACHE_HOME:-$HOME/.cache}"`);
- `NAMI_AGENT_SANDBOX`, which makes it refuse a cache on a tmpfs or ramfs (since #491);
- `PATH`, where it looks for `bazelisk` (`command -v bazelisk`) before `tools-local/`, and
  for `sha256sum`, else `shasum`, the program that checks bazelisk's sha256.

It starts bazelisk with `exec`, which passes it the script's whole environment, and bazelisk
reads its own variables before its files, among them `~/.bazeliskrc`.

The script also writes two of the values it reads into `.bazelrc.local`, which `.bazelrc`
imports, without checking them for whitespace or a newline. Point 6's bullet on actions, its
Enforcement, and ADR-20261207-0215's known gaps do not count that file as a way to pass a
variable through.

Issue #683 found the gap. The list is incomplete, not looser: no rule rests on it. An ADR on
`main` is not edited (ADR-0000, point 4; ADR-20261129-1613, point 3), so this one amends them.

## Decision

This ADR changes no rule.

1. **ADR-20261204-1907, point 6, the bullet on `bazel/bazel.sh`,** now reads:

   - **`bazel/bazel.sh`** reads:
     - `NAMI_BAZEL_CACHE`, for the cache's directory. When it is empty or unset and the checkout
       is not below the main checkout's `.claude/worktrees/`, `XDG_CACHE_HOME`, and `HOME` when
       that is empty or unset. The directory goes into `--output_user_root`, `--disk_cache`,
       `--repository_cache` and `BAZELISK_HOME`, which say where Bazel and bazelisk keep their
       files.
     - `NAMI_BAZEL_JOBS`, for `--jobs`, `--local_resources=cpu` and `--local_test_jobs`, which say
       how many cores Bazel uses.
     - `NAMI_AGENT_SANDBOX`: set to `1`, the script refuses a cache on a tmpfs or ramfs. It adds
       no flag. The job's `env -i` does not pass it, so it is unset there.
     - `PATH`, for `bazelisk`, which runs only with the pinned sha256, and for `sha256sum`, else
       `shasum`, which computes that sha256. Neither lookup adds a flag. The script also runs the
       `git`, `stat`, `uname` and other programs that `PATH` finds. `git rev-parse
       --git-common-dir` finds the main checkout, which decides whether a worktree gets the shared
       cache below its `.claude/worktrees/`, and git reads its own variables, such as `GIT_DIR`,
       which the job's `env -i` does not pass.

     The script writes the cache's directory and `NAMI_BAZEL_JOBS` into `.bazelrc.local`
     (`bazel/bazel.sh`, the `wanted` lines and the `printf` that writes them), which `.bazelrc`
     imports into every run (`try-import %workspace%/.bazelrc.local`). None of its checks of the
     directory looks for whitespace or a newline, and it does not check `NAMI_BAZEL_JOBS` at all.
     So a value with whitespace or a newline can add words to that file, and reaches every
     action's or test's key when they are flags that change one, such as `--action_env` or
     `--test_env`. A value without whitespace or a newline reaches no key through the script: it
     chooses where Bazel keeps its files or how many cores it uses. `NAMI_AGENT_SANDBOX` and the
     `PATH` lookups add no flag: they choose whether the script refuses to run and a bazelisk
     checked by sha256.

     The script ends with `exec "$bazelisk" "$@"`, so bazelisk gets its whole environment, with
     the `BAZELISK_HOME` and `BAZEL` that the script exports, and on darwin-arm64
     `BAZELISK_VERIFY_SHA256`. Bazelisk reads `USE_BAZEL_VERSION` before `.bazelversion`, and its
     `BAZELISK_*` variables, such as `BAZELISK_VERIFY_SHA256` and `BAZELISK_BASE_URL`, before
     `.bazeliskrc`. Through `HOME` it also reads `~/.bazeliskrc`, below the variables and the
     workspace's `.bazeliskrc`; a `USE_BAZEL_VERSION` there wins over `.bazelversion`. These
     choose which Bazel runs, and so reach every action's key. The job's `env -i` passes none of
     the variables; it passes `HOME`. While neither the environment nor `~/.bazeliskrc` sets
     `USE_BAZEL_VERSION` or a `BAZELISK_*` setting that the script does not export, bazelisk runs
     the Bazel of `.bazelversion`, checked against `.bazeliskrc`'s sha256 on linux-amd64, and on
     darwin-arm64 against the one the script exports.

     Bazel itself also gets `PATH` and `HOME`, from the job's `env -i` list: through them it
     finds programs such as the `git` that the deny repository rule runs, and reads
     `~/.bazelrc`, Bazel's user rc file.

2. **ADR-20261204-1907, point 6, the bullet on actions,** as ADR-20261208-1041 point 1 and
   ADR-20261207-0215 point 4 left it, now reads:

   - **Actions:** `.bazelrc`'s own lines set `--incompatible_strict_action_env` and pass
     nothing through: no `--action_env`, `--host_action_env` or `--test_env`, and one
     `--repo_env`, `common:linux --repo_env=BAZEL_DO_NOT_DETECT_CPP_TOOLCHAIN=1`, a fixed
     value that passes nothing of the environment through. No bazelrc of the checkout, and no
     text of a script, workflow or composite action, passes a variable through. The machine's
     flags can: those on a command line or in a bazelrc of the machine or a home directory,
     such as `~/.bazelrc` and `.bazelrc.local` (ADR-20261207-0215, Enforcement). So no test
     inherits a variable except through the machine's flags. `.bazelrc` imports
     `.bazelrc.local` (`try-import %workspace%/.bazelrc.local`), and `bazel/bazel.sh` writes
     it from the cache's directory and `NAMI_BAZEL_JOBS` without checking them for whitespace
     or a newline (the bullet on `bazel/bazel.sh`; #862). A value with whitespace or a newline
     can add a flag there, such as `--action_env` or `--test_env`, and an action or a test
     then inherits the variable that flag names.
3. **ADR-20261204-1907, Enforcement, point 6,** keeps its first sentence, and its second now
   reads: For the rest, the code owner's review: apart from the machine's flags (point 6, the
   bullet on actions), a passthrough needs an edit of a protected file, `.bazelrc`,
   `MODULE.bazel`, `bazel/`, the custom BUILD files of `xtask/` and `lints/` (an
   `env_inherit`, a repository rule's `environ`), or `ci.yml`. The machine's flags need no
   edit, and no review or check sees them; among them is a passthrough that `bazel/bazel.sh`
   writes into `.bazelrc.local` from a value of the cache's directory or of `NAMI_BAZEL_JOBS`
   with whitespace or a newline (#862).
4. **ADR-20261207-0215, Consequences, the known gaps,** gain one: `bazel/bazel.sh` writes the
   cache's directory and `NAMI_BAZEL_JOBS` into `.bazelrc.local` without checking them for
   whitespace or a newline, so such a value can add a flag of point 1, such as `--test_env`,
   which `no_test_reads_the_host_environment` does not see: it reads the script's text, not
   the file the script writes (#862). Point 1's "No test inherits a variable from the host"
   and the Summary's "inherits no host variable" hold except through the machine's flags,
   which the guard does not see (Enforcement), this gap among them.

This ADR changes nothing else in ADR-20261204-1907's point 6 or in ADR-20261207-0215.

## Enforcement

None new: this ADR changes no rule. Review holds point 6's list against the files it names.

## Consequences

- An agent or reviewer who reads ADR-20261204-1907 or ADR-20261207-0215 through
  `cargo xtask adr index` sees this amendment beside them, finds the variables that point 6
  left out, and finds `.bazelrc.local` named as a way for a variable to pass through.
- Nothing in the build, the checks or the caches changes.
- `bazel/bazel.sh` still writes a cache path or a `NAMI_BAZEL_JOBS` with whitespace or a
  newline into `.bazelrc.local` without an error; #862 records that gap.

## Alternatives considered

- **Editing ADR-20261204-1907 in place.** Rejected: an ADR on `main` is not edited beyond a
  `Superseded by` line, links and a mechanical change applied to every ADR
  (ADR-20261129-1613, point 3).
- **Leaving the list incomplete.** Rejected: point 6 is the list that the builder and the jobs
  keep equal, and an agent who reads it would not know that the script and bazelisk read
  these.

## Evidence

- `bazel/bazel.sh` on `main` (c77533e5): `base="${XDG_CACHE_HOME:-$HOME/.cache}"`, the
  `NAMI_AGENT_SANDBOX` check before the `stat -f` of the cache, `command -v bazelisk`,
  `command -v sha256sum`, and the flags written to `.bazelrc.local`.
- `.github/workflows/ci.yml`, `gate (bazel)`: `env -i` with `PATH`, `HOME`, `LANG`,
  `NAMI_BAZEL_CACHE`, `NAMI_BAZEL_JOBS` and `CARGO_TARGET_DIR` only.
- `bazel/bazel.sh`'s `exec "$bazelisk" "$@"`, and its comment on `BAZELISK_VERIFY_SHA256`:
  "bazelisk reads this variable before that file". Bazelisk's README (v1.31.0) documents
  `USE_BAZEL_VERSION` before `.bazelversion`, and its variables before the workspace's
  `.bazeliskrc` and that before `~/.bazeliskrc`.
- #491 (96f5212e), which added the `NAMI_AGENT_SANDBOX` refusal.
- #683, which found the gap.
