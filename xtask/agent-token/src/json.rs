//! The little JSON that `agent-token` reads and writes: the permissions it is given, and
//! GitHub's answers.
//!
//! [`parse`] checks a whole JSON text and returns it without insignificant whitespace, and, for
//! an object, its members. It keeps the text of every value as written, so the permissions go to
//! GitHub as given. It is iterative, with an explicit stack bounded by `DEPTH_MAX`, because the
//! no-recursion rule (ADR-0006) covers the tooling too. It is not xtask's `json` module: this
//! crate depends on nothing in xtask, so that a broken edit of xtask never locks the agents out
//! of GitHub (ADR-20261206-1451).
//!
//! It is public for the crate's tests, which read `.claude/settings.json` with it.

use std::mem;

/// Deepest nesting of arrays and objects accepted.
const DEPTH_MAX: usize = 64;

/// A JSON text that [`parse`] accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    /// The text without the whitespace between its tokens.
    pub compact: String,
    /// The members of an object, each its key decoded and its value's compact text; `None` for
    /// any other kind of value.
    pub members: Option<Vec<(String, String)>>,
}

impl Document {
    /// The compact text of the value stored under `key`, if this is an object that has it.
    #[must_use]
    pub fn member(&self, key: &str) -> Option<&str> {
        let members = self.members.as_ref()?;
        let found = members.iter().find(|(name, _)| name == key).map(|(_, value)| value.as_str());
        assert!(found.is_none_or(|value| !value.is_empty()), "a member has a value");
        found
    }

    /// The decoded text of the string stored under `key`; `None` if there is none, or the value
    /// is not a string.
    #[must_use]
    pub fn string(&self, key: &str) -> Option<String> {
        let value = self.member(key)?;
        // A compact value that ends with a quote is a string too, so either end tells:
        // #[gamma::skip(string.starts_with_to_ends_with, reason = "either end tells a string")]
        let text = value.starts_with('"').then(|| decode(value));
        assert!(text.is_none() || value.ends_with('"'), "a string value is quoted");
        text
    }
}

/// One token of a JSON text, borrowing the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token<'text> {
    /// `{` or `[`.
    Open(char),
    /// `}` or `]`.
    Close(char),
    /// `:`.
    Colon,
    /// `,`.
    Comma,
    /// A string literal, quotes included, escapes not decoded.
    String(&'text str),
    /// A number, `true`, `false` or `null`.
    Scalar(&'text str),
}

/// What the parser accepts next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    /// A value.
    Value,
    /// A value or `]`, after `[`.
    ValueOrClose,
    /// A key, after `,` in an object.
    Key,
    /// A key or `}`, after `{`.
    KeyOrClose,
    /// `:` after a key.
    Colon,
    /// `,` or the end of the array or object, after a value in one.
    CommaOrClose,
    /// Nothing: the document is complete.
    End,
}

/// The parser's state: the open arrays and objects, and the members of a top-level object.
#[derive(Debug, Default)]
struct Parser {
    /// The compact text so far.
    compact: String,
    /// The open arrays and objects, innermost last, as their opening characters.
    stack: Vec<char>,
    /// Whether the document is an object.
    is_object: bool,
    /// The members of a top-level object so far.
    members: Vec<(String, String)>,
    /// The decoded key of the top-level member whose value is being read.
    key: String,
    /// Where in `compact` the value of that member starts.
    start: usize,
}

/// Checks the JSON text `text` and returns it compacted, with its members if it is an object.
///
/// # Errors
///
/// Says what is wrong with a text that is not one JSON value.
pub fn parse(text: &str) -> Result<Document, String> {
    let mut parser = Parser::default();
    let mut expect = Expect::Value;
    let mut rest = text;
    // Each pass reads a token of one character or more, or finds the end of the text: at most
    // one pass per character, and one more. A larger bound is never reached:
    // #[gamma::skip(expr.increment, reason = "a larger bound is never reached")]
    let passes = 0..=text.len();
    for _ in passes {
        // The order of the blanks does not matter: any of them is trimmed.
        // #[gamma::skip(collection.reverse_array, reason = "the set's order does not matter")]
        let blanks = [' ', '\t', '\n', '\r'];
        rest = rest.trim_start_matches(blanks);
        let Some(first) = rest.chars().next() else {
            return finish(parser, expect);
        };
        let (token, after) = next_token(first, rest)?;
        assert!(after.len() < rest.len(), "each token takes at least one character");
        expect = parser.take(token, expect)?;
        rest = after;
    }
    unreachable!("each pass reads a character or more, so the text ends within its length")
}

