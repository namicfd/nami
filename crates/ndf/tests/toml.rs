//! The public API of `ndf::toml`, nami's subset of TOML: the exact value or refusal of a text,
//! the tables that keys define, and how a message or a file writes a user's text.

use core::fmt::{self, Write as _};

use ndf::toml::{
    Error, ErrorKind, LINES_MAX, Source, Table, Value, bare_key_holds, echo, name_split, parse,
    parse_value, table_relative, text_holds,
};

/// The fix of a line with more than a header or a `key = value` on it.
const FIX_LEFT_OVER: &str = "write one `key = value` per line, and start a comment with `#`";

/// The fix of a table that both a header and keys define.
const FIX_TABLE_TWICE: &str = "write a table's keys below one header or as dotted keys, not both";

/// The fix of a name that is both a value and a table.
const FIX_VALUE_OR_TABLE: &str =
    "rename or remove one of the two, since a name is either a value or a table";

/// The fix of a text that is no value of the subset.
const FIX_VALUE: &str = "write a string in quotes, a decimal integer, a float with a decimal \
                         point or an exponent, `true` or `false`; underscores, other bases and \
                         dates are not in nami's subset";

/// The fix of a control character in a string.
const FIX_CONTROL: &str = "remove it, or write a line break as `\\n` in double quotes";

/// The fix of a multi-line string.
const FIX_MULTI_LINE: &str = "write the string on one line, with `\\n` for a line break";

/// The fix of an array or an inline table.
const FIX_ARRAY: &str = "give each value its own key";

/// The fix of an integer beyond `i64`.
const FIX_INTEGER: &str = "write an integer from -9223372036854775808 to 9223372036854775807";

/// The error of a text of the file `run.toml`, which `parse` must refuse.
fn refused(text: &str) -> Error {
    parse(Source { file: "run.toml", text }).expect_err("the text is refused")
}

/// Asserts that `parse_value` refuses `text`, as a syntax error without a line, with exactly
/// `problem` and `fix`.
#[track_caller]
fn assert_value_refused(text: &str, problem: &str, fix: &str) {
    let error = parse_value(text).expect_err("the value is refused");
    assert_eq!(error.kind, ErrorKind::Syntax, "{text}");
    assert_eq!(error.line, None, "{text}: a value read alone has no line");
    assert_eq!(&*error.problem, problem, "{text}");
    assert_eq!(error.fix, fix, "{text}");
}

/// A writer that fails one write and accepts every other one, before and after it.
struct FailingWriter {
    /// The writes made so far.
    writes: u32,
    /// The number of the write that fails, counted from zero.
    failing: u32,
}

impl fmt::Write for FailingWriter {
    /// Counts the write, and fails if it is the failing one.
    fn write_str(&mut self, _text: &str) -> fmt::Result {
        let fails = self.writes == self.failing;
        self.writes += 1;
        if fails { Err(fmt::Error) } else { Ok(()) }
    }
}

// Goal: a line outside the subset is refused with its line, what is wrong and how to fix it.
// Method: each bad line as the second of a text.
#[test]
fn a_bad_line_is_refused_with_its_problem_and_fix() {
    let fix_key = "write bare keys of `A-Z`, `a-z`, `0-9`, `_` and `-`, joined by dots, without \
                   quotes";
    let fix_line = "write `key = value`, a `[table]` header, a `#` comment or a blank line";
    let cases = [
        ("[time", "the table header has no `]`", "close the header with `]`, as in `[time]`"),
        ("[time] end", "`end` is left over at the end of the line", FIX_LEFT_OVER),
        ("[ti me]", "`ti me` is not a key nami reads", fix_key),
        ("a..b = 1", "`a..b` is not a key nami reads", fix_key),
        ("name", "`name` is not a line nami reads", fix_line),
        ("end = 1 2", "`2` is left over at the end of the line", FIX_LEFT_OVER),
        (
            "[[blocks]]",
            "arrays of tables, `[[name]]`, are not in nami's subset of TOML",
            "write one `[table]` per table",
        ),
        ("end = abc", "`abc` is not a value nami reads", FIX_VALUE),
    ];
    for (line_text, problem, fix) in cases {
        let error = refused(&format!("first = 1\n{line_text}\n"));
        assert_eq!(error.kind, ErrorKind::Syntax, "{line_text}");
        assert_eq!(error.line, Some(2), "{line_text}");
        assert_eq!(&*error.problem, problem, "{line_text}");
        assert_eq!(error.fix, fix, "{line_text}");
    }
}

