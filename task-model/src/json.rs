//! A small JSON parser for the files that the tooling reads, such as `tasks.json` (ADR-0011).
//!
//! It is iterative, with an explicit stack bounded by `DEPTH_MAX`, because the no-recursion rule
//! (ADR-0006) covers the tooling too. Objects keep their keys in order and reject duplicate keys.
//! Numbers are kept as their source text; nothing here needs arithmetic on them.

use std::fmt::Write as _;
use std::str;

/// Deepest nesting of arrays and objects accepted.
const DEPTH_MAX: usize = 64;

/// A parsed JSON value.
///
/// Nesting depth capped by `DEPTH_MAX`: outside its tests, only the parser builds arrays and
/// objects, and it checks the cap before it opens one, so dropping a value recurses at most that
/// deep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// `null`.
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// A number, as written in the source.
    Number(String),
    /// A string, with escapes decoded.
    String(String),
    /// An array.
    Array(Vec<Value>),
    /// An object, with its keys in source order.
    Object(Vec<(String, Value)>),
}

impl Value {
    /// The text of a string, escapes decoded; `None` for any other kind of value.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        if let Self::String(text) = self { Some(text) } else { None }
    }

    /// The value of `true` or `false`; `None` for any other kind of value, `null` included.
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        if let Self::Bool(value) = self { Some(*value) } else { None }
    }

    /// The elements of an array, in source order; `None` for any other kind of value.
    #[must_use]
    pub fn as_array(&self) -> Option<&[Self]> {
        if let Self::Array(items) = self { Some(items) } else { None }
    }

    /// The members of an object, keys in source order; `None` for any other kind of value.
    #[must_use]
    pub fn as_object(&self) -> Option<&[(String, Self)]> {
        if let Self::Object(members) = self { Some(members) } else { None }
    }

    /// The value stored under `key`, if this is an object that has it.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Self> {
        let members = self.as_object()?;
        members.iter().find(|(name, _)| name == key).map(|(_, value)| value)
    }

    /// The JSON type name, for error messages.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Bool(_) => "a boolean",
            Self::Number(_) => "a number",
            Self::String(_) => "a string",
            Self::Array(_) => "an array",
            Self::Object(_) => "an object",
        }
    }
}

/// A syntax error, with the one-based line where it was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// One-based line number.
    pub line: u32,
    /// What is wrong, such as `expected a string key`, without the line.
    pub message: String,
}

/// Parses one JSON document.
///
/// # Errors
///
/// Returns the first syntax error, with its line.
pub fn parse(text: &str) -> Result<Value, Error> {
    let mut parser = Parser { bytes: text.as_bytes(), position: 0 };
    parser.document().map_err(|message| Error { line: parser.line(), message })
}

/// `text` as a JSON string literal, quotes included: for the request bodies that xtask sends,
/// and any JSON the tooling writes.
#[must_use]
pub fn quote(text: &str) -> String {
    let mut quoted = String::from('"');
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\r' => quoted.push_str("\\r"),
            '\t' => quoted.push_str("\\t"),
            control if control < ' ' => {
                let code = u32::from(control);
                write!(quoted, "\\u{code:04x}").expect("a String takes any text");
            }
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    assert!(quoted.len() >= text.len() + 2, "quoting only adds characters");
    quoted
}

/// An array or object whose elements are still being read.
enum Frame {
    /// An array and the elements read so far.
    Array(Vec<Value>),
    /// An object, its members read so far and the key whose value comes next.
    Object {
        /// The members read so far, in input order.
        members: Vec<(String, Value)>,
        /// The key whose value is being read, if any.
        key: Option<String>,
    },
}

/// What the parser expects next.
enum State {
    /// A value of any kind: the document, an array's next element, or what follows a key.
    Value,
    /// Just after `[`: an element or `]`.
    ArrayStart,
    /// Just after `{`: a key or `}`.
    ObjectStart,
    /// An object's next key and its colon, after `{` or `,`.
    Key,
    /// After a complete element: `,` or the closing bracket.
    AfterValue,
    /// A value has been completed and must be stored in its container.
    Complete(Value),
}

/// A JSON reader over the bytes of one document.
struct Parser<'a> {
    /// The whole document as UTF-8 bytes, which the parser reads in place.
    bytes: &'a [u8],
    /// The offset in `bytes` of the next byte to read.
    position: usize,
}

