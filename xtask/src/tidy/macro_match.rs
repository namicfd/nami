//! The matcher of the naming rules' macro reading, apart from the other token readers of
//! [`super::tokens`], which re-exports what the rules call.
//!
//! [`passed_names`] gives the names that a call of a `macro_rules!` macro passes to the
//! macro's body to declare: it matches the call's tokens against each arm's matcher, in order,
//! and returns the identifiers that the first matching arm binds to a `$name` that its body
//! declares a name with (`fn $name`, `let $name`, `struct $name`, a field `$name: T`, a
//! parameter `$name: T`, a variant, `for $name in`, a closure's parameter `|$name|`, a `match`
//! arm's pattern `$name =>`, a generic parameter `<$t>`, a rename `use a as $n`), and the
//! names that a `pat` fragment's pattern binds, where the body binds a pattern.
//!
//! [`passed_names`] reads tokens flat: a group is its opening delimiter, its tokens and a
//! closing marker, so that every walk is a loop over a slice, without recursion.
//!
//! Known limits of [`passed_names`]: a macro
//! defined in another file, or after the call, or called through a path (`self::m!`), is not
//! read; nor is an arm whose matcher nests a repetition in a repetition, after which no later
//! arm is tried. A fragment other than
//! `ident`, `tt`, `lifetime`, `literal`, `vis` and `block` is read up to the token that the
//! matcher's next literal names, never the `>` of `->`, or to its group's end if a group or another
//! fragment comes next, so a call that matches the arm only otherwise reads nothing. A `ty`, `path`
//! or `pat` reads past that token inside `<` .. `>`, but an `expr` does not: one that holds it in a
//! turbofish or a closure's parameters, such as `|a, b| a + b` before a literal `,`, ends
//! early, and its call reads nothing. A repetition takes every repeat that matches and gives
//! none back, so a repeat of literal tokens before the same literal, `$(a)* a`, matches no
//! call. A fragment other than `pat` binds a name only when it holds one identifier alone, and
//! a `pat` that holds more (`mut tmp`) binds its pattern's names only where the body binds a
//! pattern. A body declares a name with `$name` only at the sites that [`site_at`] lists; any
//! other, such as inside a larger pattern (`let ($name, b)`), before the last alternative of an
//! or-pattern (`$a | b =>`), or a lifetime generic parameter, since a `lifetime` fragment binds
//! no name, is not read. An arm's pattern is read in the first brace group after a `match`,
//! so a scrutinee that holds braces of its own, such as `match if a { 1 } else { 2 } { .. }`,
//! hides the arms.
//!
//! For a macro whose body declares a name with a `$name` ([`declares_passed_names`]), the
//! naming rules report a call that matches no arm, as tidy reads the arms ([`arms_match`]): a
//! nested repetition, a fragment read short or a repeat not given back is reported when it
//! leaves no arm to match. They also report an item that lets the macro be called from another
//! file or through a path, the only ways to call it before its definition. The limits they do
//! not report are listed in the naming rules' module doc: a call matched to another arm than
//! the one rustc expands, a fragment that binds no name, a site that [`site_at`] does not list,
//! and a macro from outside the workspace.

use proc_macro2::{Delimiter, Group, Ident, Spacing, TokenStream, TokenTree, token_stream};
use syn::parse::Parser;
use syn::visit::Visit;

use super::tokens::{ArrowArm, MACRO_TOKENS_MAX, opens_closure};

/// A `macro_rules!` macro that a file defines.
pub(super) struct Definition {
    /// The macro's name.
    pub(super) name: String,
    /// Its arms, in order.
    pub(super) arms: Vec<ArrowArm>,
}

/// Where a body declares a name with a `$name`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Site {
    /// `fn $name`.
    Function,
    /// `const $name` or `static $name`.
    Constant,
    /// `let $name`, `for $name in`, a parameter `$name: T`, a closure's parameter or a `match`
    /// arm's pattern: where a pattern binds names.
    Binding,
    /// A named field `$name: T`.
    Field,
    /// A type, trait, module, variant, generic parameter or `use` rename.
    Other,
}

/// A token of a matcher, a call or a body, read flat.
#[derive(Clone, Debug)]
enum Flat {
    /// A token other than a group.
    Token(TokenTree),
    /// A group's opening delimiter.
    Open(Delimiter),
    /// A group's end.
    Close,
}

/// An element of a matcher, other than a repetition.
#[derive(Clone, Debug)]
enum Element {
    /// A token that the call holds as written, by its text.
    Literal(String),
    /// A group's opening delimiter.
    Open(Delimiter),
    /// A group's end.
    Close,
    /// `$name:fragment`, by name and fragment.
    Variable(String, String),
}

/// A part of a matcher: an element, or a repetition of elements.
#[derive(Clone, Debug)]
enum Part {
    /// An element.
    Element(Element),
    /// `$( .. ) sep op`.
    Repetition(Repetition),
}