// Goal: a key or a table that a text defines twice is refused at its second line, and the
// problem names the first. Method: two headers, dotted keys before the header, two keys, and
// dotted keys after the header, whose text also has a table's header after its inner table's,
// which TOML allows.
#[test]
fn a_second_definition_is_refused_at_its_line() {
    let cases = [
        (
            "[time]\nend = 1\n[time]\n",
            3,
            "table `[time]` appears twice, also on line 1",
            "write each table once, with all its keys below its header",
        ),
        (
            "time.end = 1\n[time]\n",
            2,
            "table `[time]` is already defined by `time.end` at run.toml:1",
            FIX_TABLE_TWICE,
        ),
        (
            "end = 1\n\nend = 2\n",
            3,
            "`end` is set twice, also at run.toml:1",
            "remove one of the two",
        ),
        (
            "[time.step]\nfirst = 1\n[time]\nstep.last = 2\n",
            4,
            "`time.step.last` redefines a table that the header `[time.step]` on line 1 already \
             created",
            FIX_TABLE_TWICE,
        ),
    ];
    for (text, line, problem, fix) in cases {
        let error = refused(text);
        assert_eq!(error.kind, ErrorKind::Duplicate, "{text}");
        assert_eq!(error.line, Some(line), "{text}");
        assert_eq!(&*error.problem, problem, "{text}");
        assert_eq!(error.fix, fix, "{text}");
    }
}

// Goal: a name that has a value and is a table too is refused at the line that makes it both,
// in either order. Method: dotted keys, outside any table with another key between, and below a
// header; then a value and a header of its name or below it, in both orders.
#[test]
fn a_name_is_a_value_or_a_table() {
    let cases = [
        (
            "time = 1\nmesh = 2\ntime.step = 3\n",
            3,
            "`time.step` lies below `time`, which has a value at run.toml:1",
            FIX_VALUE_OR_TABLE,
        ),
        (
            "time.step.end = 1\nmesh = 2\ntime = 3\n",
            3,
            "`time` is already a table, defined by `time.step.end` at run.toml:1",
            FIX_VALUE_OR_TABLE,
        ),
        (
            "[output]\ntime = 1.25e-1\ntime.step = 1\n",
            3,
            "`output.time.step` lies below `output.time`, which has a value at run.toml:2",
            FIX_VALUE_OR_TABLE,
        ),
        (
            "[output]\ntime.step = 1\ntime = 1.25e-1\n",
            3,
            "`output.time` is already a table, defined by `output.time.step` at run.toml:2",
            FIX_VALUE_OR_TABLE,
        ),
        (
            "time = 1\n[time]\n",
            2,
            "table `[time]` is already defined by `time` at run.toml:1",
            FIX_TABLE_TWICE,
        ),
        (
            "[output]\ntime = 1\n[output.time.step]\n",
            3,
            "table `[output.time.step]` is already defined by `output.time` at run.toml:2",
            FIX_TABLE_TWICE,
        ),
        (
            "[output.time]\n[output]\ntime = 1\n",
            3,
            "`output.time` redefines a table that the header `[output.time]` on line 1 already \
             created",
            FIX_TABLE_TWICE,
        ),
        (
            "[output.time.step]\n[output]\ntime = 1\n",
            3,
            "`output.time` redefines a table that the header `[output.time.step]` on line 1 \
             already created",
            FIX_TABLE_TWICE,
        ),
    ];
    for (text, line, problem, fix) in cases {
        let error = refused(text);
        assert_eq!(error.kind, ErrorKind::Duplicate, "{text}");
        assert_eq!(error.line, Some(line), "{text}");
        assert_eq!(&*error.problem, problem, "{text}");
        assert_eq!(error.fix, fix, "{text}");
    }
}