/// The document that `parser` read, once the text has ended where `expect` says what came next.
fn finish(parser: Parser, expect: Expect) -> Result<Document, String> {
    if expect != Expect::End {
        return Err("the text ends before the value does".to_owned());
    }
    assert!(!parser.compact.is_empty(), "a whole value has text");
    assert!(parser.is_object || parser.members.is_empty(), "only an object has members");
    let members = parser.is_object.then_some(parser.members);
    Ok(Document { compact: parser.compact, members })
}

impl Parser {
    /// Takes `token` where `expect` says what may come, and returns what may come next.
    fn take(&mut self, token: Token<'_>, expect: Expect) -> Result<Expect, String> {
        let wants_value = matches!(expect, Expect::Value | Expect::ValueOrClose);
        let wants_key = matches!(expect, Expect::Key | Expect::KeyOrClose);
        let depth = self.stack.len();
        match token {
            Token::Open(opening) if wants_value => {
                self.begin_value();
                self.is_object |= depth == 0 && opening == '{';
                self.stack.push(opening);
                if self.stack.len() > DEPTH_MAX {
                    return Err(format!("nested deeper than {DEPTH_MAX}"));
                }
                self.compact.push(opening);
                Ok(if opening == '{' { Expect::KeyOrClose } else { Expect::ValueOrClose })
            }
            Token::Close(closing) => self.close(closing, expect),
            Token::Colon if expect == Expect::Colon => {
                self.compact.push(':');
                Ok(Expect::Value)
            }
            Token::Comma if expect == Expect::CommaOrClose => {
                self.compact.push(',');
                let in_object = self.stack.last() == Some(&'{');
                Ok(if in_object { Expect::Key } else { Expect::Value })
            }
            Token::String(literal) if wants_key => {
                if depth == 1 {
                    self.key = decode(literal);
                }
                self.compact.push_str(literal);
                Ok(Expect::Colon)
            }
            Token::String(literal) | Token::Scalar(literal) if wants_value => {
                let valid = matches!(token, Token::String(_)) || is_scalar(literal);
                if !valid {
                    return Err(format!("`{literal}` is not a JSON value"));
                }
                self.begin_value();
                self.compact.push_str(literal);
                Ok(self.end_value())
            }
            Token::Open(_) | Token::Colon | Token::Comma | Token::String(_) | Token::Scalar(_) => {
                Err(format!("{token:?} where {expect:?} was expected"))
            }
        }
    }

    /// Takes the closing character `closing` where `expect` says what may come.
    fn close(&mut self, closing: char, expect: Expect) -> Result<Expect, String> {
        let opening = if closing == '}' { '{' } else { '[' };
        let may_close = match closing {
            '}' => matches!(expect, Expect::KeyOrClose | Expect::CommaOrClose),
            _ => matches!(expect, Expect::ValueOrClose | Expect::CommaOrClose),
        };
        if !may_close || self.stack.last() != Some(&opening) {
            return Err(format!("`{closing}` where {expect:?} was expected"));
        }
        let closed = self.stack.pop();
        assert_eq!(closed, Some(opening), "the closing character matches the open one");
        self.compact.push(closing);
        Ok(self.end_value())
    }

    /// Whether the value that begins or ends now is a member's value of a top-level object.
    fn in_member(&self) -> bool {
        let inside = self.stack.len() == 1 && self.stack.last() == Some(&'{');
        assert!(!inside || self.is_object, "a top-level object's member is in an object");
        inside
    }

    /// Notes where a value starts, if it is a member's value of a top-level object.
    fn begin_value(&mut self) {
        if self.in_member() {
            self.start = self.compact.len();
        }
        assert!(self.start <= self.compact.len(), "a value starts in the text read so far");
    }

    /// Ends a value, records it if it is a member's value of a top-level object, and returns
    /// what may come next.
    fn end_value(&mut self) -> Expect {
        if self.in_member() {
            let value = self.compact.get(self.start..).unwrap_or_default().to_owned();
            assert!(!value.is_empty(), "a member's value has text");
            self.members.push((mem::take(&mut self.key), value));
        }
        if self.stack.is_empty() { Expect::End } else { Expect::CommaOrClose }
    }
}