/// A repetition of a matcher, whose elements hold no repetition of their own.
#[derive(Clone, Debug)]
struct Repetition {
    /// The repeated elements.
    elements: Vec<Element>,
    /// The separator between repeats, if any.
    separator: Option<String>,
    /// `*`, `+` or `?`.
    operator: char,
}

/// A metavariable's name, an identifier of the call that it binds, and whether its fragment
/// holds that identifier alone: else it is a name that a `pat` fragment's pattern binds, which
/// the body declares only where a pattern binds names ([`Site::Binding`]).
type Binding = (String, Ident, bool);

/// The identifiers that `call` passes to the first arm of `arms` that it matches, for its body
/// to declare a name with, each with where it is declared; `None` if the call or the matched
/// arm's body has too many tokens to read. A matcher too large to read passes nothing: its
/// definition is reported.
pub(super) fn passed_names(arms: &[ArrowArm], call: &TokenStream) -> Option<Vec<(Ident, Site)>> {
    let call_tokens = flatten(call)?;
    for arm in arms {
        let last_group = arm.matcher.clone().into_iter().fold(None, |last, token| match token {
            TokenTree::Group(group) => Some(group),
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => last,
        });
        let Some(group) = last_group else {
            return Some(Vec::new());
        };
        // A matcher too large to read is reported at the definition, not here.
        let Some(parts) = flatten(&group.stream()).and_then(|flat| matcher_parts(&flat)) else {
            return Some(Vec::new());
        };
        let Some(bindings) = match_matcher(&parts, &call_tokens) else {
            continue;
        };
        let sites = declaring_sites(&flatten(&arm.body)?);
        let passed = sites.iter().flat_map(|(name, site, in_arm)| {
            // An arm matches a name that starts with an upper-case letter as a constant.
            let declares = move |(bound, ident, alone): &&Binding| {
                let written = ident.to_string();
                let constant =
                    *in_arm && written.trim_start_matches("r#").starts_with(char::is_uppercase);
                bound == name && (*alone || *site == Site::Binding) && !constant
            };
            bindings.iter().filter(declares).map(|(_, ident, _)| (ident, *site))
        });
        let names: Vec<(Ident, Site)> = passed.map(|(ident, site)| (ident.clone(), site)).collect();
        assert!(bindings.len() <= call_tokens.len(), "each binding takes a token of the call");
        return Some(names);
    }
    Some(Vec::new())
}

/// Whether [`passed_names`] reads `call` against `arms`: an arm matches all of it before any
/// arm whose matcher is no group, holds a repetition in a repetition or is too large to read.
/// `None` if the call has too many tokens to read.
pub(super) fn arms_match(arms: &[ArrowArm], call: &TokenStream) -> Option<bool> {
    let call_tokens = flatten(call)?;
    let opened = call_tokens.iter().filter(|flat| matches!(flat, Flat::Open(_))).count();
    let closed = call_tokens.iter().filter(|flat| matches!(flat, Flat::Close)).count();
    assert_eq!(opened, closed, "every group of the call, read flat, closes");
    for arm in arms {
        let last_group = arm.matcher.clone().into_iter().fold(None, |last, token| match token {
            TokenTree::Group(group) => Some(group),
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => last,
        });
        let Some(group) = last_group else {
            return Some(false);
        };
        let Some(parts) = flatten(&group.stream()).and_then(|flat| matcher_parts(&flat)) else {
            return Some(false);
        };
        if let Some(bindings) = match_matcher(&parts, &call_tokens) {
            assert!(bindings.len() <= call_tokens.len(), "each binding takes a token of the call");
            return Some(true);
        }
    }
    Some(false)
}

/// Whether the body of an arm of `arms` declares a name with a `$name` ([`declaring_sites`]),
/// so that a call can pass it a name to declare; `None` if a body is too large to read.
pub(super) fn declares_passed_names(arms: &[ArrowArm]) -> Option<bool> {
    for arm in arms {
        let body = flatten(&arm.body)?;
        let sites = declaring_sites(&body);
        assert!(sites.len() <= body.len(), "each site is a token of the body");
        if !sites.is_empty() {
            return Some(true);
        }
    }
    Some(false)
}

/// `tokens` read flat, or `None` when that takes [`MACRO_TOKENS_MAX`] steps or more. Walks the
/// nested groups with a stack.
fn flatten(tokens: &TokenStream) -> Option<Vec<Flat>> {
    let mut flat = Vec::new();
    let mut stack = vec![tokens.clone().into_iter()];
    for _ in 0..MACRO_TOKENS_MAX {
        let Some(rest) = stack.last_mut() else {
            return Some(flat);
        };
        match rest.next() {
            None => {
                let _: Option<token_stream::IntoIter> = stack.pop();
                if !stack.is_empty() {
                    flat.push(Flat::Close);
                }
            }
            Some(TokenTree::Group(group)) => {
                flat.push(Flat::Open(group.delimiter()));
                stack.push(group.stream().into_iter());
            }
            Some(token) => flat.push(Flat::Token(token)),
        }
    }
    None
}