// Goal: keys of one table, and names that only start alike, are neither a value and a table nor
// written twice. Method: names that share a segment or its first letters, in both orders.
#[test]
fn names_that_start_alike_are_not_a_value_and_a_table() {
    let text = "time = 1\ntimer.end = 2\ntime-step = 3\nmesh.x = 4\nmesh.xy.z = 5\nmes = 6\n";
    let document = parse(Source { file: "run.toml", text }).expect("no name is written twice");
    assert_eq!(document.entries.len(), 6, "every key is read");
}

// Goal: a text may hold as many lines as the limit, and one more is refused with its fix.
#[test]
fn a_text_holds_at_most_the_limit_of_lines() {
    let limit = usize::try_from(LINES_MAX).expect("the limit fits");
    let longest = "#\n".repeat(limit);
    let document = parse(Source { file: "run.toml", text: &longest }).expect("the limit is read");
    assert!(document.entries.is_empty(), "comments set no key");
    let error = refused(&"#\n".repeat(limit + 1));
    assert_eq!(error.fix, "shorten it: a configuration lists parameters, not data");
}

// Goal: a string, an array or a table outside the subset is refused with its problem and fix.
// Method: strings left open, an unknown escape, control characters in both string forms, and
// multi-line strings before a comment, so that the text does not end in their quotes.
#[test]
fn a_bad_string_or_array_is_refused_with_its_problem_and_fix() {
    let open_basic = "close the string with `\"` on the same line";
    let open_literal = "close the string with `'` on the same line";
    let escapes = "write `\\\\`, `\\\"`, `\\n` or `\\t`, or the character itself";
    let multi_line = "multi-line strings are not in nami's subset of TOML";
    let array = "arrays and inline tables are not in nami's subset of TOML";
    let bell = "a string holds the control character `\\u{7}`";
    assert_value_refused("\"open", "a string has no closing `\"`", open_basic);
    assert_value_refused("'open", "a string has no closing `'`", open_literal);
    assert_value_refused("\"a\\qb\"", "the escape `\\q` is not in nami's subset", escapes);
    assert_value_refused("\"a\u{7}\"", bell, FIX_CONTROL);
    assert_value_refused("'a\u{7}'", bell, FIX_CONTROL);
    assert_value_refused("\"\"\"two\"\"\" # A comment.", multi_line, FIX_MULTI_LINE);
    assert_value_refused("'''two''' # A comment.", multi_line, FIX_MULTI_LINE);
    assert_value_refused("[1.0]", array, FIX_ARRAY);
    assert_value_refused("{ x = 1 }", array, FIX_ARRAY);
}