impl Parser<'_> {
    /// Parses the whole input as one JSON value, with a loop over an explicit stack.
    fn document(&mut self) -> Result<Value, String> {
        let mut stack: Vec<Frame> = Vec::new();
        let mut state = State::Value;
        // Each step reads a byte; or is the one step that follows a byte's read, as the first
        // step inside a container follows its bracket and a value's completion its last byte;
        // or fails, which ends the parse. So a document of n bytes ends within 2n steps and its
        // failing one: `[` takes three, its bracket's two and the one that finds no value. A
        // larger bound is never reached:
        // #[gamma::skip(literal.int_increment, expr.increment, reason = "a larger bound")]
        let steps_max = 2 * self.bytes.len() + 1;
        // #[gamma::skip(range.exclusive_to_inclusive, expr.increment, reason = "a larger bound")]
        let steps = 0..steps_max;
        for _ in steps {
            state = match state {
                State::Value => self.value_start(&mut stack)?,
                State::ArrayStart => self.close_or(&mut stack, b']', State::Value),
                State::ObjectStart => self.close_or(&mut stack, b'}', State::Key),
                State::Key => self.key(&mut stack)?,
                State::AfterValue => self.after_value(&mut stack)?,
                State::Complete(value) if stack.is_empty() => return self.end(value),
                State::Complete(value) => {
                    // #[gamma::skip(call_result.default, reason = "the call stays; it returns ()")]
                    store(&mut stack, value);
                    State::AfterValue
                }
            };
        }
        unreachable!("a document of n bytes ends within 2n + 1 steps")
    }

    /// Just after an opening bracket: the matching close, or else `otherwise`.
    fn close_or(&mut self, stack: &mut Vec<Frame>, closing: u8, otherwise: State) -> State {
        self.skip_whitespace();
        if self.eat(closing) { close(stack) } else { otherwise }
    }

    /// The top-level value is complete; only whitespace may follow.
    fn end(&mut self, value: Value) -> Result<Value, String> {
        self.skip_whitespace();
        if self.position != self.bytes.len() {
            return Err("unexpected text after the JSON value".to_owned());
        }
        Ok(value)
    }

    /// The start of a value: opens a container, or reads a scalar whole.
    fn value_start(&mut self, stack: &mut Vec<Frame>) -> Result<State, String> {
        self.skip_whitespace();
        let byte = self.peek().ok_or("unexpected end of input; expected a value")?;
        if byte == b'[' || byte == b'{' {
            if stack.len() >= DEPTH_MAX {
                return Err(format!("nesting deeper than {DEPTH_MAX}"));
            }
            self.position += 1;
            if byte == b'[' {
                stack.push(Frame::Array(Vec::new()));
                return Ok(State::ArrayStart);
            }
            stack.push(Frame::Object { members: Vec::new(), key: None });
            return Ok(State::ObjectStart);
        }
        let value = match byte {
            b'"' => Value::String(self.string()?),
            b't' => self.literal("true", Value::Bool(true))?,
            b'f' => self.literal("false", Value::Bool(false))?,
            b'n' => self.literal("null", Value::Null)?,
            b'-' | b'0'..=b'9' => Value::Number(self.number()?),
            _ => return Err(format!("unexpected character `{}`", char::from(byte))),
        };
        Ok(State::Complete(value))
    }

    /// Reads an object key and its colon, and rejects a key the object already has.
    fn key(&mut self, stack: &mut [Frame]) -> Result<State, String> {
        self.skip_whitespace();
        if self.peek() != Some(b'"') {
            return Err("expected a string key".to_owned());
        }
        let name = self.string()?;
        self.skip_whitespace();
        if !self.eat(b':') {
            return Err(format!("expected `:` after the key \"{name}\""));
        }
        let Some(Frame::Object { members, key }) = stack.last_mut() else {
            unreachable!("keys are only read inside objects");
        };
        if members.iter().any(|(existing, _)| *existing == name) {
            return Err(format!("duplicate key \"{name}\""));
        }
        assert!(key.is_none(), "a key is consumed before the next one is read");
        *key = Some(name);
        Ok(State::Value)
    }

    /// After an element: a `,` before the next one, or the bracket that closes the container.
    fn after_value(&mut self, stack: &mut Vec<Frame>) -> Result<State, String> {
        self.skip_whitespace();
        let in_array = matches!(stack.last(), Some(Frame::Array(_)));
        let closing = if in_array { b']' } else { b'}' };
        if self.eat(b',') {
            return Ok(if in_array { State::Value } else { State::Key });
        }
        if self.eat(closing) {
            return Ok(close(stack));
        }
        Err(format!("expected `,` or `{}`", char::from(closing)))
    }

    /// Reads a string literal from its opening quote and returns it with escapes decoded.
    fn string(&mut self) -> Result<String, String> {
        assert!(self.eat(b'"'), "strings start with a quote");
        let mut decoded = Vec::new();
        // Each read takes one byte or more, or meets the end of the input, after the opening
        // quote: at most as many reads as the input has bytes. A larger bound is never reached:
        // #[gamma::skip(range.exclusive_to_inclusive, expr.increment, reason = "a larger bound")]
        let reads = 0..self.bytes.len();
        for _ in reads {
            let byte = self.next().ok_or("unterminated string")?;
            match byte {
                b'"' => {
                    // The input is a `str`, and the closing quote is ASCII, so the bytes hold
                    // whole characters, of the input and of the escapes.
                    let text = String::from_utf8(decoded);
                    return Ok(text.expect("a string holds whole characters"));
                }
                b'\\' => decoded.extend_from_slice(self.escape()?.to_string().as_bytes()),
                0x00..=0x1F => return Err("control character in a string".to_owned()),
                _ => decoded.push(byte),
            }
        }
        unreachable!("a string ends, or meets the end of the input, within the input's length")
    }

    /// Decodes the escape sequence after a backslash in a string.
    fn escape(&mut self) -> Result<char, String> {
        let byte = self.next().ok_or("unterminated escape")?;
        let character = match byte {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => return self.unicode_escape(),
            _ => return Err(format!("invalid escape `\\{}`", char::from(byte))),
        };
        Ok(character)
    }

    /// Decodes a `\u` escape after its `u`, joining a surrogate pair into one character.
    fn unicode_escape(&mut self) -> Result<char, String> {
        let high = self.hex4()?;
        if !(0xD800..0xDC00).contains(&high) {
            return char::from_u32(high).ok_or_else(|| "invalid \\u escape".to_owned());
        }
        // A high surrogate must be followed by `\u` and a low surrogate.
        if !(self.eat(b'\\') && self.eat(b'u')) {
            return Err("unpaired surrogate in \\u escape".to_owned());
        }
        let low = self.hex4()?;
        if !(0xDC00..0xE000).contains(&low) {
            return Err("unpaired surrogate in \\u escape".to_owned());
        }
        let code = 0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00);
        Ok(char::from_u32(code).expect("a surrogate pair codes a character above U+FFFF"))
    }

    /// Reads the four hex digits of a `\u` escape as a number.
    fn hex4(&mut self) -> Result<u32, String> {
        let digits = self.bytes.get(self.position..self.position + 4).ok_or("short \\u escape")?;
        // `from_str_radix` takes a leading `+`, which JSON does not.
        if !digits.iter().all(u8::is_ascii_hexdigit) {
            return Err("invalid \\u escape".to_owned());
        }
        let text = str::from_utf8(digits).expect("hex digits are ASCII");
        let value = u32::from_str_radix(text, 16).expect("four hex digits are a number");
        self.position += 4;
        Ok(value)
    }

    /// Reads a number and returns its text unchanged, after checking it against the JSON grammar.
    fn number(&mut self) -> Result<String, String> {
        let start = self.position;
        let _negative = self.eat(b'-');
        if self.eat(b'0') {
            // A leading zero stands alone.
        } else if !self.digits() {
            return Err("invalid number".to_owned());
        } else {
            // The integer part was one or more digits, not starting with zero.
        }
        if self.eat(b'.') && !self.digits() {
            return Err("invalid number: no digits after `.`".to_owned());
        }
        if self.eat(b'e') || self.eat(b'E') {
            let _sign = self.eat(b'+') || self.eat(b'-');
            if !self.digits() {
                return Err("invalid number: no digits in the exponent".to_owned());
            }
        }
        let text = self.bytes.get(start..self.position).expect("the number lies within the input");
        assert!(!text.is_empty(), "a number has at least one character");
        Ok(String::from_utf8_lossy(text).into_owned())
    }

    /// Consumes a run of ASCII digits, and says whether there was one.
    fn digits(&mut self) -> bool {
        let count = self.rest().iter().take_while(|byte| byte.is_ascii_digit()).count();
        self.position += count;
        count > 0
    }

    /// The bytes from the position on.
    fn rest(&self) -> &[u8] {
        self.bytes.get(self.position..).expect("the position lies within the input")
    }

    /// Consumes the literal `word` (`true`, `false` or `null`) and returns `value` for it.
    fn literal(&mut self, word: &str, value: Value) -> Result<Value, String> {
        let end = self.position + word.len();
        if self.bytes.get(self.position..end) != Some(word.as_bytes()) {
            return Err(format!("invalid literal; expected `{word}`"));
        }
        self.position = end;
        Ok(value)
    }

    /// Consumes the JSON whitespace (space, tab, newline, carriage return) at the position.
    fn skip_whitespace(&mut self) {
        let blank = |byte: &&u8| matches!(byte, b' ' | b'\t' | b'\n' | b'\r');
        self.position += self.rest().iter().take_while(blank).count();
    }

    /// Consumes the next byte if it is `expected`, and says whether it did.
    fn eat(&mut self, expected: u8) -> bool {
        let found = self.peek() == Some(expected);
        if found {
            self.position += 1;
        }
        found
    }

    /// The next byte without consuming it, or `None` at the end of the input.
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.position).copied()
    }

    /// Consumes and returns the next byte, or `None` at the end of the input.
    fn next(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.position += 1;
        Some(byte)
    }

    /// The 1-based line of the current position, for error messages.
    fn line(&self) -> u32 {
        let consumed = self.bytes.get(..self.position).unwrap_or(self.bytes);
        line_number(consumed.split(|&byte| byte == b'\n').count())
    }
}