/// The text of `flat` if it is a token: a punctuation's character, else the token as written.
fn text(flat: Option<&Flat>) -> Option<String> {
    match flat {
        Some(Flat::Token(TokenTree::Punct(punct))) => Some(punct.as_char().to_string()),
        Some(Flat::Token(token)) => Some(token.to_string()),
        Some(Flat::Open(_) | Flat::Close) | None => None,
    }
}

/// Whether `flat` is the punctuation `character`.
fn is_flat_punct(flat: Option<&Flat>, character: char) -> bool {
    matches!(flat, Some(Flat::Token(TokenTree::Punct(punct))) if punct.as_char() == character)
}

/// The index after the token tree that starts at `start`: after its group's end, if it opens
/// one. A `start` past the end gives the end.
fn tree_end(flat: &[Flat], start: usize) -> usize {
    let mut depth = 0_u32;
    for (index, item) in flat.iter().enumerate().skip(start) {
        match item {
            Flat::Open(_) => depth += 1,
            Flat::Close => depth = depth.saturating_sub(1),
            Flat::Token(_) => {}
        }
        if depth == 0 {
            return index + 1;
        }
    }
    flat.len()
}

/// The element of a matcher at `index` of `flat`, and the index after it; `None` at the end or
/// at a repetition, `$(`.
fn element_at(flat: &[Flat], index: usize) -> Option<(Element, usize)> {
    let item = flat.get(index)?;
    if is_flat_punct(Some(item), '$') {
        if let Some(Flat::Open(_)) = flat.get(index + 1) {
            return None;
        }
        if let (Some(Flat::Token(TokenTree::Ident(name))), true, Some(fragment)) = (
            flat.get(index + 1),
            is_flat_punct(flat.get(index + 2), ':'),
            text(flat.get(index + 3)),
        ) {
            return Some((Element::Variable(name.to_string(), fragment), index + 4));
        }
    }
    let element = match item {
        Flat::Token(_) => Element::Literal(text(Some(item))?),
        Flat::Open(delimiter) => Element::Open(*delimiter),
        Flat::Close => Element::Close,
    };
    Some((element, index + 1))
}

/// The elements of a repetition's `flat` tokens; `None` if they hold a repetition.
fn flat_elements(flat: &[Flat]) -> Option<Vec<Element>> {
    let mut elements = Vec::new();
    let mut index = 0;
    for _ in 0..flat.len() {
        if index == flat.len() {
            break;
        }
        let (element, next) = element_at(flat, index)?;
        elements.push(element);
        index = next;
    }
    assert_eq!(index, flat.len(), "every token is read, one element per step at least");
    Some(elements)
}

/// The parts of the matcher `flat`; `None` if a repetition nests another or lacks its
/// operator.
fn matcher_parts(flat: &[Flat]) -> Option<Vec<Part>> {
    let mut parts = Vec::new();
    let mut index = 0;
    for _ in 0..flat.len() {
        if index == flat.len() {
            break;
        }
        let repeats = is_flat_punct(flat.get(index), '$')
            && matches!(flat.get(index + 1), Some(Flat::Open(Delimiter::Parenthesis)));
        let (part, next) = if repeats {
            matcher_repetition_at(flat, index + 1)?
        } else {
            element_at(flat, index).map(|(element, after)| (Part::Element(element), after))?
        };
        parts.push(part);
        index = next;
    }
    assert_eq!(index, flat.len(), "every token is read, one part per step at least");
    Some(parts)
}

/// The repetition whose group opens at `open` in `flat`, and the index after its operator.
fn matcher_repetition_at(flat: &[Flat], open: usize) -> Option<(Part, usize)> {
    let end = tree_end(flat, open);
    assert!(end > open + 1, "a group ends after it opens");
    let elements = flat_elements(flat.get(open + 1..end - 1)?)?;
    let operator_of = |index: usize| {
        text(flat.get(index))
            .and_then(|operator| operator.chars().next())
            .filter(|first| "*+?".contains(*first))
    };
    let (separator, operator, next) = match operator_of(end) {
        Some(operator) => (None, operator, end + 1),
        None => (
            Some(text(flat.get(end))?),
            operator_of(end + 1).filter(|operator| *operator != '?')?,
            end + 2,
        ),
    };
    Some((Part::Repetition(Repetition { elements, separator, operator }), next))
}

/// The texts at which a fragment at `index` of a matcher's `parts` ends: the literals that can
/// follow it.
fn next_literals(parts: &[Part], index: usize) -> Vec<String> {
    let mut stops = Vec::new();
    for part in parts.iter().skip(index + 1) {
        match part {
            Part::Element(Element::Literal(literal)) => {
                stops.push(literal.clone());
                return stops;
            }
            Part::Repetition(repetition) => {
                if let Some(Element::Literal(first)) = repetition.elements.first() {
                    stops.push(first.clone());
                }
                stops.extend(repetition.separator.iter().cloned());
                if repetition.operator == '+' {
                    return stops;
                }
            }
            Part::Element(Element::Open(_) | Element::Close | Element::Variable(..)) => {
                return stops;
            }
        }
    }
    stops
}

