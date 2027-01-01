//! The lines of the side panel, which shows the selected task's details.
//!
//! The panel scrolls by whole lines, so a script reaches every state of it without knowing how the
//! window breaks the text. A line is a paragraph: `plan.md` breaks its text at 100 columns, which
//! would leave ragged lines in a narrow panel.

use crate::model::{Holding, Plan, PlanTask, TaskState};

/// One line of the details, which the window breaks where it is too long for the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// How it looks.
    pub style: Style,
    /// Its text, which is not empty.
    pub text: String,
}

/// How a line of the details looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// The task's ID.
    Name,
    /// The task's title.
    Title,
    /// The task's state, on its state's colour.
    State,
    /// The heading of the lines after it.
    Heading,
    /// Plain text.
    Text,
}

/// The details of `task`, a task of `plan`: its ID, title and state with the claim, then its
/// dependencies, owner paths, acceptance tests and section of `plan.md`, each if it has any.
#[must_use]
pub fn lines(plan: &Plan, task: &PlanTask) -> Vec<Line> {
    let mut details = Vec::new();
    let mut add = |style: Style, text: String| {
        if !text.is_empty() {
            details.push(Line { style, text });
        }
    };
    add(Style::Name, task.identifier.clone());
    add(Style::Title, task.title.clone());
    let (word, facts) = standing(&task.state);
    add(Style::State, word);
    for fact in facts {
        add(Style::Text, fact);
    }
    add(Style::Text, format!("in plan {}", plan.name));
    for (heading, entries) in [
        ("Depends on", task.depends_on.clone()),
        ("Owner paths", task.owner_paths.clone()),
        ("Acceptance tests", task.acceptance.clone()),
        ("Plan", paragraphs(&task.section)),
    ] {
        if !entries.is_empty() {
            add(Style::Heading, heading.to_owned());
        }
        for entry in entries {
            add(Style::Text, entry);
        }
    }
    assert!(!details.is_empty(), "a task has at least its state");
    details
}

/// The word for `state`, and what else there is to say about it, one fact a line.
fn standing(state: &TaskState) -> (String, Vec<String>) {
    match state {
        TaskState::Done => ("done".to_owned(), Vec::new()),
        TaskState::Ready => ("ready".to_owned(), Vec::new()),
        TaskState::Claimed(Holding { holder, session, claimed_at, age, tip }) => {
            let mut facts = vec![format!("held by {holder}")];
            facts.extend(session.iter().map(|session_id| format!("session {session_id}")));
            facts.push(format!("since {claimed_at}"));
            facts.push(format!("branch tip {tip}"));
            (format!("claimed {age}"), facts)
        }
        TaskState::Blocked { waiting, can_stack_on } => {
            let mut facts = vec![format!("waits for {}", waiting.join(", "))];
            if !can_stack_on.is_empty() {
                facts.push(format!("can stack on {}", can_stack_on.join(", ")));
            }
            ("blocked".to_owned(), facts)
        }
    }
}

/// The paragraphs of the Markdown text `section`, each on one line.
///
/// A line goes on with the one before it, unless it is a list item, a heading, a table's row or
/// part of a fenced code block, or the one before it is blank, a heading or part of such a block.
fn paragraphs(section: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let (mut fenced, mut open) = (false, false);
    for line in section.lines() {
        let text = line.trim();
        let fence = text.starts_with("```");
        if text.is_empty() {
            // #[gamma::skip(assign_value.default, reason = "the default of a bool is false")]
            open = false;
        } else if fence || fenced || !open || starts_block(text) {
            found.push(line.trim_end().to_owned());
            open = !fence && !is_heading(text);
        } else {
            let last = found.last_mut().expect("an open paragraph has a first line");
            last.push(' ');
            last.push_str(text);
        }
        fenced ^= fence;
    }
    assert!(found.len() <= section.lines().count(), "joining adds no lines");
    found
}

/// True if `text`, a line without the space around it, begins a block of its own.
fn starts_block(text: &str) -> bool {
    assert!(!text.is_empty(), "a blank line begins nothing");
    let numbered = text.split_once(". ").is_some_and(|(number, _)| number.parse::<u32>().is_ok());
    // #[gamma::skip(collection.reverse_array, reason = "any mark will do, in any order")]
    numbered || is_heading(text) || ["- ", "* ", "|"].iter().any(|mark| text.starts_with(mark))
}