/// The line number of the `lines`th line, capped at `u32::MAX` for a document with more.
fn line_number(lines: usize) -> u32 {
    u32::try_from(lines).unwrap_or(u32::MAX)
}

/// Pops the innermost container, which has just been closed.
fn close(stack: &mut Vec<Frame>) -> State {
    let value = match stack.pop() {
        Some(Frame::Array(items)) => Value::Array(items),
        Some(Frame::Object { members, key }) => {
            // A key is followed by a value, which is stored before the next `,` or `}`.
            assert!(key.is_none(), "an object closes only after its last key's value");
            Value::Object(members)
        }
        None => unreachable!("close is only called inside a container"),
    };
    State::Complete(value)
}

/// Stores a completed value in the innermost container.
fn store(stack: &mut [Frame], value: Value) {
    match stack.last_mut() {
        Some(Frame::Array(items)) => items.push(value),
        Some(Frame::Object { members, key }) => {
            // Inside an object, a value is read only after its key.
            let name = key.take().expect("an object member's key comes before its value");
            members.push((name, value));
        }
        None => unreachable!("store is only called inside a container"),
    }
}

#[cfg(test)]
mod tests {
    use super::{Value, line_number, parse, quote};

    fn string(text: &str) -> Value {
        Value::String(text.to_owned())
    }