/// The texts at which a fragment at `index` of a repetition's `elements` ends: the next
/// literal, or `after`, the literals that may follow the elements, if no element comes next.
fn next_element_literals(elements: &[Element], index: usize, after: &[String]) -> Vec<String> {
    match elements.get(index + 1) {
        Some(Element::Literal(literal)) => vec![literal.clone()],
        Some(Element::Open(_) | Element::Close | Element::Variable(..)) => Vec::new(),
        None => after.to_vec(),
    }
}

/// The index after a `fragment` that starts at `start` of `call`, and the identifier that it
/// binds if it is one identifier alone, for any fragment but `vis` and `lifetime`; a fragment
/// other than `ident`, `tt`, `literal`, `lifetime`, `block` and `vis` ends before the first of
/// `stops` or the group's end, a `ty`, `path` or `pat` only outside `<` .. `>`.
fn fragment_end(
    call: &[Flat],
    start: usize,
    fragment: &str,
    stops: &[String],
) -> Option<(usize, Option<Ident>)> {
    let item = call.get(start);
    let is_tree = matches!(item, Some(Flat::Token(_) | Flat::Open(_)));
    let end = match fragment {
        "ident" => matches!(item, Some(Flat::Token(TokenTree::Ident(_)))).then_some(start + 1)?,
        "tt" | "literal" => is_tree.then(|| tree_end(call, start))?,
        "lifetime" => is_flat_punct(item, '\'').then_some(start + 2)?,
        "block" => {
            matches!(item, Some(Flat::Open(Delimiter::Brace))).then(|| tree_end(call, start))?
        }
        "vis" => visibility_end(call, start),
        _ => {
            let generic = matches!(fragment, "ty" | "path" | "pat");
            let (mut end, mut depth) = (start, 0_u32);
            for _ in 0..call.len() {
                let stops_here = text(call.get(end)).is_some_and(|word| stops.contains(&word));
                let stop = depth == 0 && stops_here && !is_arrow_head(call, end);
                if stop || matches!(call.get(end), None | Some(Flat::Close)) {
                    break;
                }
                if generic {
                    depth = angle_depth(call, end, depth);
                }
                end = tree_end(call, end);
            }
            (end > start).then_some(end)?
        }
    };
    assert!(end <= call.len(), "a fragment ends inside the call");
    let lone = if let Some(Flat::Token(TokenTree::Ident(ident))) = item
        && end == start + 1
        && !matches!(fragment, "vis" | "lifetime")
    {
        Some(ident.clone())
    } else {
        None
    };
    Some((end, lone))
}

/// The depth of `<` .. `>` in a type, a path or a pattern after the token at `index` of
/// `call`, from `depth` before it: a `<` opens one, a `>` closes one, but not the `>` of `->`
/// ([`is_arrow_head`]).
fn angle_depth(call: &[Flat], index: usize, depth: u32) -> u32 {
    let item = call.get(index);
    if is_flat_punct(item, '<') {
        depth + 1
    } else if is_flat_punct(item, '>') && !is_arrow_head(call, index) {
        depth.saturating_sub(1)
    } else {
        depth
    }
}

/// Whether the token at `index` of `call` is the `>` of an arrow `->`, which neither closes a
/// `<` nor ends a fragment at a literal `>`.
fn is_arrow_head(call: &[Flat], index: usize) -> bool {
    let previous = index.checked_sub(1).and_then(|before| call.get(before));
    let joined = previous.is_some_and(|flat| {
        matches!(flat, Flat::Token(TokenTree::Punct(minus))
            if minus.as_char() == '-' && minus.spacing() == Spacing::Joint)
    });
    joined && is_flat_punct(call.get(index), '>')
}

/// The index after a visibility that starts at `start` of `call`, `pub` with its group if it
/// has one; `start` itself if there is none.
fn visibility_end(call: &[Flat], start: usize) -> usize {
    if text(call.get(start)).as_deref() != Some("pub") {
        return start;
    }
    let after = start + 1;
    if matches!(call.get(after), Some(Flat::Open(Delimiter::Parenthesis))) {
        tree_end(call, after)
    } else {
        after
    }
}

/// The index after `element`, matched at `start` of `call`, and the bindings it makes: the
/// identifier that a fragment holds alone, or the names that a `pat` fragment's pattern binds
/// ([`pattern_bindings`]); `None` if it does not match there.
fn match_element(
    element: &Element,
    call: &[Flat],
    start: usize,
    stops: &[String],
) -> Option<(usize, Vec<Binding>)> {
    let item = call.get(start);
    let matched = match element {
        Element::Literal(literal) => text(item).as_ref() == Some(literal),
        Element::Open(delimiter) => matches!(item, Some(Flat::Open(open)) if open == delimiter),
        Element::Close => matches!(item, Some(Flat::Close)),
        Element::Variable(name, fragment) => {
            let (end, ident) = fragment_end(call, start, fragment, stops)?;
            assert!(end > start || fragment == "vis", "only a visibility may be empty");
            let bindings = match ident {
                Some(bound) => vec![(name.clone(), bound, true)],
                None if fragment == "pat" => {
                    let pattern = pattern_bindings(call.get(start..end)?);
                    pattern.into_iter().map(|bound| (name.clone(), bound, false)).collect()
                }
                None => Vec::new(),
            };
            return Some((end, bindings));
        }
    };
    matched.then_some((start + 1, Vec::new()))
}