/// True if `text`, a line without the space around it, is a heading. A `#` without a space after
/// it is none but, say, an issue's number.
fn is_heading(text: &str) -> bool {
    // #[gamma::skip(logical.and_remove_left, reason = "without a # it starts with no space")]
    text.starts_with('#') && text.trim_start_matches('#').starts_with(' ')
}

#[cfg(test)]
mod tests {
    use super::{Line, Style, lines, paragraphs};
    use crate::app::testing::state;

    /// The style and text of each of `details`.
    fn plain(details: &[Line]) -> Vec<(Style, &str)> {
        details.iter().map(|line| (line.style, line.text.as_str())).collect()
    }

    // Goal: the details say who holds a claimed task and since when, and what a blocked one waits
    // for and can stack on, and leave out the parts that a task does not have. Method: the lines
    // of two tasks of the test board, which have no paths, tests or section, written out by hand.
    #[test]
    fn the_details_say_where_a_task_stands() {
        let shown = state();
        let alpha = &shown.board().plans()[0];
        let tip = format!("branch tip {}", "f".repeat(40));
        let held = lines(alpha, &alpha.tasks[1]);
        let expected = [
            (Style::Name, "a-held"),
            (Style::Title, "The task a-held"),
            (Style::State, "claimed 5 hours ago"),
            (Style::Text, "held by ada"),
            (Style::Text, "session s-1"),
            (Style::Text, "since 2026-12-22T10:00:00Z"),
            (Style::Text, tip.as_str()),
            (Style::Text, "in plan alpha"),
            (Style::Heading, "Depends on"),
            (Style::Text, "a-done"),
        ];
        assert_eq!(plain(&held), expected, "a claimed task");
        let waiting = lines(alpha, &alpha.tasks[2]);
        let facts = &plain(&waiting)[2..5];
        let wanted = [
            (Style::State, "blocked"),
            (Style::Text, "waits for a-held"),
            (Style::Text, "can stack on task/a-held"),
        ];
        assert_eq!(facts, wanted, "a blocked task");
    }

    // Goal: the lines of a paragraph or a list item are joined, and list items, headings, tables
    // and code keep their lines.
    #[test]
    fn a_paragraph_becomes_one_line() {
        let section = "One two\n#3 four.\n\n- first\n  goes on\n- second\n1. third\n\
                       #### Head\n\
                       Below\nit.\n| a | b |\n| c | d |\n```\nlet one;\n\n  let two;\n```\n\
                       Last\nline.";
        let expected = [
            "One two #3 four.",
            "- first goes on",
            "- second",
            "1. third",
            "#### Head",
            "Below it.",
            "| a | b |",
            "| c | d |",
            "```",
            "let one;",
            "  let two;",
            "```",
            "Last line.",
        ];
        assert_eq!(paragraphs(section), expected, "each block on its lines");
        assert!(paragraphs("").is_empty(), "no section, no lines");
    }

    // Goal: a done and a ready task say so in a word, and a part without text makes no line.
    // Method: two tasks of the test board, one of them without its title, written out by hand.
    #[test]
    fn a_done_or_ready_task_says_so_in_a_word() {
        let shown = state();
        let [alpha, beta] = shown.board().plans() else { panic!("the test board has two plans") };
        let mut untitled = alpha.tasks[0].clone();
        untitled.title.clear();
        let done = lines(alpha, &untitled);
        let expected =
            [(Style::Name, "a-done"), (Style::State, "done"), (Style::Text, "in plan alpha")];
        assert_eq!(plain(&done), expected, "a done task without a title");
        let ready = lines(beta, &beta.tasks[0]);
        let wanted = [
            (Style::Name, "b-ready"),
            (Style::Title, "The task b-ready"),
            (Style::State, "ready"),
            (Style::Text, "in plan beta"),
        ];
        assert_eq!(plain(&ready), wanted, "a ready task");
    }

    // Goal: a blank line ends a paragraph, a star begins a list item as a dash does, and the lines
    // of a code block stay apart, also where its fence names a language and no blank line is near.
    #[test]
    fn blank_lines_stars_and_fences_keep_lines_apart() {
        let section = "One\ntwo.\n\nThree.\n* first\n* second\n  goes on\n\
                       ```rust\nlet one;\nlet two;\n```\nLast.";
        let expected = [
            "One two.",
            "Three.",
            "* first",
            "* second goes on",
            "```rust",
            "let one;",
            "let two;",
            "```",
            "Last.",
        ];
        assert_eq!(paragraphs(section), expected, "each block on its lines");
    }
}
