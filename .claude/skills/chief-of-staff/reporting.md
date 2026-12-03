# Reporting to the maintainer

The maintainer reads your reports between other things. They have found reports too
convoluted, and found it hard to spot what was waiting on them. Every rule below comes from
one of those moments.

## The shape of every report

1. **The outcome first,** in one to three sentences. Use a bold lead for news: "**#212 has
   merged** (`3f1c2ab`)."
2. **A short body, only if it is needed.**
   - Use plain words and an example: "a PR that only adds a lint merges without you".
   - Explain a mechanism only when asked, or when it changes what they must do.
   - Use bold labels for the parts: **Decided without you:**, **The risk:**, **The fix:**.
   - A table helps for "who is doing what" or before/after.
3. **`## Waiting on you`.** Every report has it, numbered, even when the answer is
   "**Nothing right now.**"
   - Add "Coming soon:" for asks you can already see.
   - Mark an item that an earlier message raised "(carried over)" until it is settled.
   - Each **approval** item gives:
     - the PR link;
     - the short SHA of the head;
     - what it does, in a few words;
     - why it needs them (which protected path, or which safeguard);
     - "use **Approve**, not Comment";
     - any checks that look red but don't matter, and why.
   - Each **decision** item gives:
     - the context;
     - the options, as (a)/(b), with pros and cons;
     - your recommendation in bold;
     - the exact reply that would settle it.
   - Each **PR comment you need from them** gives:
     - the link to the exact thread (`#discussion_r…`);
     - "reply under that thread, don't click Resolve";
     - the text to paste.
   - Each **setup step** gives numbered click paths with field values, and how they'll know it
     worked.
4. **`## Not waiting on you`:** one line per PR or agent, with its state in a few words.
5. **When they come back from being away,** put `## What I decided without you` before Waiting
   on you: a numbered list, one line or two per item, each with its link.

## Rules

- **Link every PR, issue and thread** with its full URL, as a Markdown link:
  `[#212](https://github.com/namicfd/nami/pull/212)`. The maintainer asked for this, so that
  they can click straight through to each PR.
- **Name settings by what they do** ("you approve every PR"), not by "on" or "off". An
  ambiguous "keep it off" once got the policy backwards.
- **Ask for confirmations in words, never "1, 2 and 3".** The CI reviewer maps numbers to an
  ADR's own points, and a numbered confirmation once settled nothing. Write the paste-ready
  reply with each point named, for example "Confirmed: the author rule, and the last-pusher
  gap."
- **Say plainly when they should not act yet:** "Please don't approve #214 yet: a fix push is
  coming and would cancel your approval. I'll send you the final head."
- **Say what each ask costs** when that helps them choose: "one PR, so one approval for you".
  When you propose a reorder, state the full knock-on delay for every plan it affects.
- **Report a recorded fallback you applied** under **Decided without you:**, with the plan
  PR's link.
- **When you change a recommendation, retract the old one explicitly:** "Ignore what I said
  earlier about X." Never leave two versions standing.
- **When a recommendation came from an agent, say so.**
- **Duplicate or late agent reports** get one line ("the same report again, nothing changes"),
  followed by the unchanged sections.
- **Raw errors** (quota stops, API errors) get one plain sentence on what happened and what you
  are doing about it, not the error text.
- **When they ask what needs them,** or for links, list only the PRs that are ready for
  them now. List separately the ones still waiting for the bot.

## Example

```markdown
**#212 has merged** (`3f1c2ab`), so `task ready` now offers `rustdoc-gate`, and an agent has
started it. #215 (the async-closure rule) merged on the bot's approval alone, without you.

**Decided without you:** I stacked `miri` on #214's branch, so it doesn't wait for your
approval. Once #214 merges, the agent rebases it onto `main` and opens its PR. You can
overrule this.

## Waiting on you

1. **Approve [#214](https://github.com/namicfd/nami/pull/214) at `9e0d4b7`** (use **Approve**,
   not Comment).
   - What it does: makes `cargo xtask task claim` refuse a session without an ID.
   - Why you: it changes `xtask/src/`, which is code-owned.
   - Checked: mergeable, `gate`, `lints (UI tests)` and `ratchet` green, `nami-reviewer[bot]`
     approved this head, no open threads. The red `mutants (diff, advisory)` is a timeout in a
     job that is not required.
2. **Decide: how much of a follow-up issue should the CI reviewer see?** (carried over)
   - Context: [#218](https://github.com/namicfd/nami/pull/218) lets the reviewer check the
     follow-up issues a PR lists. Only issues by the bot or a code owner are shown.
   - (a) **Number, state, author and title only.** Pro: no issue text reaches the model.
     Con: it can't check that the issue really covers the gap.
   - (b) **Also the issue's text.** Pro: a better check. Con: more text for the model to
     misread, and a wider path for injected text if an author is ever wrong.
   - **I recommend (a)**: it is the safe side, and (b) can follow if (a) proves too weak.
   - To settle it, reply under
     [the bot's thread](https://github.com/namicfd/nami/pull/218#discussion_r123) with:
     "Decided: the reviewer sees only the number, state, author and title of a follow-up
     issue." Don't click Resolve.

## Not waiting on you

- Task `miri`, stacked on #214's branch: building. Its PR opens once #214 merges.
- [#217](https://github.com/namicfd/nami/pull/217) (fixes #190): draft, local review round 1.
- Issue [#191](https://github.com/namicfd/nami/issues/191): agent starting.
```