/// The names that the pattern `flat`, a `pat` fragment of a call, binds, as
/// [`super::naming`] reads a pattern's bindings: a name that starts with an upper-case letter
/// is a constant or a unit variant that the pattern matches. Empty if it parses as no pattern.
fn pattern_bindings(flat: &[Flat]) -> Vec<Ident> {
    let Some(stream) = unflattened(flat) else {
        return Vec::new();
    };
    let Ok(pattern) = Parser::parse2(syn::Pat::parse_multi, stream) else {
        return Vec::new();
    };
    let mut collector = super::rust_source::BindingCollector { names: Vec::new() };
    collector.visit_pat(&pattern);
    let bound = collector.names.into_iter().filter(|ident| {
        !ident.to_string().trim_start_matches("r#").starts_with(char::is_uppercase)
    });
    let names: Vec<Ident> = bound.collect();
    assert!(names.len() <= flat.len(), "each name is a token of the pattern");
    names
}

/// The tokens that `flat` holds, its groups rebuilt; `None` unless its groups close in it.
/// A rebuilt group has the span of the call site: only its tokens keep theirs.
fn unflattened(flat: &[Flat]) -> Option<TokenStream> {
    let mut levels: Vec<(Option<Delimiter>, Vec<TokenTree>)> = vec![(None, Vec::new())];
    for item in flat {
        match item {
            Flat::Token(token) => levels.last_mut()?.1.push(token.clone()),
            Flat::Open(delimiter) => levels.push((Some(*delimiter), Vec::new())),
            Flat::Close => {
                let (delimiter, trees) = levels.pop()?;
                let group = Group::new(delimiter?, trees.into_iter().collect());
                levels.last_mut()?.1.push(TokenTree::Group(group));
            }
        }
    }
    let (outer, trees) = levels.pop()?;
    assert!(levels.len() <= flat.len(), "each level opens at a token");
    (levels.is_empty() && outer.is_none()).then(|| trees.into_iter().collect())
}

/// The index after `elements`, matched in turn from `start` of `call`, and their bindings;
/// `after` are the literals that may follow them.
fn match_flat(
    elements: &[Element],
    call: &[Flat],
    start: usize,
    after: &[String],
) -> Option<(usize, Vec<Binding>)> {
    let mut position = start;
    let mut bindings = Vec::new();
    for (index, element) in elements.iter().enumerate() {
        let stops = next_element_literals(elements, index, after);
        let (end, binding) = match_element(element, call, position, &stops)?;
        bindings.extend(binding);
        position = end;
    }
    assert!(position <= call.len(), "matching stays inside the call");
    Some((position, bindings))
}

/// The index after `repetition`, matched as often as it can be from `start` of `call`, and its
/// bindings; `None` if a `+` matched no repeat. `after` are the literals that may follow it.
fn repeat(
    repetition: &Repetition,
    call: &[Flat],
    start: usize,
    after: &[String],
) -> Option<(usize, Vec<Binding>)> {
    let mut stops: Vec<String> = repetition.separator.iter().cloned().collect();
    if let Some(Element::Literal(first)) = repetition.elements.first() {
        stops.push(first.clone());
    }
    stops.extend(after.iter().cloned());
    let (mut position, mut bindings, mut count) = (start, Vec::new(), 0_usize);
    for _ in 0..=call.len() {
        let separated = match &repetition.separator {
            Some(separator) if count > 0 => text(call.get(position)).as_ref() == Some(separator),
            Some(_) | None => true,
        };
        let next =
            if count > 0 && repetition.separator.is_some() { position + 1 } else { position };
        let found = (separated && !(repetition.operator == '?' && count == 1))
            .then(|| match_flat(&repetition.elements, call, next, &stops))
            .flatten()
            .filter(|(end, _)| *end > next);
        let Some((end, found_bindings)) = found else {
            break;
        };
        (position, count) = (end, count + 1);
        bindings.extend(found_bindings);
    }
    assert!(position <= call.len(), "repeats stay inside the call");
    (repetition.operator != '+' || count > 0).then_some((position, bindings))
}

/// The bindings of `call` if it matches all of the matcher's `parts`.
fn match_matcher(parts: &[Part], call: &[Flat]) -> Option<Vec<Binding>> {
    let mut position = 0;
    let mut bindings = Vec::new();
    for (index, part) in parts.iter().enumerate() {
        let stops = next_literals(parts, index);
        position = match part {
            Part::Repetition(repetition) => {
                let (end, found) = repeat(repetition, call, position, &stops)?;
                bindings.extend(found);
                end
            }
            Part::Element(element) => {
                let (end, found) = match_element(element, call, position, &stops)?;
                bindings.extend(found);
                end
            }
        };
    }
    assert!(position <= call.len(), "matching stays inside the call");
    (position == call.len()).then_some(bindings)
}

