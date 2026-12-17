//! Finds a heredoc operator in a shell command, for the `pre-bash` hook.
//!
//! A heredoc that ends early makes bash run the rest of its text as commands, so agents write
//! text to a file with the Write tool and pass the file instead (AGENTS.md, Workflow; ADR-0032).
//! The hook refuses a command in which [`operator`] finds a heredoc, or nesting too deep to
//! follow.
//!
//! The scan is a conservative tokenizer, not a shell parser. A heredoc operator is `<<`, an
//! optional `-`, optional blanks, then the start of a word, which may be quoted (`<<EOF`,
//! `<<-'EOF'`, `<< "EOF"`); a line continuation (backslash-newline) between its `<`s is
//! removed, as bash removes it. It counts in shell words: the command itself, a subshell, and the
//! inside of `$(..)`, `<(..)`, `>(..)` and backquotes, also when those sit inside double quotes,
//! as in `git commit -m "$(cat <<'EOF' ..)"`. It does not count:
//!
//! - a here-string, `<<<`;
//! - text in single quotes, `$'..'` or double quotes, such as a `--jq` filter;
//! - `$((..))` and `((..))` arithmetic, such as `$((1 << 3))`;
//! - a comment, from a `#` that starts a word to the end of its line, or inside backquotes to the
//!   closing backquote that no backslash escapes. A `#` after an escaped blank, as in `a\ #b`, is
//!   inside its word. A line continuation that the scan reads in shell words is removed, as bash
//!   removes it, so what precedes it decides; an escaped backslash before a newline, or one that
//!   ends a comment, is no continuation;
//! - a backslash-escaped `<`.
//!
//! Nesting of more than [`DEPTH_MAX`] constructs is refused too, since the scan cannot tell
//! what it holds.
//!
//! Known limits, which are notes rather than gaps (a false refusal costs one retry, and the
//! hook stops honest mistakes, not a command built to dodge it):
//!
//! - A command run by another interpreter from a quoted string, as in `bash -c '..'`, `sh -c ".."`,
//!   `ssh host '..'` or `eval "$text"`, is not looked into, nor is a script file that the agent
//!   writes with the Write tool and then runs.
//! - `case` patterns end in `)`, which closes a `$(` early. Unquoted, the scan reads on in shell
//!   words and still finds a later heredoc; inside double quotes, as in `"$(case $y in a) ..;;
//!   esac; cat <<EOF ..)"`, it reads on as quoted text and misses it.
//! - `${..}` expansions and the old `$[..]` arithmetic are read as plain words, so a `<<` in them,
//!   as in `${x//<<EOF/}`, is refused.
//! - `$((` and `((` always open arithmetic, even where bash would read a subshell in a subshell, as
//!   in `((cd a; cat <<EOF) )`.
//! - Line continuations are removed only between the `<`s of an operator and before a `#`;
//!   elsewhere the scan reads the bytes as they stand.

/// Most constructs (subshells, substitutions, quotes and arithmetic) that the scan follows
/// nested in one another.
pub const DEPTH_MAX: usize = 64;

/// What the scan found that makes the hook refuse a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finding {
    /// A heredoc operator, at this byte offset of the command.
    Heredoc(usize),
    /// Nesting of more than [`DEPTH_MAX`] constructs; the one too many opens at this offset.
    TooDeep(usize),
}

/// The bytes that end a shell word outside quotes, besides blanks and newlines.
const METACHARACTERS: &[u8] = b";&|()<>";

/// What closes the innermost construct that the scan is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Context {
    /// Shell words: the command itself, or a subshell or substitution, closed by `)`.
    Words,
    /// Shell words inside backquotes, closed by the next backquote.
    Backquoted,
    /// Inside double quotes, closed by `"`.
    DoubleQuoted,
    /// Inside `$((` or `((`, closed by `))`, or by a lone `)` when no inner `(` is open, which
    /// is how a subshell in a substitution such as `$((cd a) )` ends; holds the number of
    /// inner `(` still open.
    Arithmetic(u32),
}