// Goal: a token that is no number of the subset, or beyond the range of its type, is refused with
// its problem and fix. Method: tokens that break the number grammars, each in its way, the
// integers next to the edges of `i64`, floats beyond the largest and below the smallest `f64`,
// and `nan` with each sign.
#[test]
fn a_bad_number_is_refused_with_its_problem_and_fix() {
    let tokens = [
        "",
        "+",
        "abc",
        "012",
        "1_000",
        "0x10",
        "1979-05-27",
        ".5",
        "01.5",
        "1.",
        "1.x",
        "1.5e",
        "1e+",
        "1.5e2.5",
    ];
    for token in tokens {
        assert_value_refused(token, &format!("`{token}` is not a value nami reads"), FIX_VALUE);
    }
    for token in ["9223372036854775808", "-9223372036854775809"] {
        let problem = format!("`{token}` does not fit in a 64-bit integer");
        assert_value_refused(token, &problem, FIX_INTEGER);
    }
    for token in ["1e309", "-1e309"] {
        let problem = format!("`{token}` is beyond the range of a 64-bit float");
        let fix = "write a float of magnitude at most 1.7976931348623157e308";
        assert_value_refused(token, &problem, fix);
    }
    for token in ["1e-400", "-1E-400"] {
        let problem =
            format!("`{token}` is below the smallest 64-bit float and would read as zero");
        let fix = "write a float of magnitude at least 5e-324, or write zero as `0.0`";
        assert_value_refused(token, &problem, fix);
    }
    for token in ["nan", "+nan", "-nan"] {
        let fix = "write a number: NaN is always a bug (ADR-0005)";
        assert_value_refused(token, "`nan` is not allowed", fix);
    }
}

// Goal: a value ends where its token or its closing quote does, and the text after it comes back
// as written. Method: a value before each character that ends a token, strings with a raw tab,
// which TOML allows, and a zero whose exponent holds a digit that is not zero.
#[test]
fn a_value_comes_back_with_the_text_after_it() {
    let cases = [
        ("1 2", Value::Integer(1), " 2"),
        ("1\t2", Value::Integer(1), "\t2"),
        ("1#2", Value::Integer(1), "#2"),
        (" \t-7", Value::Integer(-7), ""),
        ("2.5E1", Value::Float(25.0), ""),
        ("0.0E5", Value::Float(0.0), ""),
        ("+inf", Value::Float(f64::INFINITY), ""),
        ("\"a\tb\"rest", Value::Text("a\tb".into()), "rest"),
        ("'a\tb' # c", Value::Text("a\tb".into()), " # c"),
    ];
    for (text, value, rest) in cases {
        assert_eq!(parse_value(text), Ok((value, rest)), "{text}");
    }
}

// Goal: values of two types are never equal, and each names its type with an article.
#[test]
fn values_of_two_types_differ() {
    let values = [
        (Value::Text("1".into()), "a string"),
        (Value::Integer(1), "an integer"),
        (Value::Float(1.0), "a float"),
        (Value::Boolean(true), "a boolean"),
    ];
    for (value, description) in &values {
        assert_eq!(value.description(), *description);
        let equal = values.iter().filter(|(other, _)| other == value).count();
        assert_eq!(equal, 1, "{value} equals only itself");
    }
}

// Goal: a string's display passes on the error of the writer at each of its writes: the opening
// quote, each character and the closing quote. Method: fail one write at a time and accept the
// later ones, so that a dropped error would show as a success.
#[test]
fn a_string_display_reports_a_failed_write() {
    let value = Value::Text("a".into());
    for failing in 0..3 {
        let result = write!(FailingWriter { writes: 0, failing }, "{value}");
        assert_eq!(result, Err(fmt::Error), "the display passes on the error of write {failing}");
    }
    let mut accepting = FailingWriter { writes: 0, failing: 3 };
    assert_eq!(write!(accepting, "{value}"), Ok(()), "no write fails");
    assert_eq!(accepting.writes, 3, "the display makes three writes");
}

// Goal: a NaN that a program puts in a value is never written (ADR-0005).
#[test]
#[should_panic(expected = "the parser refuses NaN (ADR-0005)")]
fn the_display_of_nan_is_a_programmer_error() {
    let written = Value::Float(f64::NAN).to_string();
    assert!(written.is_empty(), "the assertion comes first: {written}");
}