/// What a group of a body holds, which decides where a `$name: T` declares a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Context {
    /// Code, where a name is declared only after a keyword.
    Code,
    /// A `struct` or `union`'s named fields.
    Fields,
    /// An `enum`'s variants.
    Variants,
    /// A function's parameters.
    Parameters,
}

/// A group of a body that the scan is in.
#[derive(Clone)]
struct Level {
    /// What the group holds.
    context: Context,
    /// The last of `fn`, `struct`, `union` and `enum` in the group since its last item ended,
    /// or `match` until its arms' braces close: the brace group after it holds its arms.
    keyword: Option<String>,
    /// The group's delimiter; `None` for a repetition `$( .. )`, which belongs to its group.
    delimiter: Option<Delimiter>,
    /// Whether the scan is between the `|`s of a closure's parameters.
    closure: bool,
    /// The depth of `<` .. `>` in a closure's parameters, such as `|m: Map<K, V>|`, where a `,`
    /// separates generic arguments and not parameters; 0 outside a closure's parameters.
    closure_angles: u32,
    /// The depth of `<` .. `>` in a generic parameter list ([`opens_generics`]), 0 outside one.
    generics: u32,
    /// Whether the group's item started with `use`, or the group is a brace group of one.
    in_use: bool,
    /// Whether the group holds a `match`'s arms.
    arms: bool,
}

impl Level {
    /// The level of the group with `delimiter` that opens at `index` of `body`, inside this
    /// one: a repetition `$( .. )` belongs to this group and keeps its state. The first brace
    /// group after a `match` holds its arms.
    fn opened(&self, body: &[Flat], index: usize, delimiter: Delimiter) -> Self {
        assert!(matches!(body.get(index), Some(Flat::Open(_))), "a group opens at `index`");
        let repeated =
            index.checked_sub(1).is_some_and(|previous| is_flat_punct(body.get(previous), '$'));
        if repeated {
            return Self { delimiter: None, ..self.clone() };
        }
        let arms = self.keyword.as_deref() == Some("match") && delimiter == Delimiter::Brace;
        let context = group_context(delimiter, self.keyword.as_deref(), self.context);
        Self {
            context,
            keyword: None,
            delimiter: Some(delimiter),
            closure: false,
            closure_angles: 0,
            generics: 0,
            in_use: self.in_use && opens_use_tree(body, index),
            arms,
        }
    }

    /// The scan's state after the token at `index` of `body`: a closure's parameters open at a
    /// `|` that a `|` follows in the group ([`closes_in_group`]) and close at that `|`, with
    /// the depth of `<` .. `>` in them, a generic parameter list at a `<` or a `>`, a `use` item at
    /// `use` (not a precise capture `use<..>`) or `;`, and a `match`, whose arms the next brace
    /// group holds.
    fn read(&mut self, body: &[Flat], index: usize) {
        let item = body.get(index);
        assert!(matches!(item, Some(Flat::Token(_))), "the scan reads a token at `index`");
        if is_flat_punct(item, '|') {
            let previous = index.checked_sub(1).and_then(|before| body.get(before));
            // A `|` that starts an arm's pattern is its leading bar, not a closure's.
            let leads_arm = self.arms
                && (matches!(previous, Some(Flat::Open(_))) || is_flat_punct(previous, ','));
            self.closure = !self.closure
                && !leads_arm
                && opens_flat_closure(previous)
                && closes_in_group(body, index);
        }
        self.closure_angles =
            if self.closure { angle_depth(body, index, self.closure_angles) } else { 0 };
        self.generics = if self.generics > 0 {
            angle_depth(body, index, self.generics)
        } else {
            u32::from(is_flat_punct(item, '<') && opens_generics(body, index))
        };
        match text(item).as_deref() {
            Some("use") => self.in_use = !is_flat_punct(body.get(index + 1), '<'),
            Some("match") => self.keyword = Some("match".to_owned()),
            Some(";") => self.in_use = false,
            Some(_) | None => {}
        }
    }
}

/// True if a `|` after `previous` opens a closure's parameters, as [`opens_closure`] reads a
/// token tree: it starts its group or follows `move` or punctuation other than `|`.
fn opens_flat_closure(previous: Option<&Flat>) -> bool {
    match previous {
        None | Some(Flat::Open(_)) => true,
        Some(Flat::Close) => false,
        Some(Flat::Token(token)) => opens_closure(Some(token)),
    }
}

/// True if a `|` follows the `|` at `index` of `body` in its group, before the group, or the
/// repetition `$( .. )` it is in, ends: a closure's parameters close there. A `|` with none
/// after it, such as the `|` of `0 $(| $flag)*`, is a binary or.
fn closes_in_group(body: &[Flat], index: usize) -> bool {
    assert!(is_flat_punct(body.get(index), '|'), "a closure's parameters open at `|`");
    let mut depth = 0_u32;
    for item in body.iter().skip(index + 1) {
        match item {
            Flat::Open(_) => depth += 1,
            Flat::Close if depth == 0 => return false,
            Flat::Close => depth -= 1,
            Flat::Token(_) if depth == 0 && is_flat_punct(Some(item), '|') => return true,
            Flat::Token(_) => {}
        }
    }
    false
}