/// The first heredoc operator in `command`, as the module doc defines it, or the first nesting
/// too deep to follow, whichever comes first; `None` if there is neither.
#[must_use]
pub fn operator(command: &str) -> Option<Finding> {
    let mut scan = Scan {
        bytes: command.as_bytes(),
        position: 0,
        stack: vec![Context::Words],
        escaped: 0,
        continued: 0,
        continued_from: 0,
    };
    // Every step moves past at least one byte, so the scan ends within this bound.
    for _ in 0..=command.len() {
        let before = scan.position;
        if before >= command.len() {
            return None;
        }
        let context = *scan.stack.last().expect("the outermost context is never closed");
        let step = match context {
            Context::Words | Context::Backquoted => scan.words(context),
            Context::DoubleQuoted => scan.double_quoted(),
            Context::Arithmetic(open) => scan.arithmetic(open),
        };
        match step {
            Step::Next => assert!(scan.position > before, "every step moves forward"),
            Step::Heredoc => {
                let rest = command.get(before..).unwrap_or_default();
                assert!(rest.starts_with('<'), "a heredoc starts with `<`: {rest:?}");
                return Some(Finding::Heredoc(before));
            }
            Step::TooDeep => {
                assert_eq!(scan.stack.len(), DEPTH_MAX + 1, "the scan stopped at the limit");
                return Some(Finding::TooDeep(before));
            }
        }
    }
    unreachable!("the scan of {} bytes took more steps than bytes", command.len())
}

/// The outcome of one step of the scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// The scan moved forward; go on.
    Next,
    /// A heredoc operator starts at the current position.
    Heredoc,
    /// The nesting went past [`DEPTH_MAX`] at the current position.
    TooDeep,
}

/// A scan over the bytes of one command. Every byte that matters is ASCII, and no byte of a
/// multi-byte UTF-8 character is, so the scan reads bytes.
struct Scan<'a> {
    /// The command.
    bytes: &'a [u8],
    /// The offset of the next byte to read.
    position: usize,
    /// The open constructs, outermost first; the first is always [`Context::Words`].
    stack: Vec<Context>,
    /// The offset just past the last byte that a backslash escaped, or 0.
    escaped: usize,
    /// The offset just past the last line continuation read in shell words, or 0.
    continued: usize,
    /// Where the run of adjacent line continuations that ends at `continued` starts.
    continued_from: usize,
}

