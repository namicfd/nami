# ADR-20261217-0752: The key-job rule reads the quotes and substitutions that #397 lists

- Date: 2026-12-17
- Deciders: maintainer
- Amends: ADR-0023 (Enforcement, the item on `workflow-key-job`: the token step holds no backtick)
- Summary: `workflow-key-job` reads the five text forms of issue #397, and the CI app's token step
  may hold no backtick. The issue's proposal of a workflow linter such as zizmor is dropped on
  purpose. The forms known to be missed are listed in the rule's detail, and a further contrived
  nesting of quotes and expansions that the reader misses is an accepted known limit (point 3).
- Changed: 2026-12-22, #1103, ruled by the maintainer: only the backtick ban, the dropped linter and
  the reader's limit are decided here; ADR-0023's Enforcement holds the rest

## Context

`workflow-key-job` (ADR-0023, Enforcement) reads a workflow's text without a YAML or a shell
parser, so it misses some forms. Issue #397 lists five, such as a quoted first word (`"trap"`) in
the CI app's token step. The pull request that fixes it closes all five in
`xtask/src/tidy/text.rs`. It also closes the two forms that a comment on the issue adds: a `\'`
outside quotes, and a quote that one line opens and the next line closes.

1. A `''` is no longer read as one quote, except in an index `[''name'']`, so the check for
   the whole `github` context reads `''` as an empty literal or as a quote inside one.
2. In the token step, the text is also cut at `$(` inside double quotes.
3. White space is dropped only inside a `[` that a `]` closes on the same line.
4. The token step's commands are read with escapes, ANSI-C `$'..'` quotes, line
   continuations and comments, across the whole script rather than line by line. A `#` starts
   a comment only where bash starts one, so a `#` inside a parameter expansion `${..}`, as in
   `${x:-a #}`, is part of the word. The first word of a command is read without its quotes
   and backslashes. A script that leaves a quote or `${..}` open is reported, and so is one
   with a `'` inside a `${..}` within double quotes, also where those double quotes open
   inside another `${..}`, as in `${x:-"${y:-'a}"}`. A `$(..)` inside double quotes starts
   unquoted, so a `'` in `"$(echo ${x:-'a'})"` opens a quote as usual.
5. Inside `${{ }}`, white space around a `.` is dropped.

Backtick substitutions were the one form whose reading kept growing: inside backticks a
backslash means something else, the closing backtick ends a quote that is still open, and
substitutions nest through escaped backticks. Nothing needs them in the token step: `queue.yml`
writes `$(..)`, which does the same.

The issue also proposed evaluating a workflow linter such as zizmor, or a YAML reader and a
shell word splitter inside xtask. The maintainer declined zizmor for this rule. A new pinned
tool or crate is ADR-0001's call, and the text rules now cover the forms the issue found.

## Decision

1. **The CI app's token step holds no backtick,** not even in a quote or a comment. A step that
   needs a substitution writes `$(..)`.
2. **No workflow linter and no real parser.** The proposal of one is dropped on purpose, not
   deferred. The forms that the rule's text reading still misses are listed in its detail.
3. **The limit of the token step's reader.** The rule guards against honest mistakes, not against
   a script written to evade it. After the fix round that added this point, a further contrived
   nesting of quotes and expansions that the reader misses, also one that the line-by-line reader
   before it reported, is an accepted known limit. A review lists such a case as a suggestion, not
   as blocking. This does not cover a miss in a form that a workflow author would plausibly write:
   that still blocks. The source is the code owner's ruling on PR #988, points 2 and 3
   (<https://github.com/namicfd/nami/pull/988#issuecomment-7949893748>).

## Enforcement

The rule's checks are these functions in `xtask/src/tidy/text.rs`:

- `index_as_dots` and `expression_dots` read indices and spaced dots;
- `reads_whole_github` finds a read of the whole `github` context;
- `token_step_problem` reports a backtick anywhere in the token step;
- `shell_commands`, `ShellCuts` and `builtin_problem` read the token step's commands.

The rule's detail in `xtask/src/tidy/registry.rs` lists what they read and the known limits
that remain. The unit tests `pr_head_reads_see_literals_unclosed_brackets_and_spaced_dots`,
`token_step_checks_trap_and_export_through_quotes_and_lines`,
`token_step_reads_open_quotes_and_joins` and `token_step_reports_any_backtick` pin these
forms, and the existing tests and fixtures of `workflow-key-job` still pass unchanged.

## Consequences

- A token step with a backtick is reported, wherever the backtick is. No workflow on `main`
  has one.
- In the token step, the old line-by-line reader checked a `trap` or `export` after every
  separator on a line. The new trap and export check reads the whole script, following bash's
  quotes, escapes, comments and line continuations. It does not rely on its reading of two
  kinds of script, and reports them instead: one that leaves a quote or `${..}` open, and one
  with a `'` inside a `${..}` within double quotes, which bash pairs after `#`, `%` or `/`,
  and whose reading after `:-`, `:=`, `:+` or `:?` the reader does not rely on.
  It does not read a `trap` or `export` whose first word is built from an expansion, as in
  `$()${x:-}\` followed by `trap ..` on the next line; there the program allow-list reports
  the step. By design it no longer reports a `trap` or `export` that bash never runs as a
  command: one in a comment that starts in the middle of a line, as in `a # ; export X`; one
  after an escaped separator, as in `a \; export X`; one that a line continuation joins to
  the command before it, as part of a word (`a\` followed by `export X`, which bash reads as
  `aexport`) or as an argument; and one inside a quote that a line opens and a later line
  closes.
- This is no proof that the token step's reader reports every `trap` or `export` that the old one
  did. A contrived nesting of quotes and expansions may still hide one, which point 3 accepts.
- For the reads of the PR's head, which the token step's reader and point 3 do not touch, the rule
  reads no fewer of the reads it reported before. It stops reporting only text that was never a
  read. One example is `github.actor == 'github'` after a `''`, which the old one-quote reading
  put outside the literal. Another is text that only became a head's name once the white space
  after an unclosed `[` was dropped.
- A `''` inside a single-quoted YAML scalar is now read as two quotes, so
  `'${{ x == ''github'' }}'` is reported, though `github` there is text. The rule's detail
  says so. This false report is stricter than the rule, and no workflow on `main` has one.
- The known limits that remain are in the rule's detail. One is point 3's. Another is a word after
  a leading `$( )`, as in `$(echo) cargo run`, which is read as an argument, not a program. A
  third is a first word built from an expansion, as in `$a trap ..` or `${x:- export X}`: the trap
  and export check does not read it as a `trap` or `export`, but the word is no allowed program,
  so the step is still reported.

## Alternatives considered

- **Read backtick substitutions as bash does.** The reader would need the rules of the Context for
  backtick bodies, and would grow with each form found. A ban removes the whole class, and costs
  nothing, as `$(..)` does the same.
- **Adopt zizmor, or a YAML and shell parser.** This would bring in a new pinned tool or
  crate, which is ADR-0001's call. The maintainer declined zizmor for this rule, and the forms
  that #397 found are closed without one.

## Evidence

- Issue #397 and its comment: the text forms, filed from the CI review of #356.
- The pull request that fixes #397, PR #988: the checks, their tests, the rule's detail, and the
  maintainer's rulings on zizmor, on backticks and on the limit of point 3.