/// The first token of `text`, which starts with the non-blank character `first`, and the text
/// after it.
fn next_token(first: char, text: &str) -> Result<(Token<'_>, &str), String> {
    assert!(text.starts_with(first), "the text starts with its first character");
    let length = match first {
        '{' | '[' | '}' | ']' | ':' | ',' => 1,
        '"' => string_length(text)?,
        _ => text
            .find(|character: char| {
                !character.is_ascii_alphanumeric() && !"+-.".contains(character)
            })
            .unwrap_or(text.len()),
    };
    if length == 0 {
        return Err(format!("`{first}` starts no JSON token"));
    }
    // Every length above ends on a character boundary: after a one-byte punctuation mark or a
    // closing quote, before the first character that no bare token holds, or at the end of the
    // text, where a bare token that runs to it ends.
    let split = text.split_at_checked(length);
    assert!(split.is_some(), "a token ends before a character, or at the end of the text");
    let (literal, rest) = split.unwrap_or_default();
    let token = match first {
        '{' | '[' => Token::Open(first),
        '}' | ']' => Token::Close(first),
        ':' => Token::Colon,
        ',' => Token::Comma,
        '"' => Token::String(literal),
        _ => Token::Scalar(literal),
    };
    assert!(!literal.is_empty(), "a token has text");
    Ok((token, rest))
}

/// The length in bytes of the string literal at the start of `text`, both quotes included.
fn string_length(text: &str) -> Result<usize, String> {
    assert!(text.starts_with('"'), "a string literal starts with a quote");
    let mut escaped = false;
    let mut hex_digits = 0_u32;
    for (index, character) in text.char_indices().skip(1) {
        if hex_digits > 0 {
            if !character.is_ascii_hexdigit() {
                return Err(format!("`{character}` in a `\\u` escape"));
            }
            hex_digits -= 1;
        } else if escaped {
            // #[gamma::skip(assign_value.default, reason = "the default of a bool is false")]
            escaped = false;
            match character {
                '"' | '\\' | '/' | 'b' | 'f' | 'n' | 'r' | 't' => {}
                'u' => hex_digits = 4,
                _ => return Err(format!("`\\{character}` is no JSON escape")),
            }
        } else if character == '\\' {
            escaped = true;
        } else if character == '"' {
            return Ok(index + 1);
        } else if character < ' ' {
            return Err("a control character in a string".to_owned());
        } else {
            // An ordinary character of the string.
        }
    }
    Err("a string that does not end".to_owned())
}

/// Whether `text` is `true`, `false`, `null` or a JSON number.
fn is_scalar(text: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    // The order of the literals does not matter: any of them is one.
    // #[gamma::skip(collection.reverse_array, reason = "the order does not matter")]
    let literal = ["true", "false", "null"].contains(&text);
    if literal {
        return true;
    }
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    // Nor does the order of `e` and `E`, or of the exponent's signs:
    // #[gamma::skip(collection.reverse_array, reason = "the order does not matter")]
    let (mantissa, exponent) = unsigned.split_once(['e', 'E']).map_or((unsigned, None), |parts| {
        let (before, after) = parts;
        (before, Some(after.strip_prefix(['+', '-']).unwrap_or(after)))
    });
    let (integer, fraction) = mantissa.split_once('.').map_or((mantissa, None), |parts| {
        let (before, after) = parts;
        (before, Some(after))
    });
    let integer_valid = digits(integer) && (integer == "0" || !integer.starts_with('0'));
    integer_valid && fraction.is_none_or(digits) && exponent.is_none_or(digits)
}

/// The text of the string literal `literal`, which `string_length` accepted, escapes decoded.
/// An unpaired surrogate becomes U+FFFD.
#[must_use]
pub fn decode(literal: &str) -> String {
    let unquoted = literal.strip_prefix('"').and_then(|text| text.strip_suffix('"'));
    let inner = unquoted.unwrap_or_default();
    let mut text = String::with_capacity(inner.len());
    let mut escaped = false;
    let mut hex: Option<(u32, u32)> = None;
    let mut high: Option<u32> = None;
    for character in inner.chars() {
        if let Some((value, count)) = hex {
            // `string_length` lets only hex digits through, which radix 17 reads alike:
            // #[gamma::skip(literal.int_increment, reason = "a hex digit is the same in radix 17")]
            let digit = character.to_digit(16).unwrap_or_default();
            hex = Some((value * 16 + digit, count + 1));
            if count + 1 == 4 {
                // #[gamma::skip(assign_value.default, reason = "the default of an option is None")]
                hex = None;
                high = push_unit(&mut text, high, value * 16 + digit);
            }
            continue;
        }
        if escaped {
            // #[gamma::skip(assign_value.default, reason = "the default of a bool is false")]
            escaped = false;
            if character == 'u' {
                hex = Some((0, 0));
                continue;
            }
            text.extend(high.take().map(|_| char::REPLACEMENT_CHARACTER));
            text.push(match character {
                'b' => '\u{8}',
                'f' => '\u{c}',
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                other => other,
            });
        } else if character == '\\' {
            escaped = true;
        } else {
            text.extend(high.take().map(|_| char::REPLACEMENT_CHARACTER));
            text.push(character);
        }
    }
    text.extend(high.map(|_| char::REPLACEMENT_CHARACTER));
    assert!(!escaped, "an accepted literal ends outside an escape");
    assert!(hex.is_none(), "an accepted literal ends outside a `\\u` escape");
    text
}