impl Scan<'_> {
    /// The byte `offset` bytes past the position, if the command has one.
    fn byte_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.position + offset).copied()
    }

    /// True if the command continues with `text` at the position.
    fn continues_with(&self, text: &[u8]) -> bool {
        self.bytes.get(self.position..).is_some_and(|rest| rest.starts_with(text))
    }

    /// Moves `count` bytes forward, at most to the end of the command.
    fn advance(&mut self, count: usize) -> Step {
        assert!(count > 0, "a step moves forward");
        self.position = (self.position + count).min(self.bytes.len());
        Step::Next
    }

    /// Opens `context` after moving `count` bytes forward, unless that is too deep.
    fn open(&mut self, context: Context, count: usize) -> Step {
        if self.stack.len() > DEPTH_MAX {
            return Step::TooDeep;
        }
        self.stack.push(context);
        self.advance(count)
    }

    /// Closes the innermost context after moving `count` bytes forward. The outermost one stays
    /// open, so a stray `)` is read as a plain byte.
    fn close(&mut self, count: usize) -> Step {
        let innermost = *self.stack.last().expect("the scan is inside a context");
        let closing = match innermost {
            Context::Words | Context::Arithmetic(_) => b')',
            Context::Backquoted => b'`',
            Context::DoubleQuoted => b'"',
        };
        assert_eq!(self.byte_at(0), Some(closing), "{innermost:?} closes only at its closing byte");
        if self.stack.len() > 1 {
            self.stack.truncate(self.stack.len() - 1);
        }
        self.advance(count)
    }

    /// Asserts that a quoted string skipped up to the position ended at its closing quote, or
    /// that nothing closed it and the scan is at the end.
    fn assert_past_quote(&self) {
        let previous = self.position.checked_sub(1).and_then(|index| self.bytes.get(index));
        let at_end = self.position == self.bytes.len();
        assert!(at_end || previous == Some(&b'\''), "a quoted string ends at a quote");
    }

    /// One step in shell words, outside any quotes.
    fn words(&mut self, context: Context) -> Step {
        assert!(matches!(context, Context::Words | Context::Backquoted), "{context:?} is words");
        let byte = self.byte_at(0).expect("the caller checked the end");
        match byte {
            b'\\' => self.skip_escaped(),
            b'\'' => self.skip_single_quoted(),
            b'"' => self.open(Context::DoubleQuoted, 1),
            b'`' if context == Context::Backquoted => self.close(1),
            b'`' => self.open(Context::Backquoted, 1),
            b'$' => self.dollar(context),
            b'(' if self.byte_at(1) == Some(b'(') => self.open(Context::Arithmetic(0), 2),
            b'(' => self.open(Context::Words, 1),
            b')' if context == Context::Words => self.close(1),
            b'#' if self.starts_word() => self.skip_comment(context),
            b'<' => self.less_than(),
            _ => self.advance(1),
        }
    }

    /// One step inside double quotes.
    fn double_quoted(&mut self) -> Step {
        let byte = self.byte_at(0).expect("the caller checked the end");
        match byte {
            b'\\' => self.advance(2),
            b'"' => self.close(1),
            b'`' => self.open(Context::Backquoted, 1),
            b'$' => self.dollar(Context::DoubleQuoted),
            _ => self.advance(1),
        }
    }

    /// One step inside arithmetic with `open` inner parentheses still open.
    fn arithmetic(&mut self, open: u32) -> Step {
        let byte = self.byte_at(0).expect("the caller checked the end");
        match byte {
            b'(' => {
                self.set_innermost(Context::Arithmetic(open + 1));
                self.advance(1)
            }
            b')' if open == 0 && self.byte_at(1) == Some(b')') => self.close(2),
            b')' if open == 0 => self.close(1),
            b')' => {
                self.set_innermost(Context::Arithmetic(open - 1));
                self.advance(1)
            }
            b'`' => self.open(Context::Backquoted, 1),
            // `dollar` reads its context only to ask whether it is shell words, and arithmetic
            // of any depth is not:
            // #[gamma::skip(expr.increment, reason = "any depth of arithmetic reads the same")]
            b'$' => self.dollar(Context::Arithmetic(open)),
            _ => self.advance(1),
        }
    }

    /// Replaces the innermost context, which is arithmetic, with `context`.
    fn set_innermost(&mut self, context: Context) {
        let innermost = self.stack.last_mut().expect("the scan is inside a context");
        assert!(matches!(innermost, Context::Arithmetic(_)), "only arithmetic counts parentheses");
        *innermost = context;
    }

    /// A `$` in `context` and what it opens: arithmetic, a command substitution, or, in shell
    /// words, an ANSI-C quoted string.
    fn dollar(&mut self, context: Context) -> Step {
        assert_eq!(self.byte_at(0), Some(b'$'), "the scan is at a dollar sign");
        let in_words = matches!(context, Context::Words | Context::Backquoted);
        if self.continues_with(b"$((") {
            self.open(Context::Arithmetic(0), 3)
        } else if self.continues_with(b"$(") {
            self.open(Context::Words, 2)
        } else if in_words && self.continues_with(b"$'") {
            self.skip_ansi_quoted()
        } else {
            self.advance(1)
        }
    }

    /// Moves past a single-quoted string, or to the end of the command if nothing closes it.
    fn skip_single_quoted(&mut self) -> Step {
        assert_eq!(self.byte_at(0), Some(b'\''), "the scan is at an opening quote");
        let rest = self.bytes.get(self.position + 1..).unwrap_or_default();
        // #[gamma::skip(expr.increment, reason = "`advance` clamps a step past the end")]
        let length = rest.iter().position(|&byte| byte == b'\'').map_or(rest.len(), |end| end + 1);
        let step = self.advance(1 + length);
        // #[gamma::skip(stmt.delete_call, reason = "an assertion that holds changes no output")]
        self.assert_past_quote();
        step
    }

    /// Moves past a `$'..'` string, in which a backslash escapes the next byte.
    fn skip_ansi_quoted(&mut self) -> Step {
        assert!(self.continues_with(b"$'"), "the scan is at an ANSI-C quote");
        let start = self.position + 2;
        let rest = self.bytes.get(start..).unwrap_or_default();
        let mut escaped = false;
        let mut length = rest.len();
        for (index, &byte) in rest.iter().enumerate() {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'\'' => {
                    length = index + 1;
                    break;
                }
                _ => {}
            }
        }
        let step = self.advance(2 + length);
        // #[gamma::skip(stmt.delete_call, reason = "an assertion that holds changes no output")]
        self.assert_past_quote();
        step
    }

    /// Moves past a backslash in shell words and the byte it escapes. An escaped byte's end is
    /// remembered, so that an escaped blank does not start a word. A backslash-newline is a line
    /// continuation, which bash removes, so it escapes nothing; the run of adjacent
    /// continuations it ends is remembered instead, so that what precedes the run decides
    /// whether a `#` after it starts a word.
    fn skip_escaped(&mut self) -> Step {
        assert_eq!(self.byte_at(0), Some(b'\\'), "the scan is at a backslash");
        let start = self.position;
        let continuation = self.byte_at(1) == Some(b'\n');
        let step = self.advance(2);
        if continuation {
            if self.continued != start {
                self.continued_from = start;
            }
            self.continued = self.position;
            assert!(self.continued_from < self.continued, "a run of continuations is not empty");
        } else {
            self.escaped = self.position;
            assert!(self.escaped > start, "an escape ends past its backslash");
        }
        step
    }

    /// True if the byte at the position starts a word: it is first, or follows a blank, a
    /// newline or a metacharacter that no backslash escaped. The line continuations that the
    /// scan read just before it are removed first, as bash removes them.
    fn starts_word(&self) -> bool {
        let end = if self.continued == self.position { self.continued_from } else { self.position };
        assert!(end <= self.position, "removing continuations moves back");
        let Some(before) = end.checked_sub(1) else { return true };
        if self.escaped == end {
            return false;
        }
        let previous = self.bytes.get(before).copied().expect("the end is within the command");
        previous.is_ascii_whitespace() || METACHARACTERS.contains(&previous)
    }

    /// The first offset from `from` on that is not the start of a line continuation.
    fn past_continuations(&self, from: usize) -> usize {
        let mut offset = from;
        // Each continuation takes two bytes, so this bound is never reached.
        for _ in 0..self.bytes.len() {
            if self.bytes.get(offset..offset + 2) != Some(b"\\\n".as_slice()) {
                break;
            }
            offset += 2;
        }
        assert!(offset >= from, "skipping continuations moves forward");
        offset
    }

    /// At a `<` in shell words: a here-string, a heredoc operator, or a plain redirection, with
    /// any line continuations between the `<`s removed.
    fn less_than(&mut self) -> Step {
        assert_eq!(self.byte_at(0), Some(b'<'), "the scan is at a `<`");
        let second = self.past_continuations(self.position + 1);
        if self.bytes.get(second) != Some(&b'<') {
            return self.advance(1);
        }
        let third = self.past_continuations(second + 1);
        if self.bytes.get(third) == Some(&b'<') {
            self.advance(third + 1 - self.position)
        } else if self.word_follows(third) {
            Step::Heredoc
        } else {
            // A shorter step lands on the second `<`, whose next byte is the same, so the scan
            // then advances one byte from there and only its step count changes:
            // #[gamma::skip(arith.add_to_mul, expr.decrement, reason = "only the steps change")]
            // #[gamma::skip(literal.int_decrement, reason = "only the steps change")]
            self.advance(second + 1 - self.position)
        }
    }

    /// Moves to the newline that ends a comment in `context`, or inside backquotes to the
    /// closing backquote that no backslash escapes, if that comes first, or to the end of the
    /// command.
    fn skip_comment(&mut self, context: Context) -> Step {
        assert_eq!(self.byte_at(0), Some(b'#'), "a comment starts with `#`");
        let backquoted = context == Context::Backquoted;
        let rest = self.bytes.get(self.position..).unwrap_or_default();
        let mut escaped = false;
        let mut length = rest.len();
        for (index, &byte) in rest.iter().enumerate() {
            match byte {
                b'\n' => {
                    length = index;
                    break;
                }
                _ if escaped => escaped = false,
                b'\\' if backquoted => escaped = true,
                b'`' if backquoted => {
                    length = index;
                    break;
                }
                _ => {}
            }
        }
        self.advance(length)
    }

    /// True if a heredoc word follows from offset `start` of the command: an optional `-`,
    /// optional blanks, then a byte that may start a word (quotes and backslashes included).
    fn word_follows(&self, start: usize) -> bool {
        let after = self.bytes.get(start..).unwrap_or_default();
        let word = after.strip_prefix(b"-").unwrap_or(after);
        let first = word.iter().find(|&&byte| byte != b' ' && byte != b'\t');
        first.is_some_and(|byte| !byte.is_ascii_whitespace() && !METACHARACTERS.contains(byte))
    }
}