/// True if the `<` at `index` of `body` opens a generic parameter list: after `impl`, or after
/// the name, or the `$name`, that follows `fn`, `struct`, `enum`, `union`, `trait` or `type`.
fn opens_generics(body: &[Flat], index: usize) -> bool {
    let before = |back: usize| index.checked_sub(back).and_then(|position| body.get(position));
    assert!(is_flat_punct(body.get(index), '<'), "a generic parameter list opens at `<`");
    if text(before(1)).as_deref() == Some("impl") {
        return true;
    }
    let named = matches!(before(1), Some(Flat::Token(TokenTree::Ident(_))));
    let keyword_back = if is_flat_punct(before(2), '$') { 3 } else { 2 };
    let keyword = text(before(keyword_back));
    named
        && matches!(keyword.as_deref(), Some("fn" | "struct" | "enum" | "union" | "trait" | "type"))
}

/// The `$name`s that `body` declares a name with, and where, in the order they come, each
/// with whether it is a `match` arm's whole pattern ([`arm_at`]).
fn declaring_sites(body: &[Flat]) -> Vec<(String, Site, bool)> {
    let mut sites = Vec::new();
    let mut levels = vec![Level {
        context: Context::Code,
        keyword: None,
        delimiter: None,
        closure: false,
        closure_angles: 0,
        generics: 0,
        in_use: false,
        arms: false,
    }];
    for (index, item) in body.iter().enumerate() {
        let Some(level) = levels.last_mut() else {
            break;
        };
        match item {
            Flat::Open(delimiter) => {
                let opened = level.opened(body, index, *delimiter);
                levels.push(opened);
            }
            Flat::Close => {
                let closed = levels.pop().expect("a group's end closes the level it opened");
                if let (Some(Delimiter::Brace), Some(parent)) =
                    (closed.delimiter, levels.last_mut())
                {
                    parent.keyword = None;
                }
            }
            Flat::Token(_) => {
                let word = text(Some(item));
                match word.as_deref() {
                    Some("fn" | "struct" | "union" | "enum") => level.keyword.clone_from(&word),
                    Some(";") => level.keyword = None,
                    Some(_) | None => {}
                }
                level.read(body, index);
                if is_flat_punct(Some(item), '$')
                    && let Some(Flat::Token(TokenTree::Ident(name))) = body.get(index + 1)
                    && let Some(site) = site_at(body, index, level)
                {
                    sites.push((name.to_string(), site, arm_at(body, index, level)));
                }
            }
        }
    }
    assert!(!levels.is_empty(), "the body's own level stays open");
    sites
}

/// What a group with `delimiter` holds, after the item `keyword` of its level, a group of
/// `outer`: a variant's braces hold named fields.
fn group_context(delimiter: Delimiter, keyword: Option<&str>, outer: Context) -> Context {
    match (delimiter, keyword) {
        (Delimiter::Brace, Some("struct" | "union")) => Context::Fields,
        (Delimiter::Brace, Some("enum")) => Context::Variants,
        (Delimiter::Brace, None) if outer == Context::Variants => Context::Fields,
        (Delimiter::Parenthesis, Some("fn")) => Context::Parameters,
        (Delimiter::Parenthesis | Delimiter::Brace | Delimiter::Bracket | Delimiter::None, _) => {
            Context::Code
        }
    }
}

/// Whether the group that opens at `index` of `body`, in a `use` item, is a brace group of its
/// tree, `a::{..}` or `use {..}`, and not a block after a precise capture such as `use<'a>`.
fn opens_use_tree(body: &[Flat], index: usize) -> bool {
    let previous = index.checked_sub(1).and_then(|before| body.get(before));
    assert!(matches!(body.get(index), Some(Flat::Open(_))), "a group opens at `index`");
    matches!(body.get(index), Some(Flat::Open(Delimiter::Brace)))
        && (is_flat_punct(previous, ':') || text(previous).as_deref() == Some("use"))
}

/// Whether `=>` starts at `index` of `body`.
fn is_fat_arrow(body: &[Flat], index: usize) -> bool {
    let joined = matches!(body.get(index), Some(Flat::Token(TokenTree::Punct(equals)))
        if equals.as_char() == '=' && equals.spacing() == Spacing::Joint);
    joined && is_flat_punct(body.get(index + 1), '>')
}

