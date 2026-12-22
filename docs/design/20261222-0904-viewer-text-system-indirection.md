# ADR-20261222-0904: The viewer's text system is an indirection exception

- Date: 2026-12-22
- Deciders: maintainer
- Amends: ADR-20261204-1111 (point 4's row table, as ADR-20261217-0625, point 2, has it, and
  the sentence under Consequences on its one exception), ADR-20261217-0631 (point 4, the
  sentence on the one row)
- Summary: `INDIRECTION_EXCEPTIONS` gains a second row, for `text_system` in
  `apps/viewer/src/headless.rs` with the variants `target_os = "linux"` and
  `not(target_os = "linux")`, for the reason of taskui's row: gpui's headless platform takes
  its text system as `Arc<dyn PlatformTextSystem>`. Outside its test modules, nothing else in
  the viewer's source may write a `dyn` or a function pointer type.
- Changed: 2026-12-22, #1113, ruled by the maintainer: the Summary and the Consequences speak of
  what the viewer's source writes, not of every `dyn` that it holds

## Context

The viewer renders any of its states to PNG headlessly (ADR-20261217-0004, point 7), as
ADR-20261201-2115, point 5, asks of every app and ADR-20261217-0002, point 3, keeps for the
apps with a GUI. gpui renders headlessly through `HeadlessAppContext::with_platform`, whose
first parameter is the text system as an `Arc<dyn PlatformTextSystem>`. On Linux the generic
headless platform lays text out but draws no glyphs, so the viewer passes gpui_wgpu's
cosmic-text system; elsewhere it passes the platform's own, which
`gpui_platform::current_platform(..).text_system()` returns as an `Arc<dyn PlatformTextSystem>`.
taskui does the same, in its own `text_system`.

tidy's `kernel-indirection` bans `dyn` trait objects outside `xtask/` (ADR-20261204-1111) and
excuses only the functions of `INDIRECTION_EXCEPTIONS`, whose one row is taskui's `text_system`.
A new row needs a policy ADR that amends ADR-20261204-1111 (its point 4), and since
ADR-20261129-1613 an ADR on `main` changes only through a new ADR.

The viewer could pass the text system without writing `dyn`: an expression handed straight to
`with_platform`, or a binding whose type is inferred, coerces to the trait object with no `dyn`
in the source, and tidy, which reads source text, would see nothing. The indirection would
still be there. That is a route round the check, which AGENTS.md ("Evasion routes") sends to
the maintainer, so the plan `viewer` (task `viewer-headless`) proposes the exception openly
instead.

## Decision

1. **ADR-20261204-1111, point 4, the row table,** as ADR-20261217-0625, point 2, has it, gains
   this row:

   | File | Function | Variants | Reason |
   |---|---|---|---|
   | `apps/viewer/src/headless.rs` | `text_system` | `target_os = "linux"`, `not(target_os = "linux")` | gpui's headless platform takes its text system as `Arc<dyn PlatformTextSystem>`, and `gpui_platform::current_platform(..).text_system()` returns one |

   The row works as every row does (ADR-20261217-0625, points 1 and 3): it excuses only the
   top-level functions of that name in that file whose `#[cfg]` predicate it lists, and it is
   reported when a listed variant is missing or holds no indirection.
2. **ADR-20261204-1111, Consequences, the exception.** Read "The one exception, in
   `apps/taskui`, hands a `dyn` value to gpui, which calls it; a cycle through it would cross
   crates, which the lint does not follow in any case. Dylint skips `taskui` until the lints
   move to a newer nightly (ADR-20261203-0900)." as "The two exceptions, in `apps/taskui` and
   `apps/viewer`, each hand a `dyn` value to gpui, which calls it; a cycle through one would
   cross crates, which the lint does not follow in any case. Dylint skips `taskui` and
   `viewer` until the lints move to a newer nightly (ADR-20261203-0900, ADR-20261217-0002,
   point 4)."
3. **ADR-20261217-0631, point 4.** Read "The one row of `INDIRECTION_EXCEPTIONS` is source
   text, so it needs nothing here." as "The rows of `INDIRECTION_EXCEPTIONS` are source text,
   so they need nothing here."

The rest of ADR-20261204-1111, ADR-20261217-0625 and ADR-20261217-0631 stands.

## Enforcement

- Point 1: tidy's rule `kernel-indirection` (`xtask/src/tidy/rust_source.rs`): the second row
  of `INDIRECTION_EXCEPTIONS`, which `excusable_functions` and
  `miscounted_indirection_exceptions` read as they read the first. The unit test
  `indirection_exceptions_name_real_files` checks that the row's file exists and that the row
  says why. That a new row comes with a policy ADR stays review's (ADR-20261204-1111,
  Enforcement): `rust_source.rs` is a rule path, so a change to the table is a ratchet `edit`,
  which waits for a code owner or the reviewer app (ADR-0022).
- Points 2 and 3 record consequences; they have no mechanism.

## Consequences

- The viewer renders headlessly as taskui does: on Linux in its tests, through Mesa's software
  Vulkan, and on macOS through its binary in `.github/workflows/taskui.yml`'s `viewer (macos)`
  job.
- Two rows hold one reason. When gpui's headless API stops asking for a trait object and the
  apps' `text_system`s drop their `dyn`, each row that no longer matches its file is reported,
  so the rows go with the code.
- Every later `dyn` or function pointer type that the viewer's source writes, outside these two
  functions and test modules, is still reported. So is one in any other function named
  `text_system` in the file, of another `#[cfg]` predicate or none, or in a module, an `impl` or
  a trait; such a function without a `dyn` or a function pointer is not.
- A `dyn` that a coercion or inference introduces at a call site, as in `app()` of the same file,
  is not reported: ADR-20261204-1111, Consequences, records that limit.

## Alternatives considered

- **Let the type be inferred, so that no `dyn` appears.** Lost: the indirection stays and only
  the check stops seeing it, a route round the check (Context).
- **Share taskui's `text_system`,** through a dependency on taskui or a crate of the GUI apps'
  headless code. Lost: an app may depend on another app only when it has a GUI and the other
  has none (ADR-20261217-0002, point 2), and taskui and such a crate both depend on gpui. A
  change of that rule for the two variants of a three-line function would be a larger decision
  than this row.
- **A row for a path pattern,** such as every app's `src/headless.rs`. Lost: ADR-20261204-1111
  chose rows per function so that no file grows indirection unseen, and a pattern would excuse
  a new app's file without an ADR.

## Evidence

- gpui at the pinned Zed revision e09d1f018fca98faff8e8eb3c8beddf9d29e2231:
  `HeadlessAppContext::with_platform(platform_text_system: Arc<dyn PlatformTextSystem>, ..)`
  (`crates/gpui/src/app/headless_app_context.rs`) and
  `fn text_system(&self) -> Arc<dyn PlatformTextSystem>` on the `Platform` trait
  (`crates/gpui/src/platform.rs`).
- tidy on the branch of task `viewer-headless`, before the row: `kernel-indirection` reports
  the two `dyn`s of `text_system` in `apps/viewer/src/headless.rs`, one per variant, and
  nothing else outside `xtask/` and `lints/ui/` but what taskui's row excuses.