#[cfg(test)]
mod tests {
    use super::{DEPTH_MAX, Finding, operator};

    // Goal: every common way to write a heredoc is found, at the offset of its `<<`, also
    // inside a command substitution in double quotes, in backquotes and in a subshell.
    #[test]
    fn heredocs_are_found() {
        let cases = [
            ("cat > notes.md <<EOF\ntext\nEOF", 15),
            ("cat > notes.md << EOF\ntext\nEOF", 15),
            ("cat <<-EOF\n\ttext\n\tEOF", 4),
            ("cat <<- 'EOF'\ntext\nEOF", 4),
            ("git commit -F - <<'MSG'\nSubject\nMSG", 16),
            ("gh pr create --body-file - <<\"BODY\"\ntext\nBODY", 27),
            ("git commit -m \"$(cat <<'EOF'\nSubject\nEOF\n)\"", 21),
            ("echo `cat <<EOF\nx\nEOF\n`", 10),
            ("(cd docs && cat <<EOF > a\nx\nEOF\n)", 16),
            ("x=$(cat <<EOF\nx\nEOF\n)", 8),
            ("diff <(cat <<A\nx\nA\n) b", 11),
            ("echo '<<EOF' && cat <<EOF\nx\nEOF", 20),
            ("echo $((1 << 3)) && cat <<EOF\nx\nEOF", 24),
            ("cat<<EOF\nx\nEOF", 3),
            ("echo $# <<EOF\nx\nEOF", 8),
            ("echo é <<EOF\nx\nEOF", 8),
            ("cat <\\\n<EOF\nx\nEOF", 4),
            ("cat <<\\\nEOF\nx\nEOF", 4),
        ];
        for (command, offset) in cases {
            assert_eq!(operator(command), Some(Finding::Heredoc(offset)), "{command:?}");
        }
    }

