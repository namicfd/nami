//! The report lists that a dispatch call may extend: where an existing function of the base
//! collects the reports it returns or records, and does nothing else with them.
//!
//! `place.extend(call)` adds to whatever `place` is. On an allow-list or an exemption set it
//! loosens the rule that reads it: `names.extend(vendored(&root))` in `workspace_crates` would
//! let a nami crate depend on any crate it names. And on a list that the base later sorts and
//! dedups, or filters, the new reports can remove existing ones. So the place must be a list
//! of reports, read from the base's source with `syn`, to which the base only adds:
//!
//! - `Violation` is the crate's own type: the file imports it without a rename, or declares it, and
//!   no import renames anything to it;
//! - the place is a parameter of type `&mut Vec<Violation>`; a field `self.name` declared
//!   `Vec<Violation>` in the method's own type; a local declared `let name: Vec<Violation> = ..`,
//!   or `let name = ..` in a function that returns `Vec<Violation>` and ends in `name`; or a field
//!   `local.name` of that type, where `local` is a struct literal of a type of the file;
//! - every other use of the place in the base function is the receiver of `push` or `extend`, or
//!   the value returned, as the final expression or a field of a struct literal that is the final
//!   expression (`Report { violations: visitor.violations }`); a local must be returned;
//! - for a field, every field access (`Expr::Field`) of a field of that name anywhere in the file
//!   outside its tests is such a use too;
//! - no macro in the base function, or for a field in the file, mentions the place.
//!
//! Any `retain`, `dedup`, `sort`, `clear`, `truncate`, `drain`, `filter`, indexing or `&mut`
//! borrow of it that these see makes it no report list, and the dispatch call an edit; so does
//! a place whose type cannot be read so.
//!
//! **What this does not prove.** The proof is per function, and for fields it sees field
//! accesses only. It does not follow a field taken apart by a pattern (`let Self { violations,
//! .. } = self`, or in a parameter), a `&mut Vec<Violation>` parameter into its callers, or a
//! returned list into the function that receives it. A base that post-processed a report list
//! there would pass. Only post-processing that depends on the other reports can hide one
//! (`dedup`, `truncate`, a branch on `len()`); no base in the rule paths does it today: its
//! callers sort stably or filter by rule id. A base that starts to is a reviewed edit.

use std::collections::BTreeSet;

use proc_macro2::{TokenStream, TokenTree};
use syn::visit;
use syn::visit::Visit;

/// The type of a report: a list of these is a report list.
const REPORT: &str = "Violation";

/// The methods that only add to a list.
const APPENDS: [&str; 2] = ["push", "extend"];

/// The report lists of a base function, as dotted places.
///
/// The function is `signature` and `block`, a method of the type named `owner` or a free
/// function, in the base file `file`; the places are such as `violations`, `self.violations`
/// and `visitor.violations`.
#[must_use]
pub fn report_lists(
    signature: &syn::Signature,
    block: &syn::Block,
    owner: Option<&str>,
    file: &syn::File,
) -> BTreeSet<String> {
    let mut lists = BTreeSet::new();
    if !is_own_report_type(file) {
        return lists;
    }
    for input in &signature.inputs {
        if let syn::FnArg::Typed(typed) = input
            && let syn::Pat::Ident(binding) = &*typed.pat
            && is_mut_report_list(&typed.ty)
            && only_appended(block, &binding.ident.to_string(), Return::Optional)
        {
            let _new = lists.insert(binding.ident.to_string());
        }
    }
    if let Some(owner_type) = owner
        && signature.receiver().is_some()
    {
        for field in report_fields(owner_type, file) {
            let place = format!("self.{field}");
            if only_appended(block, &place, Return::Optional) && field_only_appended(file, &field) {
                let _new = lists.insert(place);
            }
        }
    }
    let returns_list =
        matches!(&signature.output, syn::ReturnType::Type(_, written) if is_report_list(written));
    let tail = tail_of(block).and_then(place_name).filter(|_| returns_list);
    for statement in &block.stmts {
        let syn::Stmt::Local(local) = statement else {
            continue;
        };
        for (place, field) in local_lists(local, file, tail.as_deref()) {
            let fields_hold = field.is_none_or(|name| field_only_appended(file, &name));
            if only_appended(block, &place, Return::Required) && fields_hold {
                let _new = lists.insert(place);
            }
        }
    }
    lists
}

