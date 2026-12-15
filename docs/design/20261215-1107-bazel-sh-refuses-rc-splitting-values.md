# ADR-20261215-1107: `bazel/bazel.sh` refuses the values that would split a line of `.bazelrc.local`

- Date: 2026-12-15
- Deciders: maintainer
- Amends: ADR-20261212-1616 (Summary, the clause on `.bazelrc.local`; points 1 to 4, the text
  on `.bazelrc.local` and #862; Consequences, the last bullet)
- Summary: Facts only, no rule changes: `bazel/bazel.sh` refuses a cache directory with
  whitespace, a control character or one of `#`, `'`, `"` and `\`, and a `NAMI_BAZEL_JOBS`
  that is not a positive whole number without a leading zero, before it writes
  `.bazelrc.local`, so neither value can add or change a flag there; the gap that ADR-20261212-1616 records under #862 is closed.

## Context

ADR-20261212-1616 records that `bazel/bazel.sh` writes the cache's directory and
`NAMI_BAZEL_JOBS` into `.bazelrc.local` without checking them for whitespace or a newline, so
that such a value can add a flag to every Bazel run, such as `--action_env` or `--test_env`
(#862). The pull request that adds this ADR adds those checks. An ADR on `main` is not edited
(ADR-20261129-1613, point 3), so this one amends it.

Bazel's client reads a bazelrc so: it joins a line that ends in `\` with the next, splits the
file at newlines, splits each line into words at a space, tab, carriage return or newline,
ends the line at a `#` outside quotes, reads `'` and `"` as quotes and `\` as an escape
(`src/main/cpp/rc_file.cc`, `RcFile::ParseFile`, and `src/main/cpp/util/strings.cc`,
`Tokenize`, at Bazel 9.3.3, the version of `.bazelversion`). It expands nothing in an
option's value.

## Decision

This ADR changes no rule.

1. **ADR-20261212-1616's text on `.bazelrc.local`,** in its Summary and in points 1 to 4,
   reads with this fact in place of the gap: `bazel/bazel.sh` refuses, with exit code 1 and
   before it creates the cache or writes `.bazelrc.local`, a cache directory that holds
   whitespace, a control character or one of `#`, `'`, `"` and `\`, wherever the directory
   comes from, and a `NAMI_BAZEL_JOBS` that is not a positive whole number without a leading
   zero. So each value it
   writes there stays one word of its line, and neither adds a flag or reaches a key: the
   cache's directory chooses where Bazel keeps its files, and `NAMI_BAZEL_JOBS` how many cores
   it uses. Point 4's known gap of ADR-20261207-0215 is gone, and point 3's passthrough that
   the script writes is no longer among the machine's flags.
2. **ADR-20261212-1616, Consequences, the last bullet,** no longer holds: the script refuses
   such a value instead of writing it.

The rest of ADR-20261212-1616 stands, among it the machine's flags on a command line or in a
bazelrc of the machine or a home directory, which no review or check sees.

## Enforcement

The checks in `bazel/bazel.sh`, and `xtask/tests/bazel_sh.rs`, which runs a copy of the
script with values that it must refuse and with plain values that it must write.

## Consequences

- A machine whose cache path holds such a character, its home directory's for example, must
  set `NAMI_BAZEL_CACHE` to another path; the refusal says so.

## Alternatives considered

- **Leave ADR-20261212-1616 as it is.** It would record as open a gap that the code has
  closed.

## Evidence

- `bazel/bazel.sh` and `xtask/tests/bazel_sh.rs` in the pull request that adds this ADR.
- Bazel 9.3.3's `src/main/cpp/rc_file.cc` and `src/main/cpp/util/strings.cc`.
- #862, which proposed the fix.