    // Goal: every construct opens and closes where bash opens and closes it, so the scan reads
    // a later `<<` in the right context. Method: each case hinges on one opening or closing
    // byte; a found heredoc is the command's last `<<`.
    #[test]
    fn constructs_close_where_bash_closes_them() {
        let cases = [
            ("echo a) && cat <<EOF\nx\nEOF", true),
            ("x=\"$(echo `echo )` <<EOF\nx\nEOF\n)\"", true),
            ("x=\"$(echo `ls`) <<EOF\"", false),
            ("x=\"$( (echo) <<EOF\nx\nEOF\n)\"", true),
            ("x=\"$(echo) <<EOF\"", false),
            ("echo \"a\" && cat <<EOF\nx\nEOF", true),
            ("echo \"a \\\" <<EOF\"", false),
            ("x=\"`cat <<EOF\nx\nEOF\n`\"", true),
            ("echo $(( (1 + 2) << 3 )) && cat <<EOF\nx\nEOF", true),
            ("echo $(( $(cat <<EOF\n1\nEOF\n) + 1 ))", true),
            ("x=\"$(echo $((1)) <<EOF\nx\nEOF\n)\"", true),
            ("echo $((cd a) ; cat <<EOF\nx\nEOF", true),
            ("echo $(( ($(cat <<EOF\n1\nEOF\n)) + 1 ))", true),
            ("x=$((cd a)<<EOF\nx\nEOF\n)", true),
            ("x=$((cd a; (ls))<<EOF\nx\nEOF\n)", true),
            ("echo $(( ((1)) << 2 ))", false),
            ("cat $((1))<<EOF\nx\nEOF", true),
            ("echo $((`<<EOF cat\n1\nEOF\n` + 1))", true),
            ("cat <'a <<EOF'", false),
            ("cat <<<<EOF", false),
            ("cat <<<'<<EOF'", false),
            ("cat <<E<f\nx\nE", true),
            ("cat <<<a; cat <<EOF\nx\nEOF", true),
            ("x=\"$(cat <<)\" <<EOF\nx\nEOF", true),
            ("<<;<<EOF\nx\nEOF", true),
            ("x <<;<<EOF\nx\nEOF", true),
            ("echo $'a' && cat <<EOF\nx\nEOF", true),
            ("echo $'a\\'b' && cat <<EOF\nx\nEOF", true),
            ("cat $'ab'<<EOF\nx\nEOF", true),
            ("echo $(( `cat <<EOF\n1\nEOF\n` + 1 ))", true),
            ("echo a\\ #b; cat <<EOF\nx\nEOF", true),
            ("echo a\\\\ #b; cat <<EOF", false),
            ("echo a \\\n# don't\ncat <<EOF\nx\nEOF", true),
            ("echo a\\\n#b; cat <<EOF\nx\nEOF", true),
            ("echo a\\ \\\n#b; cat <<EOF\nx\nEOF", true),
            ("echo a \\\n# b; cat <<EOF", false),
            ("echo `ls #` && cat <<EOF\nx\nEOF", true),
            ("echo a\\\\\n# don't\ncat <<EOF\nx\nEOF", true),
            ("echo a # see C:\\\n# don't\ncat <<EOF\nx\nEOF", true),
            ("echo \\\\\n# cat <<EOF", false),
            ("echo a \\\n\\\n# b; cat <<EOF", false),
            ("echo `a #\\`'\ncat <<EOF\nx\nEOF\n`", true),
            ("grep x <\\\n<< \"$t\"", false),
        ];
        for (command, found) in cases {
            let expected = if found { command.rfind("<<").map(Finding::Heredoc) } else { None };
            assert_eq!(operator(command), expected, "{command:?}");
        }
    }