/// The parameters of `signature` that a dispatch call at the top level of `block` may pass.
///
/// They are passed as they are: bound by a plain name, without `mut`, `ref` or a subpattern, to
/// a shared reference `&T`, and never bound again in `block` nor mentioned by a macro there.
/// Such a name holds a shared reference wherever it is read, as `&place` would: an honest
/// `trailing_space(path, &lines)` in `text::check`, where `&path` is a needless borrow, passes.
#[must_use]
pub fn shared_parameters(signature: &syn::Signature, block: &syn::Block) -> BTreeSet<String> {
    let mut shared = BTreeSet::new();
    for input in &signature.inputs {
        if let syn::FnArg::Typed(typed) = input
            && let syn::Pat::Ident(binding) = &*typed.pat
            && binding.by_ref.is_none()
            && binding.mutability.is_none()
            && binding.subpat.is_none()
            && let syn::Type::Reference(reference) = &*typed.ty
            && reference.mutability.is_none()
        {
            let name = binding.ident.to_string();
            let mut bindings = Bindings { name: &name, found: false };
            bindings.visit_block(block);
            if !bindings.found && !macro_mentions_in(block, &[&name]) {
                let _new = shared.insert(name);
            }
        }
    }
    shared
}

/// Finds a pattern that binds `name`, at any depth.
struct Bindings<'n> {
    /// The parameter's name; a pattern that binds it again makes the parameter not shared.
    name: &'n str,
    /// True once a pattern binds `name`.
    found: bool,
}

impl<'ast> Visit<'ast> for Bindings<'_> {
    fn visit_pat_ident(&mut self, node: &'ast syn::PatIdent) {
        self.found |= node.ident == self.name;
        visit::visit_pat_ident(self, node);
    }
}

/// True if `Violation` is the crate's own type in `file`: imported without a rename or
/// declared there, and nothing renamed to it.
fn is_own_report_type(file: &syn::File) -> bool {
    let mut named = false;
    for item in &file.items {
        if let syn::Item::Struct(declared) = item {
            named |= declared.ident == REPORT;
        }
        let syn::Item::Use(import) = item else {
            continue;
        };
        let mut pending = vec![&import.tree];
        for _ in 0..super::TOKENS_MAX {
            let Some(tree) = pending.pop() else {
                break;
            };
            match tree {
                syn::UseTree::Name(name) => named |= name.ident == REPORT,
                syn::UseTree::Rename(rename) if rename.rename == REPORT => return false,
                syn::UseTree::Path(path) => pending.push(&path.tree),
                syn::UseTree::Group(group) => pending.extend(group.items.iter()),
                syn::UseTree::Rename(_) | syn::UseTree::Glob(_) => {}
            }
        }
    }
    named
}

/// The places that `local` declares and that may be report lists, each with the field it is,
/// if it is a field: a typed binding, or an untyped one named `returned_tail`, the final
/// expression of a function returning a report list; and the report fields of a struct
/// literal of a type of `file`.
fn local_lists(
    local: &syn::Local,
    file: &syn::File,
    returned_tail: Option<&str>,
) -> Vec<(String, Option<String>)> {
    let Some((ident, declared)) = binding(&local.pat) else {
        return Vec::new();
    };
    let name = ident.to_string();
    if declared.is_some_and(is_report_list)
        || (declared.is_none() && returned_tail == Some(name.as_str()))
    {
        return vec![(name, None)];
    }
    let Some(init) = &local.init else {
        return Vec::new();
    };
    let syn::Expr::Struct(literal) = &*init.expr else {
        return Vec::new();
    };
    let Some(type_name) = literal.path.get_ident() else {
        return Vec::new();
    };
    report_fields(&type_name.to_string(), file)
        .into_iter()
        .map(|field| (format!("{name}.{field}"), Some(field)))
        .collect()
}