/// Whether the `$name` whose `$` is at `index` of `body`, in the group `level`, is a `match`
/// arm's whole pattern (`$name =>`, `ref $name if ..`, `A | $name =>`), in the arms of a
/// `match`, where a name that starts with an upper-case letter is a constant or a unit variant
/// that the arm matches, as [`super::naming`] reads a pattern.
fn arm_at(body: &[Flat], index: usize, level: &Level) -> bool {
    let before = |back: usize| index.checked_sub(back).and_then(|position| body.get(position));
    let marked = matches!(text(before(1)).as_deref(), Some("mut" | "ref"));
    let lead = if marked { before(2) } else { before(1) };
    let starts_arm = matches!(lead, None | Some(Flat::Open(_) | Flat::Close))
        || is_flat_punct(lead, ',')
        || is_flat_punct(lead, '|');
    let next = body.get(index + 2);
    let ends_arm = is_fat_arrow(body, index + 2) || text(next).as_deref() == Some("if");
    assert!(is_flat_punct(body.get(index), '$'), "an arm's `$name` starts at a `$`");
    level.arms && !level.closure && starts_arm && ends_arm
}

/// Where the `$name` whose `$` is at `index` of `body`, in the group `level`, declares a name
/// as a pattern does: a closure's parameter (`|$name|`, `|a, $name: T|`) or a `match` arm's
/// pattern (`$name =>`, `$name if`), after `mut` or `ref` too; a generic parameter
/// (`<$t>`, `<A, $t: Bound>`); or a `use` rename (`use a as $n`).
fn pattern_site_at(body: &[Flat], index: usize, level: &Level) -> Option<Site> {
    let before = |back: usize| index.checked_sub(back).and_then(|position| body.get(position));
    let marked = matches!(text(before(1)).as_deref(), Some("mut" | "ref"));
    let lead = if marked { before(2) } else { before(1) };
    let keyword = text(lead);
    // A `$name` that starts a repetition `$( .. )` follows what comes before it.
    let opens_repeat = matches!(lead, Some(Flat::Open(_))) && level.delimiter.is_none();
    let separated = keyword.as_deref() == Some(",") || opens_repeat;
    let next = body.get(index + 2);
    let typed = matches!(next, Some(Flat::Token(TokenTree::Punct(colon)))
        if colon.as_char() == ':' && colon.spacing() == Spacing::Alone);
    // A parameter ends at its type, the next parameter or the closing `|`, or with the
    // repetition `$( .. )` that it ends.
    let ends_repeat = matches!(next, Some(Flat::Close)) && level.delimiter.is_none();
    let ends_parameter =
        typed || is_flat_punct(next, ',') || is_flat_punct(next, '|') || ends_repeat;
    assert!(index + 1 < body.len(), "a `$name` has its name after the `$`");
    // A `,` inside `<` .. `>`, as in `|m: Map<K, $v>|`, separates generic arguments.
    let parameter = level.closure
        && level.closure_angles == 0
        && (keyword.as_deref() == Some("|") || separated);
    let binds = (parameter && ends_parameter) || arm_at(body, index, level);
    let generic = level.generics == 1 && (keyword.as_deref() == Some("<") || separated);
    let renamed = level.in_use && keyword.as_deref() == Some("as");
    if binds {
        Some(Site::Binding)
    } else if !marked && (generic || renamed) {
        Some(Site::Other)
    } else {
        None
    }
}

/// Where the `$name` whose `$` is at `index` of `body`, in the group `level`, declares a
/// name, if it does: after a keyword, in a group of fields, parameters or variants, or where
/// [`pattern_site_at`] reads it.
fn site_at(body: &[Flat], index: usize, level: &Level) -> Option<Site> {
    let context = level.context;
    let before = |back: usize| index.checked_sub(back).and_then(|position| body.get(position));
    let previous = text(before(1));
    let (keyword, ahead) = match previous.as_deref() {
        Some("mut" | "ref") => (text(before(2)), before(3)),
        Some(_) | None => (previous.clone(), before(2)),
    };
    let typed = matches!(body.get(index + 2), Some(Flat::Token(TokenTree::Punct(colon)))
        if colon.as_char() == ':' && colon.spacing() == Spacing::Alone);
    // `*const $t` and `'static $t` name a type, also in a bound such as `*const $t: Send`.
    let in_type = is_flat_punct(ahead, '*') || is_flat_punct(ahead, '\'');
    let declared = match keyword.as_deref() {
        Some("fn") => Some(Site::Function),
        Some("const" | "static") if typed && !in_type => Some(Site::Constant),
        Some("let") => Some(Site::Binding),
        Some("for") if text(body.get(index + 2)).as_deref() == Some("in") => Some(Site::Binding),
        Some("struct" | "enum" | "union" | "trait" | "type" | "mod") => Some(Site::Other),
        Some(_) | None => None,
    };
    if declared.is_some() {
        return declared;
    }
    let starts_variant = matches!(before(1), None | Some(Flat::Open(_) | Flat::Close))
        || previous.as_deref() == Some(",");
    let grouped = match context {
        Context::Fields if typed => Some(Site::Field),
        Context::Parameters if typed => Some(Site::Binding),
        Context::Variants if starts_variant => Some(Site::Other),
        Context::Code | Context::Fields | Context::Parameters | Context::Variants => None,
    };
    assert!(is_flat_punct(body.get(index), '$'), "a site is read at a `$`");
    grouped.or_else(|| pattern_site_at(body, index, level))
}
