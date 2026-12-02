//! ANSI escape sequences in what the ratchet's tools print. The ratchet runs them without color,
//! but a head's xtask, or a tool that ignores `CARGO_TERM_COLOR`, could still print some, so
//! the parsers of output written for people (rustc's diagnostics, tidy's reports and
//! cargo-mutants' listing) read it through [`without_escapes`].

/// Where an escape sequence is, in [`without_escapes`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum Escape {
    /// In plain text, outside any escape sequence.
    Outside,
    /// After `ESC`.
    Started,
    /// After `ESC` and intermediate bytes, such as the `(` of `ESC ( B`.
    Intermediate,
    /// In the parameters of a control sequence: after `ESC [`, before the final byte.
    Control,
    /// In an operating system command, such as a hyperlink: after `ESC ]`, before `BEL` or
    /// `ESC \`.
    Command,
}

/// `text` without its ANSI escape sequences:
///
/// - a control sequence `ESC [ ... final`, such as the `ESC[1mESC[91m` that colors rustc's `error`;
/// - an operating system command `ESC ] ...`, ended by `BEL` or `ESC \`, such as a hyperlink;
/// - otherwise `ESC`, any intermediate bytes (`0x20` to `0x2f`), and the character after them.
///
/// A malformed sequence never swallows a line or another sequence: every sequence ends at `\n`,
/// which is kept, and an `ESC` inside one starts a new one. Within its line, an unended sequence
/// still runs to the next character that could end it: `ESC [error` loses the `e`, a final byte.
/// rustc and cargo never print one.
#[must_use]
pub(crate) fn without_escapes(text: &str) -> String {
    let intermediate = |character: char| ('\u{20}'..='\u{2f}').contains(&character);
    let mut plain = String::with_capacity(text.len());
    let mut state = Escape::Outside;
    for character in text.chars() {
        state = match state {
            _ if character == '\u{1b}' => Escape::Started,
            Escape::Outside => {
                plain.push(character);
                Escape::Outside
            }
            _ if character == '\n' => {
                plain.push(character);
                Escape::Outside
            }
            Escape::Started if character == '[' => Escape::Control,
            Escape::Started if character == ']' => Escape::Command,
            Escape::Started | Escape::Intermediate if intermediate(character) => {
                Escape::Intermediate
            }
            Escape::Control if !('\u{40}'..='\u{7e}').contains(&character) => Escape::Control,
            Escape::Command if character != '\u{7}' => Escape::Command,
            Escape::Started | Escape::Intermediate | Escape::Control | Escape::Command => {
                Escape::Outside
            }
        };
    }
    assert!(plain.len() <= text.len(), "removing escapes adds nothing");
    assert!(!plain.contains('\u{1b}'), "every escape character is removed");
    assert_eq!(plain.matches('\n').count(), text.matches('\n').count(), "every line break is kept");
    plain
}

#[cfg(test)]
mod tests {
    use super::without_escapes;

    // Goal: each form of escape is dropped, and nothing else.
    #[test]
    fn escapes_are_dropped() {
        assert_eq!(without_escapes("\u{1b}[1m\u{1b}[91merror\u{1b}[0m: x"), "error: x");
        assert_eq!(without_escapes("a\u{1b}7b\u{1b}"), "ab", "short escapes are dropped");
        assert_eq!(without_escapes("a\u{1b}(Bb"), "ab", "with intermediate bytes too");
        let linked = "\u{1b}]8;;file:///c.rs\u{1b}\\c.rs\u{1b}]8;;\u{7}:1:26";
        assert_eq!(without_escapes(linked), "c.rs:1:26", "hyperlinks are dropped");
        assert_eq!(without_escapes("plain: text\n"), "plain: text\n", "plain text is kept");
    }

    // Goal: a malformed sequence ends at a line break, which is kept, and an `ESC` in a
    // sequence starts a new one instead of being eaten as its final character. Within a line,
    // the stated limit holds: an unended control sequence runs to the next final byte.
    #[test]
    fn malformed_escapes_end_early() {
        assert_eq!(without_escapes("\u{1b}[\nerror: x"), "\nerror: x", "a control sequence");
        assert_eq!(without_escapes("\u{1b}]8;;\nerror: x"), "\nerror: x", "a command");
        assert_eq!(without_escapes("\u{1b}(\nerror: x"), "\nerror: x", "intermediate bytes");
        assert_eq!(without_escapes("\u{1b}\nerror: x"), "\nerror: x", "a bare `ESC`");
        assert_eq!(without_escapes("\u{1b}\u{1b}[1merror"), "error", "`ESC ESC`");
        assert_eq!(without_escapes("\u{1b}[1\u{1b}[0merror"), "error", "`ESC` in parameters");
        assert_eq!(without_escapes("\u{1b}]8;;x\u{1b}[0merror"), "error", "`ESC` in a command");
        assert_eq!(
            without_escapes("\u{1b}[error: x"),
            "rror: x",
            "within a line, a final byte ends it"
        );
    }
}