/// Appends the UTF-16 unit `unit` of a `\u` escape to `text`, where `high` is a high surrogate
/// that waits for its pair, and returns the high surrogate that then waits.
fn push_unit(text: &mut String, high: Option<u32>, unit: u32) -> Option<u32> {
    assert!(unit <= 0xFFFF, "a UTF-16 unit has four hex digits");
    let is_high = (0xD800..0xDC00).contains(&unit);
    let is_low = (0xDC00..0xE000).contains(&unit);
    match high {
        Some(first) if is_low => {
            let scalar = 0x1_0000 + ((first - 0xD800) << 10) + (unit - 0xDC00);
            text.push(char::from_u32(scalar).unwrap_or(char::REPLACEMENT_CHARACTER));
            return None;
        }
        Some(_) => text.push(char::REPLACEMENT_CHARACTER),
        None => {}
    }
    if is_high {
        return Some(unit);
    }
    text.push(char::from_u32(unit).unwrap_or(char::REPLACEMENT_CHARACTER));
    None
}

/// `text` as a JSON string literal, quotes included.
#[must_use]
pub fn quote(text: &str) -> String {
    let mut literal = String::from('"');
    for character in text.chars() {
        match character {
            '"' => literal.push_str("\\\""),
            '\\' => literal.push_str("\\\\"),
            control if control < ' ' => {
                let code = u32::from(control);
                let nibbles = [code >> 4, code & 0xF];
                // A digit below 16 is the same in radix 17:
                // #[gamma::skip(literal.int_increment, reason = "a digit below 16 reads alike")]
                let digits = nibbles.map(|digit| char::from_digit(digit, 16));
                literal.push_str("\\u00");
                literal.extend(digits.into_iter().flatten());
            }
            other => literal.push(other),
        }
    }
    literal.push('"');
    assert!(literal.len() >= text.len() + 2, "quoting only adds characters");
    literal
}

#[cfg(test)]
mod tests {
    use super::{decode, parse, quote};

    /// The JSON escape of the UTF-16 unit with the four hex digits `hex`. It is built here, so
    /// that this file never holds the escape whole: an editing tool may read it as its own.
    fn escape(hex: &str) -> String {
        assert_eq!(hex.len(), 4, "a unit has four hex digits");
        format!("\\u{hex}")
    }

    // Goal: a bare token is a literal or a JSON number exactly: a minus only before the
    // integer, a sign only in the exponent, no leading zero, and digits on each side of the
    // point and after the `e`.
    #[test]
    fn bare_tokens_follow_the_json_grammar() {
        let valid = [
            "0", "-0", "7", "10", "-120", "0.5", "1.25", "1e5", "1E5", "1e+5", "2E-12", "-0.5e-0",
            "true", "false", "null",
        ];
        for text in valid {
            let compact = parse(text).map(|document| document.compact);
            assert_eq!(compact, Ok(text.to_owned()), "{text} is accepted");
        }
        let invalid = [
            "00", "-01", "+1", "--1", "1-", "1.", ".5", "1.e5", "1..5", "1.5.5", "1e", "1e+",
            "1e5.5", "1e+-5", "1ee5", "e5", "1x", "0x10", "True", "nulls", "-true",
        ];
        for text in invalid {
            let refusal = format!("`{text}` is not a JSON value");
            assert_eq!(parse(text), Err(refusal), "{text} is refused");
        }
    }

