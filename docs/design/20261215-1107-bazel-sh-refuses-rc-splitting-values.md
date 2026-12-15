# ADR-20261215-1107: `bazel/bazel.sh` refuses the values that would change a line of `.bazelrc.local`

- Date: 2026-12-15
- Deciders: maintainer
- Amends: ADR-20261212-1616 (Summary, the clause on `.bazelrc.local`; points 1 to 4, the text
  on `.bazelrc.local` and #862; Consequences, the last bullet); ADR-20261204-1907 (point 6,
  the bullets on `bazel/bazel.sh` and on actions, and Enforcement, point 6, as
  ADR-20261212-1616 points 1 to 3 left them); ADR-20261207-0215 (Summary, "inherits no host
  variable"; point 1, "No test inherits a variable from the host"; Consequences, the known
  gap; as ADR-20261212-1616 point 4 left them)
- Summary: Facts only, no rule changes: `bazel/bazel.sh` refuses a cache directory or a
  `NAMI_BAZEL_JOBS` that holds ASCII whitespace or control characters, or one of `#`, `'`,
  `"` and `\`, before it writes `.bazelrc.local`, so neither value can add or change a flag
  there; the gap that ADR-20261212-1616 records under #862 is closed.

## Context

ADR-20261212-1616 records that `bazel/bazel.sh` writes the cache's directory and
`NAMI_BAZEL_JOBS` into `.bazelrc.local` without checking them for whitespace or a newline, so
that such a value can add a flag to every Bazel run, such as `--action_env` or `--test_env`
(#862). It wrote that text into ADR-20261204-1907, point 6 and its Enforcement, and into
ADR-20261207-0215's known gaps, and qualified that ADR's Summary and point 1 with "this gap
among them". The pull request that adds this ADR adds those checks. An ADR
on `main` is not edited (ADR-20261129-1613, point 3), so this one amends them.

Bazel's client reads a bazelrc as bytes: it joins a line that ends in `\` with the next,
splits the file at newlines, splits each line into words at a space, tab, carriage return or
newline, ends the line at a `#` outside quotes, and reads `'` and `"` as quotes and `\` as an
escape (`src/main/cpp/rc_file.cc`, `RcFile::ParseFile`, and `src/main/cpp/util/strings.cc`,
`Tokenize`, at Bazel 9.3.3, the version of `.bazelversion`). It expands nothing in an
option's value. `--jobs`, `--local_resources=cpu=` and `--local_test_jobs` all take a whole
number or `HOST_CPUS` with an optional `[-|*]<float>`, and Bazel refuses a value that one of
them does not take, such as `0` or `auto`.

## Decision

This ADR changes no rule.

1. **ADR-20261212-1616's text on `.bazelrc.local`,** in its Summary and in points 1 to 4, and
   so the text it gave ADR-20261204-1907 and ADR-20261207-0215, reads with this fact in place
   of the gap: `bazel/bazel.sh` refuses, with exit code 1 and before it creates the cache or
   writes `.bazelrc.local`, a cache directory, wherever it comes from, or a `NAMI_BAZEL_JOBS`
   that holds ASCII whitespace or control characters, or one of `#`, `'`, `"` and `\`. It
   matches them in the C locale, so in every locale it refuses those bytes and no other. So
   each value it writes there stays one word of its line, and neither adds a flag or reaches
   a key: the cache's directory chooses where Bazel keeps its files, and `NAMI_BAZEL_JOBS` how
   many cores it uses, which Bazel checks itself. ADR-20261207-0215's known gap that
   ADR-20261212-1616 point 4 added is gone, and with it "this gap among them" in its Summary
   and point 1, which hold except through the machine's flags; the passthrough that the
   script writes is no longer among the machine's flags of ADR-20261204-1907's Enforcement,
   point 6.
2. **ADR-20261212-1616, Consequences, the last bullet,** no longer holds: the script refuses
   such a value instead of writing it.

The rest of those texts stands, among it the machine's flags on a command line or in a
bazelrc of the machine or a home directory, which no review or check sees.

## Enforcement

The checks in `bazel/bazel.sh`, and `xtask/tests/bazel_sh.rs`, which runs a copy of the
script with values that it must refuse and with values that it must write, among them
`HOST_CPUS*.5` and, in a UTF-8 locale, a cache whose name holds U+3000.

## Consequences

- A machine whose cache path holds such a byte, in its home directory's name for example, must
  set `NAMI_BAZEL_CACHE` to another path; the refusal says so.

## Alternatives considered

- **Leave the amended texts as they are.** They would record as open a gap that the code has
  closed.

## Evidence

- `bazel/bazel.sh` and `xtask/tests/bazel_sh.rs` in the pull request that adds this ADR.
- Bazel 9.3.3's `src/main/cpp/rc_file.cc` and `src/main/cpp/util/strings.cc`, and its errors
  for `--jobs=bogus`, `--jobs=0` and `--local_resources=cpu=auto`, which `bazel info` prints.
- #862, which proposed the fix.