// Goal: a message quotes a user's text on one line, with each control and format character
// escaped and everything else as written. Method: a text with neither, one with each kind
// alone, and one with both.
#[test]
fn an_echo_escapes_control_and_format_characters_only() {
    let cases = [
        ("a \"quoted\" \\ é", "a \"quoted\" \\ é"),
        ("two\nlines\u{7}", "two\\nlines\\u{7}"),
        ("right\u{202e}left", "right\\u{202e}left"),
        ("\u{200b}\t\u{feff}", "\\u{200b}\\t\\u{feff}"),
    ];
    for (text, echoed) in cases {
        assert_eq!(echo(text), echoed);
    }
}

// Goal: of the control characters, a string value holds only tab and line break.
#[test]
fn a_string_value_holds_tab_and_line_break_only() {
    assert!(text_holds("a\tb\nc"), "the parser reads both as escapes");
    for text in ["a\u{7}", "\r", "\u{85}"] {
        assert!(!text_holds(text), "{text:?} holds another control character");
    }
}

// Goal: a key before a table's header defines the table if it is that table, holds it, or creates
// it with its dots, and not if its own header did. Method: each case, with a key outside any
// table and one below a header.
#[test]
fn a_key_defines_the_tables_of_its_name_and_dots() {
    let cases = [
        ("time", "time", "", true),
        ("time.step", "time", "", true),
        ("time", "time.end", "", true),
        ("time.step", "time.step", "time", true),
        ("time.step.end", "time.step", "time", true),
        ("time.step", "time.step.end", "time", true),
        ("time", "timer.end", "", false),
        ("time", "mesh", "", false),
        ("time", "time.end", "time", false),
        ("time", "time.step.end", "time.step", false),
    ];
    for (table, name, outer, defined) in cases {
        let found = Table(table).defined_by(name, Table(outer));
        assert_eq!(found, defined, "`{name}` below `[{outer}]`, then `[{table}]`");
    }
}

// Goal: a key after a table's header reopens the table if it is that table or holds it, or if its
// dots create either, and not if its own header did.
#[test]
fn a_key_reopens_the_tables_of_its_name_and_dots() {
    let cases = [
        ("time", "time", "", true),
        ("time.step", "time", "", true),
        ("time", "time.end", "", true),
        ("time.step", "time.end", "", true),
        ("time.step", "time.step.end", "time", true),
        ("time", "mesh", "", false),
        ("time", "mesh.cells", "", false),
        ("time", "time.end", "time", false),
    ];
    for (table, name, outer, reopened) in cases {
        let found = Table(table).reopened_by(name, Table(outer));
        assert_eq!(found, reopened, "`[{table}]`, then `{name}` below `[{outer}]`");
    }
}

// Goal: a key given with the header of a table that does not hold it is a programmer error.
#[test]
#[should_panic(expected = "the dots create tables inside the header's")]
fn a_defining_key_lies_in_its_header() {
    let defined = Table("time.step").defined_by("time.step.end", Table("mesh"));
    assert!(!defined, "the assertion comes first");
}

// Goal: a later key given with the header of a table that does not hold it is a programmer
// error too.
#[test]
#[should_panic(expected = "a key lies in the table of its header")]
fn a_reopening_key_lies_in_its_header() {
    let reopened = Table("time").reopened_by("time.end", Table("mesh"));
    assert!(!reopened, "the assertion comes first");
}

// Goal: a dotted name splits at its last dot, and is relative to the table of its header.
#[test]
fn a_name_splits_into_its_table_and_key() {
    assert_eq!(name_split("time.step.end"), ("time.step", "end"));
    assert_eq!(name_split("end"), ("", "end"));
    assert_eq!(table_relative(Table("time"), "time.step.end"), "step.end");
    assert_eq!(table_relative(Table(""), "step.end"), "step.end");
}

// Goal: a bare key is one or more of the characters that TOML allows in one.
#[test]
fn a_bare_key_is_not_empty() {
    assert!(bare_key_holds("aZ0_-"), "each kind of character");
    for segment in ["", "a b", "a.b", "é"] {
        assert!(!bare_key_holds(segment), "`{segment}` is no bare key");
    }
}