/// The name a `let` pattern binds, and its declared type if it has one: `name` or
/// `name: Type`, with or without `mut`. `None` for any other pattern.
fn binding(pattern: &syn::Pat) -> Option<(&syn::Ident, Option<&syn::Type>)> {
    if let syn::Pat::Ident(binding) = pattern {
        return Some((&binding.ident, None));
    }
    let syn::Pat::Type(typed) = pattern else {
        return None;
    };
    let syn::Pat::Ident(binding) = &*typed.pat else {
        return None;
    };
    Some((&binding.ident, Some(&*typed.ty)))
}

/// The fields of type `Vec<Violation>` of the struct `owner` declared in `file`.
fn report_fields(owner: &str, file: &syn::File) -> Vec<String> {
    let found = file.items.iter().find_map(|item| {
        let syn::Item::Struct(declared) = item else {
            return None;
        };
        (declared.ident == owner).then_some(declared)
    });
    let Some(declared) = found else {
        return Vec::new();
    };
    declared
        .fields
        .iter()
        .filter(|field| is_report_list(&field.ty))
        .filter_map(|field| field.ident.as_ref().map(ToString::to_string))
        .collect()
}

/// True for exactly `Vec<Violation>`.
#[must_use]
pub fn is_report_list(written: &syn::Type) -> bool {
    let syn::Type::Path(path) = written else {
        return false;
    };
    let [segment] = path.path.segments.iter().collect::<Vec<_>>()[..] else {
        return false;
    };
    let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return false;
    };
    let [syn::GenericArgument::Type(syn::Type::Path(item))] =
        arguments.args.iter().collect::<Vec<_>>()[..]
    else {
        return false;
    };
    // A qualified type is refused too: syn gives `<T>::Vec` a leading `::`, `<T as Trait>::Vec`
    // two segments, and a qualified item a path that is no plain ident.
    let plain = path.path.leading_colon.is_none();
    plain && segment.ident == "Vec" && item.path.is_ident(REPORT)
}

/// True for exactly `&mut Vec<Violation>`.
fn is_mut_report_list(written: &syn::Type) -> bool {
    matches!(written, syn::Type::Reference(reference)
        if reference.mutability.is_some() && is_report_list(&reference.elem))
}

/// The final expression of `block`, which the function returns.
fn tail_of(block: &syn::Block) -> Option<&syn::Expr> {
    let Some(syn::Stmt::Expr(tail, None)) = block.stmts.last() else {
        return None;
    };
    Some(tail)
}

/// How many times the final expression of `block` returns a value that `matches`: as the
/// expression itself, or as a field value of a struct literal that is the expression.
fn returned(block: &syn::Block, matches: &dyn Fn(&syn::Expr) -> bool) -> usize {
    let Some(tail) = tail_of(block) else {
        return 0;
    };
    if matches(tail) {
        return 1;
    }
    let syn::Expr::Struct(literal) = tail else {
        return 0;
    };
    literal.fields.iter().filter(|field| matches(&field.expr)).count()
}

/// Whether [`only_appended`] requires the place to be returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Return {
    /// The place may be returned, or not.
    Optional,
    /// The place must be returned.
    Required,
}

/// True if every use of `place` in `block` is the receiver of `push` or `extend`, or a value
/// returned; if `must_return` says so, the place is returned too; and no macro in `block`
/// mentions it.
fn only_appended(block: &syn::Block, place: &str, must_return: Return) -> bool {
    let is_place = |expression: &syn::Expr| place_name(expression).as_deref() == Some(place);
    let mut uses = Uses { matches: &is_place, all: 0, appended: 0 };
    uses.visit_block(block);
    let segments: Vec<&str> = place.split('.').collect();
    let mentioned = macro_mentions_in(block, &segments);
    let returned = returned(block, &is_place);
    let accounted = uses.all == uses.appended + returned;
    accounted && !mentioned && (must_return == Return::Optional || returned > 0)
}