    // Goal: a quoted string parses back to itself, and each escape is the short form where JSON
    // has one. Method: every character class that needs an escape, plus text that does not.
    #[test]
    fn quoted_strings_parse_back() {
        assert_eq!(quote("plain é"), "\"plain é\"");
        assert_eq!(quote("a\"b\\c\nd\re\tf"), r#""a\"b\\c\nd\re\tf""#);
        assert_eq!(quote("\u{0}\u{1f}"), r#""\u0000\u001f""#);
        for text in ["", "# Title\n\n- Found in: #5\n", "\u{7f} \u{1F600} \u{1b}[0m", "\\\"\\"] {
            assert_eq!(parse(&quote(text)), Ok(string(text)), "{text:?}");
        }
    }

    // Goal: a control character from 0x10 up escapes with its high digit, `1`, and an empty
    // container may hold whitespace before its close.
    #[test]
    fn high_controls_escape_and_empty_containers_hold_whitespace() {
        assert_eq!(quote("\u{10}\u{1f}"), r#""\u0010\u001f""#);
        assert_eq!(parse("[ ]"), Ok(Value::Array(Vec::new())), "an array with a space");
        assert_eq!(parse("{ }"), Ok(Value::Object(Vec::new())), "an object with a space");
        assert_eq!(parse("[\n]"), Ok(Value::Array(Vec::new())), "an array with a newline");
        let spaced = Value::Object(vec![("a".to_owned(), Value::Array(vec![Value::Null]))]);
        assert_eq!(parse("{\"a\" : [null ] }"), Ok(spaced), "space before `:` and `]`");
    }

    // Goal: the step bound fits the most steps a document takes: two a byte, as `0` and
    // `[[0]]` take, and one more for a document that fails, as `[` and the empty one do.
    #[test]
    fn the_step_bound_is_tight() {
        assert_eq!(parse("0"), Ok(Value::Number("0".to_owned())), "two steps for one byte");
        let nested = Value::Array(vec![Value::Array(vec![Value::Number("0".to_owned())])]);
        assert_eq!(parse("[[0]]"), Ok(nested), "ten steps for five bytes");
        let empty = parse("").expect_err("the empty document fails");
        assert!(empty.message.contains("unexpected end"), "in its first step: {empty:?}");
        let open = parse("[").expect_err("an open array fails");
        assert!(open.message.contains("unexpected end"), "in its third step: {open:?}");
    }

    // Goal: an error's line number is capped at `u32::MAX`, so a document with more lines than
    // a `u32` counts is reported, not a panic.
    #[test]
    fn line_numbers_cap_at_the_largest_u32() {
        assert_eq!(line_number(3), 3, "a line a `u32` counts");
        assert_eq!(line_number(usize::MAX), u32::MAX, "more lines than a `u32` counts");
    }

    // Goal: the errors that `invalid_documents_fail` leaves out are reported with their
    // message, and an error just before a newline is on its own line.
    #[test]
    fn more_invalid_documents_fail() {
        let cases = [
            ("fals", "expected `false`"),
            ("nul", "expected `null`"),
            ("{\"a", "unterminated string"),
            ("\"\\", "unterminated escape"),
            ("\"\\udc00\"", "invalid \\u escape"),
            ("\"\\ud800\\udbff\"", "unpaired surrogate"),
            ("\"\\ud800\\ue000\"", "unpaired surrogate"),
            ("\"\\ud83d\\u12\"", "short \\u escape"),
            ("\"\\u123é\"", "invalid \\u escape"),
            ("\"\\u+041\"", "invalid \\u escape"),
        ];
        for (text, expected) in cases {
            let error = parse(text).expect_err("invalid JSON fails");
            assert!(error.message.contains(expected), "{text:?}: {}", error.message);
        }
        assert_eq!(parse("-\n").expect_err("no digits").line, 1, "the line of the `-`");
    }

    // Goal: the surrogate ranges hold at their bounds: the characters just below and above
    // them, and the lowest and highest pairs.
    #[test]
    fn surrogate_bounds_decode() {
        let text = r#""\ud7ff\ud800\udc00\udbff\udfff\ue000""#;
        assert_eq!(parse(text), Ok(string("\u{d7ff}\u{10000}\u{10ffff}\u{e000}")));
    }

    // Goal: every JSON construct parses to the expected value, nested containers included.
    #[test]
    fn documents_parse() {
        let text = r#" {"a": [1, -2.5e3, true, false, null], "b": {"c": "d"}, "e": [], "f": {}} "#;
        let value = parse(text).expect("valid JSON parses");
        let expected = Value::Object(vec![
            (
                "a".to_owned(),
                Value::Array(vec![
                    Value::Number("1".to_owned()),
                    Value::Number("-2.5e3".to_owned()),
                    Value::Bool(true),
                    Value::Bool(false),
                    Value::Null,
                ]),
            ),
            ("b".to_owned(), Value::Object(vec![("c".to_owned(), string("d"))])),
            ("e".to_owned(), Value::Array(Vec::new())),
            ("f".to_owned(), Value::Object(Vec::new())),
        ]);
        assert_eq!(value, expected);
        assert_eq!(parse("0").expect("a bare number parses"), Value::Number("0".to_owned()));
        assert_eq!(parse("1E5").expect("capital exponent"), Value::Number("1E5".to_owned()));
        assert_eq!(parse("1e-5").expect("negative exponent"), Value::Number("1e-5".to_owned()));
        assert_eq!(parse("1e+5").expect("positive exponent"), Value::Number("1e+5".to_owned()));
        assert_eq!(parse("[[[]]]").expect("nested arrays parse").kind(), "an array");
    }

    // Goal: string escapes decode, including a surrogate pair.
    #[test]
    fn escapes_decode() {
        let value = parse(r#""a\"b\\c\/d\n\t\u00e9\ud83d\ude00\b\f\r""#).expect("escapes parse");
        assert_eq!(value, string("a\"b\\c/d\n\té\u{1F600}\u{8}\u{c}\r"));
    }

    // Goal: invalid documents fail with a message and the line of the error.
    #[test]
    fn invalid_documents_fail() {
        let cases = [
            ("", "unexpected end"),
            ("[1,]", "unexpected character"),
            ("{\"a\" 1}", "expected `:`"),
            ("{\"a\": 1, \"a\": 2}", "duplicate key"),
            ("[1 2]", "expected `,` or `]`"),
            ("{\"a\": 1 \"b\"}", "expected `,` or `}`"),
            ("{1: 2}", "expected a string key"),
            ("\"abc", "unterminated string"),
            ("\"a\u{1}\"", "control character"),
            ("\"\\x\"", "invalid escape"),
            ("\"\\ud83d\"", "unpaired surrogate"),
            ("\"\\ud83d\\u0041\"", "unpaired surrogate"),
            ("\"\\u12\"", "short \\u escape"),
            ("\"\\u12zz\"", "invalid \\u escape"),
            ("\"\\ud83d\\u12zz\"", "invalid \\u escape"),
            ("01", "unexpected text"),
            ("-", "invalid number"),
            ("1.", "no digits after"),
            ("1e+", "no digits in the exponent"),
            ("tru", "expected `true`"),
            ("[] []", "unexpected text"),
        ];
        for (text, expected) in cases {
            let error = parse(text).expect_err("invalid JSON fails");
            assert!(error.message.contains(expected), "{text:?}: {}", error.message);
        }
        assert_eq!(parse("[\n1,\n,]").expect_err("error on line 3").line, 3);
        let deep = format!("{}{}", "[".repeat(65), "]".repeat(65));
        assert!(parse(&deep).expect_err("too deep").message.contains("nesting"), "depth bound");
        assert!(parse(&"[".repeat(64)).is_err(), "unterminated nesting fails");
        let deepest = format!("{}{}", "[".repeat(64), "]".repeat(64));
        assert!(
            parse(&deepest).is_ok(),
            "the deepest allowed nesting parses within the step bound"
        );
    }

    // Goal: the accessors return the content only for the matching type.
    #[test]
    fn accessors_match_types() {
        let value = parse(r#"{"s": "x", "b": true, "a": [1], "o": {}}"#).expect("valid JSON");
        assert_eq!(value.get("s").and_then(Value::as_str), Some("x"));
        assert_eq!(value.get("b").and_then(Value::as_bool), Some(true));
        assert_eq!(value.get("a").and_then(Value::as_array).map(<[Value]>::len), Some(1));
        assert_eq!(value.get("o").and_then(Value::as_object).map(<[_]>::len), Some(0));
        assert_eq!(value.get("s").and_then(Value::as_bool), None);
        assert_eq!(value.get("b").and_then(Value::as_str), None);
        assert_eq!(value.get("s").and_then(Value::as_array), None);
        assert_eq!(value.get("s").and_then(Value::as_object), None);
        assert_eq!(value.get("missing"), None);
        assert_eq!(string("x").get("s"), None);
        let kinds: Vec<&str> = ["null", "true", "1", "\"x\"", "[]", "{}"]
            .iter()
            .map(|text| parse(text).unwrap().kind())
            .collect();
        assert_eq!(kinds, ["null", "a boolean", "a number", "a string", "an array", "an object"]);
    }
}