    // Goal: each refusal of a text says what is wrong with it.
    #[test]
    fn refusals_say_what_is_wrong() {
        let cases = [
            ("[1".to_owned(), "the text ends before the value does"),
            ("@".to_owned(), "`@` starts no JSON token"),
            (r#""\x""#.to_owned(), "`\\x` is no JSON escape"),
            ("\"\\u12zz\"".to_owned(), "`z` in a `\\u` escape"),
            ("\"\\u123\"".to_owned(), "`\"` in a `\\u` escape"),
            ("\"a\u{1}b\"".to_owned(), "a control character in a string"),
            ("\"open".to_owned(), "a string that does not end"),
            (r#""\""#.to_owned(), "a string that does not end"),
        ];
        for (text, refusal) in cases {
            assert_eq!(parse(&text), Err(refusal.to_owned()), "{text:?}");
        }
    }

    // Goal: tabs, line feeds and carriage returns between tokens are dropped, as spaces are.
    #[test]
    fn blanks_between_tokens_are_dropped() {
        let document = parse("\t{\r\n\"a\"\t:\r[1,\n2]\r}\n").unwrap();
        assert_eq!(document.compact, r#"{"a":[1,2]}"#);
        assert_eq!(document.member("a"), Some("[1,2]"));
    }

    // Goal: an object's members hold their keys decoded and their whole values, arrays and
    // objects nested in them included; a string member decodes and no other does; and only a
    // top-level object has members.
    #[test]
    fn members_hold_their_whole_values() {
        let text = r#"{"a":1,"b":{"c":{"d":[2]},"e":3},"f\"g":[{"h":4}],"i":"j\n","k":["l"]}"#;
        let document = parse(text).unwrap();
        let members = [
            ("a", "1"),
            ("b", r#"{"c":{"d":[2]},"e":3}"#),
            ("f\"g", r#"[{"h":4}]"#),
            ("i", r#""j\n""#),
            ("k", r#"["l"]"#),
        ];
        let expected = members.map(|(key, value)| (key.to_owned(), value.to_owned()));
        assert_eq!(document.members, Some(expected.to_vec()));
        assert_eq!(document.string("i").as_deref(), Some("j\n"), "a string decodes");
        assert_eq!(document.string("k"), None, "an array of strings is no string");
        assert_eq!(document.string("a"), None, "a number is no string");
        assert_eq!(document.string("x"), None, "no such member");
        let array = parse(r#"[{"a":"b"},2]"#).unwrap();
        assert_eq!(array.members, None, "an array has no members");
        assert_eq!(array.member("a"), None, "nor does an object in it count");
        assert_eq!(array.string("a"), None, "nor its strings");
    }

    // Goal: a string ends at its closing quote, also when it is empty or an escaped quote or
    // backslash comes before it, and a `\u` escape takes four hex digits of either case.
    #[test]
    fn strings_end_at_their_closing_quote() {
        for text in [r#""""#, r#""\"""#, r#""\\""#, r#"" ""#, r#"["a","b"]"#] {
            assert_eq!(parse(text).map(|document| document.compact), Ok(text.to_owned()));
        }
        let units = format!("\"{}{}{}x\"", escape("20AC"), escape("00e9"), escape("aBcD"));
        assert_eq!(parse(&units).map(|document| document.compact), Ok(units.clone()));
        assert_eq!(decode(&units), "\u{20ac}\u{e9}\u{abcd}x");
    }

    // Goal: quoting escapes a quote, a backslash and each control character, the last as
    // `\u00` and two lowercase hex digits, and leaves every other character, a space included,
    // as it is.
    #[test]
    fn quoting_escapes_only_what_it_must() {
        assert_eq!(quote(""), r#""""#);
        let expected = format!(r#""a\"\\ {}{}é""#, escape("001f"), escape("0001"));
        assert_eq!(quote("a\"\\ \u{1f}\u{1}é"), expected);
    }

    // Goal: a valid text comes back without the whitespace between tokens, and an object's
    // members carry their decoded keys and compact values.
    #[test]
    fn valid_texts_are_compacted() {
        let text =
            " { \"issues\" : \"write\",\n\"a b\": [1, -2.5e+3, {\"c\": null}], \"t\": true } ";
        let document = parse(text).unwrap();
        let compact = r#"{"issues":"write","a b":[1,-2.5e+3,{"c":null}],"t":true}"#;
        assert_eq!(document.compact, compact);
        assert_eq!(document.member("a b"), Some(r#"[1,-2.5e+3,{"c":null}]"#));
        assert_eq!(document.string("issues").as_deref(), Some("write"));
        assert_eq!(document.member("t"), Some("true"));
        assert_eq!(document.member("c"), None, "only top-level members");
        assert_eq!(parse("[1, 2]").unwrap().members, None);
        assert_eq!(parse("{}").unwrap().members, Some(Vec::new()));
        assert_eq!(parse(" 0 ").unwrap().compact, "0");
    }

    // Goal: anything that is not exactly one JSON value is refused.
    #[test]
    fn invalid_texts_are_refused() {
        let invalid = [
            "",
            " ",
            "issues=write",
            "{\"issues\":",
            "{\"a\" \"b\"}",
            "{\"a\":1,}",
            "[1,]",
            "[1 2]",
            "{1:2}",
            "01",
            "1.",
            ".5",
            "-",
            "1e",
            "tru",
            "nul",
            "\"open",
            "\"\\x\"",
            "\"\\u12\"",
            "{}}",
            "[}",
            "{]",
            "1 2",
            "{\"a\":1}x",
            "\"tab\there\"",
            "{{}}",
            "[1 [2]]",
            "[1:2]",
            "[,1]",
            "{,\"a\":1}",
            "{\"a\":1:2}",
        ];
        for text in invalid {
            assert!(parse(text).is_err(), "{text:?} is refused");
        }
        let deep = format!("{}{}", "[".repeat(65), "]".repeat(65));
        assert!(parse(&deep).is_err(), "too deep");
        let deepest = format!("{}{}", "[".repeat(64), "]".repeat(64));
        assert!(parse(&deepest).is_ok(), "64 levels are accepted");
    }

    // Goal: escapes decode, surrogate pairs join, an unpaired surrogate becomes U+FFFD, and
    // quoting a text and decoding it gives the text back.
    #[test]
    fn strings_decode_and_quote() {
        assert_eq!(decode(r#""a\"b\\c\/d\n\tA""#), "a\"b\\c/d\n\tA");
        assert_eq!(decode(&format!("\"{}{}\"", escape("d83d"), escape("de00"))), "\u{1F600}");
        assert_eq!(decode(&format!("\"{}x\"", escape("d83d"))), "\u{FFFD}x");
        assert_eq!(decode(&format!("\"{}\"", escape("de00"))), "\u{FFFD}");
        for text in ["plain", "quote \" and \\ backslash", "line\nbreak\u{1}", "ü€"] {
            let literal = quote(text);
            assert!(parse(&literal).is_ok(), "{literal} is JSON");
            assert_eq!(decode(&literal), text);
        }
    }

    // Goal: every short escape decodes, and the surrogate ranges hold at their bounds: a unit
    // just outside them stands alone, the lowest and highest pairs join, and a high surrogate
    // that a `\u` escape outside the low range follows, or an escape, or the end, is U+FFFD.
    #[test]
    fn escapes_and_surrogates_decode_at_their_bounds() {
        assert_eq!(decode(r#""\b\f\r""#), "\u{8}\u{c}\r");
        assert_eq!(
            decode(&format!("\"{}{}\"", escape("d7ff"), escape("e000"))),
            "\u{d7ff}\u{e000}",
            "next to the surrogates"
        );
        assert_eq!(
            decode(&format!(
                "\"{}{}{}{}\"",
                escape("d800"),
                escape("dc00"),
                escape("dbff"),
                escape("dfff")
            )),
            "\u{10000}\u{10ffff}",
            "the pairs"
        );
        assert_eq!(decode(&format!("\"{}A\"", escape("d800"))), "\u{fffd}A", "a plain character");
        assert_eq!(
            decode(&format!("\"{}{}\"", escape("d800"), escape("e000"))),
            "\u{fffd}\u{e000}",
            "a unit above the low range"
        );
        assert_eq!(
            decode(&format!("\"{}{}\"", escape("d800"), escape("dbff"))),
            "\u{fffd}\u{fffd}",
            "two high surrogates"
        );
        assert_eq!(
            decode(&format!("\"{}{}\"", escape("dc00"), escape("dc00"))),
            "\u{fffd}\u{fffd}",
            "two low surrogates"
        );
        assert_eq!(
            decode(&format!("\"{}\\n\"", escape("d800"))),
            "\u{fffd}\n",
            "a high surrogate, then an escape"
        );
        assert_eq!(
            decode(&format!("\"a{}\"", escape("d800"))),
            "a\u{fffd}",
            "a high surrogate at the end"
        );
    }

    // Goal: a document of one-character tokens and no whitespace needs every pass of the
    // parser's bound: one per character, and one to find the end.
    #[test]
    fn one_character_tokens_need_every_pass() {
        assert_eq!(parse("[]").map(|document| document.compact), Ok("[]".to_owned()));
        assert_eq!(parse("{}").map(|document| document.members), Ok(Some(Vec::new())));
    }
}