/// True if every access of a field named `field` outside the test module of `file` is the
/// receiver of `push` or `extend`, or a value its function returns, and no macro there
/// mentions `.field`: so no method of the type, nor any function that is handed a value of it,
/// does anything else with the list.
fn field_only_appended(file: &syn::File, field: &str) -> bool {
    let is_field = |expression: &syn::Expr| {
        matches!(expression, syn::Expr::Field(access)
            if matches!(&access.member, syn::Member::Named(name) if name == field))
    };
    let mut uses = Uses { matches: &is_field, all: 0, appended: 0 };
    let mut returned_count = 0;
    let mut mentioned = false;
    for item in &file.items {
        if matches!(item, syn::Item::Mod(module) if super::dialect::is_test_module(module)) {
            continue;
        }
        uses.visit_item(item);
        for block in function_blocks(item) {
            returned_count += returned(block, &is_field);
        }
        mentioned |= macro_mentions_item(item, &["", field]);
    }
    uses.all == uses.appended + returned_count && !mentioned
}

/// The bodies of the functions that `item` is or holds as `impl` members.
fn function_blocks(item: &syn::Item) -> Vec<&syn::Block> {
    if let syn::Item::Fn(function) = item {
        return vec![&function.block];
    }
    let syn::Item::Impl(block) = item else {
        return Vec::new();
    };
    block
        .items
        .iter()
        .filter_map(|member| {
            let syn::ImplItem::Fn(method) = member else {
                return None;
            };
            Some(&method.block)
        })
        .collect()
}

/// Counts the uses of a place, and how many of them receive `push` or `extend`.
struct Uses<'m> {
    /// True for an expression that is the place.
    matches: &'m dyn Fn(&syn::Expr) -> bool,
    /// How many expressions are the place.
    all: usize,
    /// How many of them are the receiver of `push` or `extend`.
    appended: usize,
}

impl<'ast> Visit<'ast> for Uses<'_> {
    fn visit_expr(&mut self, node: &'ast syn::Expr) {
        if (self.matches)(node) {
            self.all += 1;
        }
        if let syn::Expr::MethodCall(call) = node
            && APPENDS.iter().any(|append| call.method == append)
            && (self.matches)(&call.receiver)
        {
            self.appended += 1;
        }
        visit::visit_expr(self, node);
    }
}

/// True if a macro in `block` mentions the place `segments`, such as `violations` or
/// `self.violations`.
fn macro_mentions_in(block: &syn::Block, segments: &[&str]) -> bool {
    let mut finder = Mentions { segments, found: false };
    finder.visit_block(block);
    finder.found
}

/// True if a macro in `item` mentions the dotted `segments`; an empty first segment matches
/// any name, so `["", "violations"]` finds any `x.violations`.
fn macro_mentions_item(item: &syn::Item, segments: &[&str]) -> bool {
    let mut finder = Mentions { segments, found: false };
    finder.visit_item(item);
    finder.found
}

/// Finds a mention of a dotted place in the tokens of a macro.
struct Mentions<'s> {
    /// The place's names, outermost first; an empty first one matches any name.
    segments: &'s [&'s str],
    /// True once a macro mentions the place.
    found: bool,
}

impl<'ast> Visit<'ast> for Mentions<'_> {
    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        self.found |= mentions(node.tokens.clone(), self.segments);
    }
}