    // Goal: what only looks like a heredoc is let through: here-strings, `<<` in single, ANSI-C
    // or double quotes, in a `--jq` filter, in arithmetic, in a comment, escaped, or with no
    // word after it.
    #[test]
    fn lookalikes_are_not_heredocs() {
        let cases = [
            "grep -c x <<< \"$text\"",
            "wc -w <<<'one two'",
            "echo 'a << b'",
            "echo \"a << b\"",
            "echo $'it\\'s <<EOF'",
            "printf '%s\\n' \"$(echo \"<<EOF\")\"",
            "gh api repos/o/r/pulls --jq '.[] | select(.n << 2)'",
            "gh api repos/o/r/pulls --jq \".[] | .a << .b\"",
            "echo $((1 << 3))",
            "echo $(( (1 + 2) << 3 ))",
            "(( x <<= 2 ))",
            "echo \"$((1 << 3))\"",
            "ls # cat <<EOF",
            "ls\n# then cat <<EOF\nls",
            "echo \\<<EOF",
            "echo a <<",
            "echo a << ;",
            "echo 'unclosed << quote",
            "",
        ];
        for command in cases {
            assert_eq!(operator(command), None, "{command:?}");
        }
    }

    // Goal: nesting past the depth limit is a finding of its own, at the construct that passes
    // the limit, so that deep nesting cannot hide a heredoc; within the limit the heredoc is
    // found, and deep nesting with no heredoc in it is refused all the same.
    #[test]
    fn nesting_past_the_limit_is_refused() {
        let deep = |depth: usize, body: &str| format!("{}{body}{}", "$(".repeat(depth), ")");
        let heredoc = "cat <<EOF\nx\nEOF\n";
        let found = operator(&deep(DEPTH_MAX, heredoc));
        assert_eq!(found, Some(Finding::Heredoc(2 * DEPTH_MAX + 4)), "found at the limit");
        for body in [heredoc, "ls"] {
            let too_deep = operator(&deep(DEPTH_MAX + 1, body));
            let finding = Some(Finding::TooDeep(2 * DEPTH_MAX));
            assert_eq!(too_deep, finding, "past the limit: {body:?}");
        }
        assert_eq!(operator(&deep(DEPTH_MAX, "ls")), None, "deep but within the limit");
    }
}