/// True if `stream` holds the names of `segments` joined by `.`, at any depth.
fn mentions(stream: TokenStream, segments: &[&str]) -> bool {
    let mut pending: Vec<Vec<TokenTree>> = vec![stream.into_iter().collect()];
    let width = segments.len() * 2 - 1;
    for _ in 0..super::TOKENS_MAX {
        let Some(sequence) = pending.pop() else {
            return false;
        };
        let found = sequence.windows(width).any(|window| {
            window.iter().enumerate().all(|(index, tree)| match (index.rem_euclid(2), tree) {
                (0, TokenTree::Ident(name)) => {
                    let wanted = segments.get(index.div_euclid(2)).copied().unwrap_or_default();
                    wanted.is_empty() || name == wanted
                }
                (1, TokenTree::Punct(dot)) => dot.as_char() == '.',
                _ => false,
            })
        });
        if found {
            return true;
        }
        pending.extend(sequence.into_iter().filter_map(|tree| match tree {
            TokenTree::Group(group) => Some(group.stream().into_iter().collect()),
            TokenTree::Ident(_) | TokenTree::Punct(_) | TokenTree::Literal(_) => None,
        }));
    }
    panic!("a macro has more than {} token sequences", super::TOKENS_MAX);
}

/// A path of one name, or a chain of named fields on one, as dotted text: `violations`,
/// `self.violations`, `visitor.violations`. `None` for any other expression.
#[must_use]
pub fn place_name(expression: &syn::Expr) -> Option<String> {
    place_name_within(expression, super::TOKENS_MAX)
}

/// [`place_name`] of a chain of at most `max` names: `None` for a longer one.
fn place_name_within(expression: &syn::Expr, max: u32) -> Option<String> {
    assert!(max > 0, "a place has at least one name");
    let mut fields = Vec::new();
    let mut current = expression;
    for _ in 0..max {
        if let syn::Expr::Path(path) = current {
            // A qualified path (`<A>::c`, `<A as B>::c`) has a leading `::` or two segments, so
            // `get_ident` refuses it.
            if !path.attrs.is_empty() {
                return None;
            }
            fields.push(path.path.get_ident()?.to_string());
            fields.reverse();
            return Some(fields.join("."));
        }
        let syn::Expr::Field(field) = current else {
            return None;
        };
        let syn::Member::Named(name) = &field.member else {
            return None;
        };
        if !field.attrs.is_empty() {
            return None;
        }
        fields.push(name.to_string());
        current = &field.base;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{is_report_list, place_name_within};

    // Goal: a chain of as many names as the bound is read, and a longer one is no place.
    #[test]
    fn a_place_is_bounded_by_its_names() {
        let expression = |text: &str| syn::parse_str::<syn::Expr>(text).expect("an expression");
        assert_eq!(place_name_within(&expression("a.b"), 2).as_deref(), Some("a.b"));
        assert_eq!(place_name_within(&expression("a.b.c"), 2), None);
    }

    // Goal: exactly `Vec<Violation>` is a report list. A `Vec` of references, tuples or arrays
    // of reports, or of another type, another or a longer path, a qualified or rooted one, a
    // second argument, no argument, and a reference to the list are not.
    #[test]
    fn only_a_vec_of_violations_is_a_report_list() {
        let written = |text: &str| syn::parse_str::<syn::Type>(text).expect(text);
        assert!(is_report_list(&written("Vec<Violation>")), "the report list");
        let others = [
            "Vec<&Violation>",
            "Vec<(Violation,)>",
            "Vec<[Violation; 2]>",
            "Vec<'a>",
            "Vec<Report>",
            "Vec<report::Violation>",
            "Vec<<T as Trait>::Violation>",
            "Vec<<T>::Violation>",
            "Option<Violation>",
            "std::vec::Vec<Violation>",
            "::Vec<Violation>",
            "<T as Trait>::Vec<Violation>",
            "<T>::Vec<Violation>",
            "Vec<Violation, Global>",
            "Vec",
            "&Vec<Violation>",
        ];
        for other in others {
            assert!(!is_report_list(&written(other)), "{other} is no report list");
        }
    }
}
