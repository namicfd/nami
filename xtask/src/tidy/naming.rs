//! The naming rules (`abbreviation`, `qualifier-last`, `callbacks-last`) parse a macro call's
//! tokens, or each `macro_rules!` arm's body, as items, expressions or statements.
//! `abbreviation` and `qualifier-last` also read an arm's body that parses as none of these as
//! named fields (`pub $name: u32,`), match arms or parameters; `callbacks-last` does not check
//! such a parameter list. Known limit: a body that parses as none of these either is not read
//! and not reported, since reporting it would fire on ordinary macros. A call of a
//! `macro_rules!` macro defined before it in the file declares the names that it passes to the
//! body to declare (`make_fn!(tmp)` with `fn $name() {}`), read by [`super::tokens::passed_names`].
//! A call of a macro defined elsewhere, and the other limits in that module's doc, pass no
//! names. For a macro whose body declares a name with a `$name`, `abbreviation` reports them
//! instead of reading the names as uses: a call that matches none of the arms as tidy reads
//! them, and `#[macro_export]`, a `use` of the macro, or a module in another file, after the
//! macro or under `#[macro_use]` (either attribute also through `cfg_attr`), any of which lets it
//! be called from another file or through a path. A call inside a `macro_rules!` arm body is
//! read from the body rewritten as plain Rust, as a recursive `m!($($rest)*)` is read as
//! `m!(rest)`, so a call there that matches no arm is not reported. Known limits, not reported: a
//! call that tidy matches to another arm than the one rustc expands is read by that arm; a matched
//! call whose fragment other than `pat` holds more than one identifier binds no name, nor does a
//! `pat` whose pattern the body does not bind as a pattern (`mut tmp` for `fn $name`); a `$name`
//! at a site that [`super::macro_match`]'s `site_at` does not list declares none; and a call
//! of a macro from outside the workspace, whose body tidy does not see, passes no names
//! (ADR-20261204-1501, point 4).
//!
//! The walk goes through `syn::visit` under the tooling exception that [`super::rust_source`]
//! states. `callbacks-last` reads a parameter's type through the file's type aliases, which
//! [`tokens::AliasFinder`] collects, in a bounded loop ([`is_callback`]).
//!
//! The workspace rule `callbacks-last-imported` ([`imported_callbacks`]) walks a file again with
//! the aliases of its crate, which other files declare, and reports the parameter lists that
//! break `callbacks-last` only through them. Its crates and their module paths come from the
//! `mod` chains that [`super::workspace::crate_modules`] follows.

use std::collections::{BTreeMap, btree_map};
use std::path::{Path, PathBuf};
use std::{fs, io, mem, slice};

use proc_macro2::{Ident, TokenTree};
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::token::{Comma, If};
use syn::visit::{self, Visit};
use syn::{Block, Expr, Signature};

use super::rust_source::{BindingCollector, conditionally_applied, has_attribute, line_of};
use super::tokens::{
    self, ArrowArm, MACRO_TOKENS_MAX, arrow_arms, match_arms, visibility_fragments,
    without_metavariables,
};
use super::{Scope, Violation};

/// The abbreviations that `TIGER_STYLE.md`, Naming, forbids, each with what to write instead;
/// an empty replacement marks a vague word, for which the message asks what the value holds.
/// `abbreviation` alone reports them, as segments of any name the code declares: clippy's
/// `disallowed_names` would also report a whole name that a trait chose, such as `buf` in
/// `io::Write::write`, which an implementation may keep (ADR-20261204-1501, point 3).
const ABBREVIATIONS: [(&str, &str); 15] = [
    ("buf", "buffer"),
    ("cfg", "configuration"),
    ("cnt", "count"),
    ("ctx", "context"),
    ("data", ""),
    ("dst", "target"),
    ("idx", "index"),
    ("info", ""),
    ("ptr", "pointer"),
    ("res", "result"),
    ("ret", "result"),
    ("src", "source"),
    ("temp", "temporary"),
    ("tmp", "temporary"),
    ("val", "value"),
];

/// The qualifiers that go last in a name, not first (`TIGER_STYLE.md`, Naming), each with the
/// suffix that the rewritten name ends in. `maximum`, `minimum` and `number_of` are the full
/// spellings of `max`, `min` and `num`.
const QUALIFIERS: [(&str, &str); 11] = [
    ("count", "count"),
    ("first", "first"),
    ("last", "last"),
    ("max", "max"),
    ("maximum", "max"),
    ("min", "min"),
    ("minimum", "min"),
    ("n", "count"),
    ("num", "count"),
    ("number_of", "count"),
    ("total", "total"),
];

/// What kind of item a declared name names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NameKind {
    /// A binding or a parameter: `let`, closure, `match`, `for` and function parameters.
    Binding,
    /// A named field of a struct, an enum variant or a union.
    Field,
    /// A function or a method.
    Function,
    /// A `const` or a `static`.
    Constant,
    /// A type, trait, variant, module, generic parameter or `use` rename.
    Other,
}

/// Who chose a declared name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chooser {
    /// The code that declares it.
    Code,
    /// A trait: a method, constant or type of an `impl Trait for Type` block, or one of its
    /// methods' parameters whose name the trait dictates (ADR-20261202-2241).
    Trait,
    /// A `#[test]` function's own name, which is a sentence.
    Test,
}

/// A name that the code declares, with what it names and who chose it.
struct DeclaredName {
    /// The name, whose span is where reports go.
    ident: Ident,
    /// What it names.
    kind: NameKind,
    /// Who chose it.
    chooser: Chooser,
}

/// A parameter list that the code chose, in order, each parameter with its name and whether
/// it is a callback.
struct ParameterList {
    /// The function's name, for messages.
    function: String,
    /// Each typed parameter's label for messages ([`parameter_label`]), line and whether its
    /// type is a callback.
    parameters: Vec<(String, u32, bool)>,
}

/// Reports the names that `file` declares and that break `abbreviation` (anywhere) or
/// `qualifier-last` (in nami crates), and the parameter lists that break `callbacks-last`. Names
/// and parameter lists that a trait dictates are exempt from `abbreviation` and `callbacks-last`
/// (ADR-20261202-2241), and a test's own name from `qualifier-last`. Names declared inside a
/// macro call are read where its tokens parse ([`NameFinder::visit_tokens`]).
pub(super) fn naming(path: &Path, scope: Scope, file: &syn::File) -> Vec<Violation> {
    let finder = walked(file, None);
    let mut violations = Vec::new();
    for line in &finder.oversized {
        let message = format!(
            "this macro has an arm, or this call of a macro has tokens, too large for the \
             naming rules to read: reading it takes {MACRO_TOKENS_MAX} steps or more, about \
             one per token; split it into smaller macros or calls (TIGER_STYLE.md, Naming)"
        );
        violations.push(Violation::new(path, *line, "abbreviation", message));
    }
    violations.extend(unread_violations(path, &finder.unread));
    for name in &finder.names {
        let line = line_of(name.ident.span());
        if let Some(message) = abbreviation_message(name) {
            violations.push(Violation::new(path, line, "abbreviation", message));
        }
        if scope.is_nami()
            && let Some(message) = qualifier_message(name)
        {
            violations.push(Violation::new(path, line, "qualifier-last", message));
        }
    }
    for list in &finder.lists {
        if let Some((line, message)) = callbacks_message(list) {
            violations.push(Violation::new(path, line, "callbacks-last", message));
        }
    }
    violations
}

/// The [`NameFinder`] that has walked `file`, reading a parameter's type through the file's
/// type aliases and, if given, through the crate's that `imported` holds.
fn walked<'file>(
    file: &'file syn::File,
    imported: Option<&'file Imported<'file>>,
) -> NameFinder<'file> {
    let mut alias_finder = tokens::AliasFinder::default();
    alias_finder.tests = true;
    alias_finder.visit_file(file);
    let mut finder = NameFinder {
        aliases: alias_finder.aliases,
        imported,
        module: Some(Vec::new()),
        names: Vec::new(),
        lists: Vec::new(),
        impl_block: ImplBlock::Inherent,
        impl_generics: Vec::new(),
        oversized: Vec::new(),
        macros: Vec::new(),
        declaring: Vec::new(),
        unread: Vec::new(),
        definition_depth: 0,
        dictation: tokens::Dictation::of_file(file),
    };
    finder.visit_file(file);
    assert_eq!(finder.module, Some(Vec::new()), "every module entered was left");
    finder
}

/// `callbacks-last-imported`: the parameter lists among `files` below `root` that break
/// `callbacks-last` only once a parameter's type is read through a type alias that another
/// file of the crate declares, or that a `use` item or a `crate::`, `self::` or `super::` path
/// leads to. `callbacks-last` reports the others. Each file is read where the `mod` chains
/// from the crate roots reach it exactly once ([`super::workspace::crate_modules`]). An alias
/// is the crate's at the path of its file's module and its own path inside the file, read only
/// where nothing else in its file can take its name ([`tokens::Aliases::exported`]), and only
/// if no other alias of the crate is at that path. The path to it is read as
/// [`Imported::alias`] says, and the alias's own type is read through no further alias.
///
/// # Errors
///
/// Returns an error if a manifest or a source file cannot be read.
pub(super) fn imported_callbacks(root: &Path, files: &[PathBuf]) -> io::Result<Vec<Violation>> {
    let modules = super::workspace::crate_modules(root, files)?;
    let mut texts = Vec::new();
    for (file, (crate_root, base)) in &modules {
        texts.push((file, crate_root, base, fs::read_to_string(root.join(file))?));
    }
    let is_source = |file: &&PathBuf| file.extension().is_some_and(|extension| extension == "rs");
    assert!(texts.iter().all(|(file, ..)| is_source(file)), "every module file is a Rust source");
    let declaring: Vec<(usize, syn::File)> = texts
        .iter()
        .enumerate()
        .filter(|(_, (_, _, _, text))| text.contains("type"))
        .filter_map(|(index, (.., text))| Some((index, super::nesting::parse_file(text).ok()?)))
        .collect();
    let alias_sets: Vec<(usize, tokens::Aliases<'_>)> = declaring
        .iter()
        .map(|(index, file)| {
            let mut finder = tokens::AliasFinder::default();
            finder.tests = true;
            finder.visit_file(file);
            (*index, finder.aliases)
        })
        .collect();
    let mut by_crate: BTreeMap<&PathBuf, BTreeMap<Vec<String>, Option<&tokens::Alias<'_>>>> =
        BTreeMap::new();
    for (index, aliases) in &alias_sets {
        let (_, crate_root, base, _) = texts.get(*index).expect("the index is a text's");
        let crate_aliases = by_crate.entry(crate_root).or_default();
        for (path, alias) in aliases.exported() {
            let absolute = [base.as_slice(), &path].concat();
            // Two aliases at one path, which Rust refuses, leave the path unread.
            match crate_aliases.entry(absolute) {
                btree_map::Entry::Vacant(first) => _ = first.insert(Some(alias)),
                btree_map::Entry::Occupied(mut earlier) => _ = earlier.insert(None),
            }
        }
    }
    let using: Vec<(usize, syn::File)> = texts
        .iter()
        .enumerate()
        .filter(|(_, (_, crate_root, _, text))| {
            let names = by_crate.get(crate_root).into_iter().flat_map(BTreeMap::keys);
            names.filter_map(|path| path.last()).any(|name| text.contains(name.as_str()))
        })
        .filter_map(|(index, (.., text))| Some((index, super::nesting::parse_file(text).ok()?)))
        .collect();
    let mut violations = Vec::new();
    for (index, file) in &using {
        let (path, crate_root, base, _) = texts.get(*index).expect("the index is a text's");
        let crate_aliases =
            by_crate.get(crate_root).expect("a file read names its crate's aliases");
        let imported = Imported::of_file(file, crate_aliases, base);
        violations.extend(imported_violations(path, file, &imported));
    }
    Ok(violations)
}

/// The `callbacks-last-imported` violations of `file` at `path`: a parameter list that
/// `callbacks-last` passes and that breaks it once its types are read through `imported`.
fn imported_violations<'file>(
    path: &Path,
    file: &'file syn::File,
    imported: &'file Imported<'file>,
) -> Vec<Violation> {
    let plain = walked(file, None);
    let read = walked(file, Some(imported));
    assert_eq!(plain.lists.len(), read.lists.len(), "both walks find the same functions");
    let mut violations = Vec::new();
    for (before, after) in plain.lists.iter().zip(&read.lists) {
        if callbacks_message(before).is_none()
            && let Some((line, message)) = callbacks_message(after)
        {
            violations.push(Violation::new(path, line, "callbacks-last-imported", message));
        }
    }
    violations
}

/// What `callbacks-last-imported` reads in a file beside its own aliases: the aliases of its
/// crate, by their path from the crate's root, the file's module path from there, and the
/// file's `use` items and items.
pub(super) struct Imported<'ast> {
    /// The aliases of the crate, by their path from its root; `None` at a path that two hold.
    crate_aliases: BTreeMap<Vec<String>, Option<&'ast tokens::Alias<'ast>>>,
    /// The file's module path from the crate's root.
    base: Vec<String>,
    /// The file's `use` items.
    uses: Uses,
    /// The file's own aliases and items, for what may take a name.
    aliases: tokens::Aliases<'ast>,
}

impl<'ast> Imported<'ast> {
    /// The [`Imported`] of `file`, whose module path from its crate's root is `base`, in the
    /// crate whose aliases are `crate_aliases`.
    fn of_file(
        file: &'ast syn::File,
        crate_aliases: &BTreeMap<Vec<String>, Option<&'ast tokens::Alias<'ast>>>,
        base: &[String],
    ) -> Self {
        let mut finder = tokens::AliasFinder::default();
        finder.tests = true;
        finder.visit_file(file);
        let imported = Self {
            crate_aliases: crate_aliases.clone(),
            base: base.to_vec(),
            uses: Uses::of_file(file),
            aliases: finder.aliases,
        };
        assert!(!crate_aliases.is_empty(), "a file is read only in a crate with aliases");
        imported
    }

    /// The crate's alias that `named`, a path written in `module` of the file, names, read as
    /// Rust reads it: a `crate::`, `self::` or `super::` path from the crate's root or from
    /// `module`; a path that starts at a name that the only `use` of that name in `module`
    /// brings in, from where that `use` leads ([`Uses::target`]); or a path of two
    /// segments or more that starts at a module that `module` declares. Only where the file's
    /// `use` items and modules can be read ([`tokens::Aliases::reads_imports`]). `None` for
    /// any other path, such as one with a leading `::`, which leaves the crate, or a single
    /// name that no `use` brings in, which `callbacks-last` reads in the file.
    fn alias(&self, named: &syn::Type, module: &[String]) -> Option<&'ast tokens::Alias<'ast>> {
        let syn::Type::Path(path) = named else {
            return None;
        };
        if path.qself.is_some() || path.path.leading_colon.is_some() {
            return None;
        }
        if !self.aliases.reads_imports(module) {
            return None;
        }
        let segments: Vec<String> =
            path.path.segments.iter().map(|segment| segment.ident.to_string()).collect();
        let (first, rest) = segments.split_first()?;
        let start = [self.base.as_slice(), module].concat();
        let absolute = if ["crate", "self", "super"].contains(&first.as_str()) {
            tokens::within(&start, &segments)?
        } else if let Some(target) = self.uses.target(module, first) {
            [tokens::within(&start, target)?, rest.to_vec()].concat()
        } else if !rest.is_empty()
            && self.aliases.declares(&[module, slice::from_ref(first)].concat())
        {
            tokens::within(&start, &segments)?
        } else {
            return None;
        };
        assert!(!absolute.is_empty(), "an alias's path names it");
        self.crate_aliases.get(&absolute).copied().flatten()
    }
}

/// The `use` items of a file outside blocks and test modules, those whose attributes are
/// exactly `#[cfg(test)]` and doc comments, for `callbacks-last-imported`: each name that one
/// brings in, with the modules around it inside the file, outermost first, the path it names,
/// and whether it can be followed: not a glob, with no `cfg` or `cfg_attr`, and without a
/// leading `::`, which leaves the crate.
#[derive(Default)]
struct Uses {
    /// The names brought in.
    names: Vec<UseName>,
    /// The modules around the current item, outermost first.
    module: Vec<String>,
}

/// A name that a `use` item brings in, as [`Uses`] records it.
struct UseName {
    /// The modules around the item, inside the file, outermost first.
    module: Vec<String>,
    /// The name, or `None` for a glob.
    local: Option<String>,
    /// The path it names, as written.
    target: Vec<String>,
    /// Whether it can be followed: not a glob, with no `cfg` or `cfg_attr` and no leading `::`.
    followed: bool,
}

impl Uses {
    /// The [`Uses`] of `file`.
    fn of_file(file: &syn::File) -> Self {
        let mut uses = Self::default();
        uses.visit_file(file);
        assert!(uses.module.is_empty(), "every module entered was left");
        assert!(uses.names.iter().all(|name| !name.target.is_empty()), "every `use` names a path");
        uses
    }

    /// The path that `name` leads to in `module`, as its `use` item writes it, if exactly one
    /// `use` of `module` brings `name` in and it can be followed, and no glob `use` is there.
    fn target(&self, module: &[String], name: &str) -> Option<&[String]> {
        let here = || self.names.iter().filter(|held| held.module == module);
        if here().any(|held| held.local.is_none()) {
            return None;
        }
        let mut bringing = here().filter(|held| held.local.as_deref() == Some(name));
        let found = bringing.next()?;
        (found.followed && bringing.next().is_none()).then_some(found.target.as_slice())
    }
}

impl<'ast> Visit<'ast> for Uses {
    fn visit_item_use(&mut self, node: &'ast syn::ItemUse) {
        let followed = node.leading_colon.is_none() && !tokens::is_gated(&node.attrs);
        for (local, target) in super::use_tree::use_names(&node.tree) {
            let can_follow = followed && local.is_some();
            let module = self.module.clone();
            self.names.push(UseName { module, local, target, followed: can_follow });
        }
    }

    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        if tokens::is_test_module(&node.attrs) {
            return;
        }
        self.module.push(node.ident.to_string());
        visit::visit_item_mod(self, node);
        let left = self.module.pop();
        assert_eq!(left, Some(node.ident.to_string()), "the module entered is the one left");
    }

    fn visit_block(&mut self, _block: &'ast Block) {
        // A `use` inside a body is local to it, and a signature outside it is not read there.
    }
}

/// Why the naming rules do not read the names that a call passes to a `macro_rules!` macro
/// whose body declares a name with a `$name`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unread {
    /// The call matches none of the arms as tidy reads them ([`tokens::arms_match`]).
    Unmatched,
    /// The item lets a macro be called from another file or through a path: `#[macro_export]`,
    /// a `use` of it, or a module in another file, after it or under `#[macro_use]`.
    Escapes,
}

/// The `abbreviation` reports at `unread`, the lines where the naming rules do not read the
/// names that a call passes to a macro, so that it fails instead of passing them quietly.
fn unread_violations(path: &Path, unread: &[(u32, Unread)]) -> Vec<Violation> {
    let violations: Vec<Violation> = unread
        .iter()
        .map(|(line, why)| {
            let reason = match why {
                Unread::Unmatched => {
                    "this call matches none of the arms of its `macro_rules!` macro as tidy \
                     reads them, so the naming rules cannot read the names that it passes for \
                     the macro's body to declare; write the matcher so that tidy reads it: no \
                     repetition inside a repetition, a literal after a fragment such as `ty`, a \
                     `tt` for an `expr` that holds the literal after it, and no repetition of \
                     the literal that follows it"
                }
                Unread::Escapes => {
                    "this lets a `macro_rules!` macro be called from another file or through a \
                     path, where the naming rules do not read the names that a call passes for \
                     its body to declare; keep a macro whose body declares a `$name` in its \
                     file, with no `#[macro_export]`, `use` of it, `#[macro_use]` module or \
                     module in another file after it"
                }
            };
            let message = format!("{reason} (TIGER_STYLE.md, Naming)");
            Violation::new(path, *line, "abbreviation", message)
        })
        .collect();
    assert!(violations.iter().all(|violation| violation.line > 0), "lines count from 1");
    violations
}

/// The `abbreviation` message for `name`, if a segment of it is a forbidden abbreviation and
/// the code chose it.
fn abbreviation_message(name: &DeclaredName) -> Option<String> {
    if name.chooser == Chooser::Trait {
        return None;
    }
    let text = name.ident.unraw().to_string();
    let segments = name_segments(&text);
    let (short, long) = segments.iter().find_map(|segment| {
        let singular = segment.strip_suffix('s').unwrap_or(segment);
        ABBREVIATIONS.iter().find(|(short, _long)| short == segment || *short == singular)
    })?;
    let fix = if long.is_empty() {
        format!(
            "`{short}` says nothing of what the value is; name what it holds, such as `fluxes` \
             or `cells_count`"
        )
    } else {
        format!("`{short}` is an abbreviation; write {long} instead")
    };
    Some(format!(
        "`{text}`: {fix} (TIGER_STYLE.md, Naming). A name that a trait dictates is exempt"
    ))
}

/// The `qualifier-last` message for `name`, if it starts with a qualifier and is a binding,
/// field, function or constant other than a test's own name, with the name rewritten. A trait's
/// names are not exempt: ADR-20261202-2241 lets a trait's short and abbreviated names win, not
/// its qualifier-first ones.
fn qualifier_message(name: &DeclaredName) -> Option<String> {
    if name.chooser == Chooser::Test || name.kind == NameKind::Other {
        return None;
    }
    let text = name.ident.unraw().to_string();
    let lower = text.to_lowercase();
    let unmarked = lower.trim_start_matches('_');
    let underscores = &lower[..lower.len() - unmarked.len()];
    let (qualifier, suffix, rest) = QUALIFIERS.iter().find_map(|(qualifier, suffix)| {
        let rest = unmarked.strip_prefix(qualifier)?.strip_prefix('_')?;
        (!rest.is_empty()).then_some((qualifier, suffix, rest))
    })?;
    let lower_rewritten = format!("{underscores}{rest}_{suffix}");
    let rewritten = if text == lower { lower_rewritten } else { lower_rewritten.to_uppercase() };
    Some(format!(
        "`{text}` starts with the qualifier `{qualifier}`; put qualifiers last: `{rewritten}` \
         (TIGER_STYLE.md, Naming)"
    ))
}

/// The line and message of `callbacks-last` for `list`, if a parameter that is not a callback
/// follows a callback.
fn callbacks_message(list: &ParameterList) -> Option<(u32, String)> {
    let first = list.parameters.iter().position(|(_name, _line, is_callback)| *is_callback)?;
    let (callback, line, _is_callback) = list.parameters.get(first)?;
    let (after, _line, _callback) =
        list.parameters.iter().skip(first).find(|(_name, _line, is_callback)| !is_callback)?;
    let function = &list.function;
    Some((
        *line,
        format!(
            "the callback {callback} of `{function}` comes before {after}; callbacks and \
             closures go last in a parameter list (TIGER_STYLE.md, Naming)"
        ),
    ))
}

/// The segments of a name, lower-cased: split at `_`, at a lower-case letter followed by an
/// upper-case one, and between letters and digits. Empty segments are dropped.
fn name_segments(name: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut current = String::new();
    let mut previous: Option<char> = None;
    for character in name.chars() {
        let boundary = previous.is_some_and(|before| {
            (before.is_lowercase() && character.is_uppercase())
                || (before.is_alphabetic() && character.is_ascii_digit())
                || (before.is_ascii_digit() && character.is_alphabetic())
        });
        if character == '_' || boundary {
            segments.extend((!current.is_empty()).then(|| mem::take(&mut current)));
        }
        if character != '_' {
            current.extend(character.to_lowercase());
        }
        previous = Some(character);
    }
    segments.extend((!current.is_empty()).then_some(current));
    segments
}

/// How a message names the parameter at `position`, counted from 1, whose pattern is
/// `pattern`: its name in backticks, or its position for a pattern that is not a plain name.
fn parameter_label(pattern: &syn::Pat, position: usize) -> String {
    if let syn::Pat::Ident(named) = pattern {
        format!("`{}`", named.ident)
    } else {
        format!("parameter {position}")
    }
}

/// The kind of the `impl` block `node`: inherent, or of a trait, with the parameter names that
/// the trait dictates where `finder` is, as its dictation reads them.
fn impl_block_of(node: &syn::ItemImpl, finder: &NameFinder<'_>) -> ImplBlock {
    let Some((path, _for)) = &node.trait_ else {
        return ImplBlock::Inherent;
    };
    ImplBlock::Trait { dictated: finder.dictation.parameters(path, finder.module.as_deref()) }
}

/// Collects the names that a file declares and the parameter lists that it chose.
struct NameFinder<'file> {
    /// The type aliases that the file declares, by path: a parameter's type is read through
    /// them for a callback.
    aliases: tokens::Aliases<'file>,
    /// For `callbacks-last-imported`, the crate's aliases, through which a parameter's type is
    /// read after the file's own; `None` for `callbacks-last`.
    imported: Option<&'file Imported<'file>>,
    /// The modules around the current item, inside the file, outermost first, or `None` inside
    /// a block, such as a function body or a constant's, whose own items may shadow the
    /// module's aliases, and in a macro's tokens, which Rust reads where the macro expands.
    module: Option<Vec<String>>,
    /// The names, in the order the walk finds them.
    names: Vec<DeclaredName>,
    /// The parameter lists of the functions whose signatures the code chose.
    lists: Vec<ParameterList>,
    /// The kind of `impl` block whose items the walk is visiting.
    impl_block: ImplBlock,
    /// The type parameters of the enclosing `impl` block or trait, which its methods'
    /// parameters may name, each with whether a callback trait bounds it.
    impl_generics: Vec<(Ident, bool)>,
    /// The lines of the macro calls with an arm too large to read: its matcher's walk reaches
    /// [`MACRO_TOKENS_MAX`] steps, or its body's walk passes them. And the lines of the calls,
    /// by its bare name, of a `macro_rules!` macro defined before them in the file that are too
    /// large to match against its arms: their tokens, or the body of the arm they match, take
    /// that many steps or more to read flat.
    oversized: Vec<u32>,
    /// The `macro_rules!` macros defined so far, whose calls may pass names to declare.
    macros: Vec<tokens::Definition>,
    /// The names of the macros of [`Self::macros`] whose bodies declare a name with a `$name`
    /// ([`tokens::declares_passed_names`]).
    declaring: Vec<String>,
    /// The lines where the names that a call passes to such a macro go unread, each with why:
    /// a call that tidy's reading of the arms does not match, or an item that lets a macro be
    /// called outside its file or through a path ([`Unread`]).
    unread: Vec<(u32, Unread)>,
    /// How many `macro_rules!` arm bodies the walk is inside. A call there is read from the
    /// body rewritten as plain Rust ([`without_metavariables`]), not from the tokens that rustc
    /// matches, so it is never reported as [`Unread::Unmatched`].
    definition_depth: u32,
    /// What the file shows of the traits that its `impl` blocks name.
    dictation: tokens::Dictation,
}

/// The kind of `impl` block around an item, which decides who chose the item's names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImplBlock {
    /// No `impl` block, or an inherent one: the code chose every name.
    Inherent,
    /// `impl Trait for Type`: the trait chose the names of the methods and of the associated
    /// items, and of the methods' parameters named `dictated` ([`tokens::Dictation`]); the
    /// code chose the names of the other parameters.
    Trait {
        /// The parameter names that the trait dictates and that `abbreviation` spares.
        dictated: &'static [&'static str],
    },
}

impl NameFinder<'_> {
    /// Records `ident` as a name of `kind` that `chooser` chose.
    fn declare(&mut self, ident: &Ident, kind: NameKind, chooser: Chooser) {
        self.names.push(DeclaredName { ident: ident.clone(), kind, chooser });
    }

    /// Records every name that `pattern` binds, chosen by `chooser`. A name that starts with an
    /// upper-case letter is a constant or a unit variant that the pattern matches, not a binding.
    fn declare_bindings(&mut self, pattern: &syn::Pat, chooser: Chooser) {
        let mut collector = BindingCollector { names: Vec::new() };
        collector.visit_pat(pattern);
        for ident in &collector.names {
            let is_binding = !ident.unraw().to_string().starts_with(char::is_uppercase);
            if is_binding {
                self.declare(ident, NameKind::Binding, chooser);
            }
        }
    }

    /// Records the name and parameters of a function with `signature`, whose name `name_chooser`
    /// chose, and its parameter list unless a trait chose the function, and with it the order
    /// of its parameters. A parameter is the code's choice unless its pattern is a plain name
    /// in `dictated`, which a trait chose.
    fn declare_function(
        &mut self,
        signature: &Signature,
        name_chooser: Chooser,
        dictated: &[&str],
    ) {
        assert!(
            dictated.is_empty() || name_chooser == Chooser::Trait,
            "only a trait's method has parameter names that the trait dictates"
        );
        self.declare(&signature.ident, NameKind::Function, name_chooser);
        let mut generics = generic_parameters(&signature.generics);
        generics.extend(self.impl_generics.iter().cloned());
        let mut parameters = Vec::new();
        let typed = signature.inputs.iter().filter_map(|input| {
            if let syn::FnArg::Typed(typed) = input { Some(typed) } else { None }
        });
        for (index, parameter) in typed.enumerate() {
            let is_dictated = matches!(
                &*parameter.pat,
                syn::Pat::Ident(named)
                    if named.subpat.is_none() && dictated.iter().any(|name| named.ident == name)
            );
            let chooser = if is_dictated { Chooser::Trait } else { Chooser::Code };
            self.declare_bindings(&parameter.pat, chooser);
            let label = parameter_label(&parameter.pat, index + 1);
            let line = line_of(parameter.pat.span());
            let module = self.module.as_deref();
            let is_callback = is_callback(
                &parameter.ty,
                &generics,
                module,
                AliasSources { file: &self.aliases, imported: self.imported },
            );
            parameters.push((label, line, is_callback));
        }
        if name_chooser != Chooser::Trait {
            self.lists.push(ParameterList { function: signature.ident.to_string(), parameters });
        }
    }

    /// Visits a function's body, where no `impl` block's items are being declared: an item
    /// nested in the body neither takes the block's names from its trait nor sees the block's
    /// generic parameters.
    fn visit_body(&mut self, block: &Block) {
        let outer = mem::replace(&mut self.impl_block, ImplBlock::Inherent);
        let outer_generics = mem::take(&mut self.impl_generics);
        self.visit_block(block);
        self.impl_block = outer;
        self.impl_generics = outer_generics;
    }

    /// The chooser of the names of the current `impl` block's items.
    fn impl_item_chooser(&self) -> Chooser {
        if self.impl_block == ImplBlock::Inherent { Chooser::Code } else { Chooser::Trait }
    }

    /// The parameter names that the trait of the current `impl` block dictates to its methods.
    fn dictated_parameters(&self) -> &'static [&'static str] {
        match self.impl_block {
            ImplBlock::Inherent => &[],
            ImplBlock::Trait { dictated } => dictated,
        }
    }
}

impl<'ast> Visit<'ast> for NameFinder<'_> {
    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        let is_test = has_attribute(&node.attrs, "test");
        let name_chooser = if is_test { Chooser::Test } else { Chooser::Code };
        self.declare_function(&node.sig, name_chooser, &[]);
        visit::visit_signature(self, &node.sig);
        self.visit_body(&node.block);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        let (name_chooser, dictated) = (self.impl_item_chooser(), self.dictated_parameters());
        self.declare_function(&node.sig, name_chooser, dictated);
        visit::visit_signature(self, &node.sig);
        self.visit_body(&node.block);
    }

    fn visit_trait_item_fn(&mut self, node: &'ast syn::TraitItemFn) {
        self.declare_function(&node.sig, Chooser::Code, &[]);
        visit::visit_signature(self, &node.sig);
        if let Some(block) = &node.default {
            self.visit_body(block);
        }
    }

    fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
        self.visit_generics(&node.generics);
        let block = impl_block_of(node, self);
        let outer = mem::replace(&mut self.impl_block, block);
        let outer_generics =
            mem::replace(&mut self.impl_generics, generic_parameters(&node.generics));
        for item in &node.items {
            self.visit_impl_item(item);
        }
        self.impl_block = outer;
        self.impl_generics = outer_generics;
    }

    fn visit_local(&mut self, node: &'ast syn::Local) {
        self.declare_bindings(&node.pat, Chooser::Code);
        visit::visit_local(self, node);
    }

    fn visit_expr_closure(&mut self, node: &'ast syn::ExprClosure) {
        for input in &node.inputs {
            self.declare_bindings(input, Chooser::Code);
        }
        visit::visit_expr_closure(self, node);
    }

    fn visit_arm(&mut self, node: &'ast syn::Arm) {
        self.declare_bindings(&node.pat, Chooser::Code);
        visit::visit_arm(self, node);
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        self.declare_bindings(&node.pat, Chooser::Code);
        visit::visit_expr_for_loop(self, node);
    }

    fn visit_expr_let(&mut self, node: &'ast syn::ExprLet) {
        self.declare_bindings(&node.pat, Chooser::Code);
        visit::visit_expr_let(self, node);
    }

    fn visit_field(&mut self, node: &'ast syn::Field) {
        if let Some(ident) = &node.ident {
            self.declare(ident, NameKind::Field, Chooser::Code);
        }
        visit::visit_field(self, node);
    }

    fn visit_item_const(&mut self, node: &'ast syn::ItemConst) {
        self.declare(&node.ident, NameKind::Constant, Chooser::Code);
        visit::visit_item_const(self, node);
    }

    fn visit_item_static(&mut self, node: &'ast syn::ItemStatic) {
        self.declare(&node.ident, NameKind::Constant, Chooser::Code);
        visit::visit_item_static(self, node);
    }

    fn visit_impl_item_const(&mut self, node: &'ast syn::ImplItemConst) {
        self.declare(&node.ident, NameKind::Constant, self.impl_item_chooser());
        visit::visit_impl_item_const(self, node);
    }

    fn visit_trait_item_const(&mut self, node: &'ast syn::TraitItemConst) {
        self.declare(&node.ident, NameKind::Constant, Chooser::Code);
        visit::visit_trait_item_const(self, node);
    }

    fn visit_impl_item_type(&mut self, node: &'ast syn::ImplItemType) {
        self.declare(&node.ident, NameKind::Other, self.impl_item_chooser());
        visit::visit_impl_item_type(self, node);
    }

    fn visit_trait_item_type(&mut self, node: &'ast syn::TraitItemType) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        visit::visit_trait_item_type(self, node);
    }

    fn visit_item_struct(&mut self, node: &'ast syn::ItemStruct) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        visit::visit_item_struct(self, node);
    }

    fn visit_item_enum(&mut self, node: &'ast syn::ItemEnum) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        visit::visit_item_enum(self, node);
    }

    fn visit_item_union(&mut self, node: &'ast syn::ItemUnion) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        visit::visit_item_union(self, node);
    }

    fn visit_item_trait(&mut self, node: &'ast syn::ItemTrait) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        // A trait's methods may name its generic parameters, as an `impl` block's methods do.
        let outer_generics =
            mem::replace(&mut self.impl_generics, generic_parameters(&node.generics));
        visit::visit_item_trait(self, node);
        self.impl_generics = outer_generics;
    }

    fn visit_item_type(&mut self, node: &'ast syn::ItemType) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        visit::visit_item_type(self, node);
    }

    fn visit_block(&mut self, node: &'ast Block) {
        let outer_module = self.module.take();
        visit::visit_block(self, node);
        self.module = outer_module;
    }

    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        // A module in another file sees the macros defined before it, and `#[macro_use]` lets
        // the file's macros be called after it here.
        let elsewhere = node.content.is_none();
        if elsewhere && (!self.declaring.is_empty() || applies(&node.attrs, "macro_use")) {
            self.unread.push((line_of(node.ident.span()), Unread::Escapes));
        }
        let name = node.ident.to_string();
        self.module.iter_mut().for_each(|module| module.push(name.clone()));
        visit::visit_item_mod(self, node);
        let left = self.module.as_mut().map(Vec::pop);
        assert!(left.is_none_or(|last| last == Some(name)), "the module entered is the one left");
    }

    fn visit_variant(&mut self, node: &'ast syn::Variant) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        visit::visit_variant(self, node);
    }

    fn visit_type_param(&mut self, node: &'ast syn::TypeParam) {
        self.declare(&node.ident, NameKind::Other, Chooser::Code);
        visit::visit_type_param(self, node);
    }

    fn visit_const_param(&mut self, node: &'ast syn::ConstParam) {
        self.declare(&node.ident, NameKind::Constant, Chooser::Code);
        visit::visit_const_param(self, node);
    }

    fn visit_use_name(&mut self, node: &'ast syn::UseName) {
        self.note_macro_use(&node.ident);
        visit::visit_use_name(self, node);
    }

    fn visit_use_rename(&mut self, node: &'ast syn::UseRename) {
        self.note_macro_use(&node.ident);
        self.declare(&node.rename, NameKind::Other, Chooser::Code);
        visit::visit_use_rename(self, node);
    }

    fn visit_item_macro(&mut self, node: &'ast syn::ItemMacro) {
        if let Some(ident) = &node.ident {
            self.declare(ident, NameKind::Other, Chooser::Code);
            if node.mac.path.is_ident("macro_rules") {
                let arms = arrow_arms(&node.mac.tokens);
                self.note_declaring(ident, &arms, &node.attrs);
                let definition = tokens::Definition { name: ident.to_string(), arms };
                self.macros.push(definition);
            }
        }
        visit::visit_item_macro(self, node);
    }

    // A `matches!` call's pattern declares its bindings. Other macro calls' tokens are read as
    // items (`thread_local!`), comma-separated expressions (`assert!`) or statements. Failing
    // those, and always for `macro_rules!`, each group after a `=>` is read so, with `$name` read
    // as `name`, a `$name` that its own arm's matcher declares a visibility (`$vis:vis`) left
    // out, and `$( .. )*` read as what it repeats.
    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        let is_pattern_match =
            node.path.segments.last().is_some_and(|last| last.ident.unraw() == "matches");
        let matched =
            is_pattern_match.then(|| node.parse_body_with(MatchesArguments::parse).ok()).flatten();
        if let Some(arguments) = matched {
            self.visit_matches(&arguments);
        } else {
            self.visit_macro_tokens(node);
        }
        visit::visit_macro(self, node);
    }
}

/// The arguments of `matches!(scrutinee, pattern if guard)`.
struct MatchesArguments {
    /// The value matched.
    scrutinee: Expr,
    /// The pattern, whose names are bindings.
    pattern: syn::Pat,
    /// The guard after `if`, if any.
    guard: Option<Expr>,
}

impl Parse for MatchesArguments {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let scrutinee = input.parse()?;
        let _: Comma = input.parse()?;
        let pattern = syn::Pat::parse_multi_with_leading_vert(input)?;
        let guard = if input.peek(If) {
            let _: If = input.parse()?;
            Some(input.parse()?)
        } else {
            None
        };
        let _: Option<Comma> = input.parse()?;
        Ok(Self { scrutinee, pattern, guard })
    }
}

/// The comma-separated expressions of a macro call such as `assert!(a, "b")`.
type MacroArguments = Punctuated<Expr, Comma>;

impl NameFinder<'_> {
    /// Reads the bindings of a `matches!` call's pattern, and its scrutinee and guard.
    fn visit_matches(&mut self, arguments: &MatchesArguments) {
        self.visit_expr(&arguments.scrutinee);
        self.declare_bindings(&arguments.pattern, Chooser::Code);
        if let Some(guard) = &arguments.guard {
            self.visit_expr(guard);
        }
    }

    /// Reads the names that the macro call `node` declares: its tokens as items, expressions or
    /// statements, else, and always for `macro_rules!`, each arm after a `=>`, whose body is
    /// read as named fields, match arms or parameters if it is none of those
    /// ([`Self::visit_macro_arm`]); and, for a call, the names it passes to a `macro_rules!`
    /// macro defined before it in the file ([`Self::visit_passed_names`]).
    fn visit_macro_tokens(&mut self, node: &syn::Macro) {
        // Rust reads the names in a macro's tokens where it expands, so no alias is read there.
        let outer_module = self.module.take();
        let is_definition = node.path.is_ident("macro_rules");
        if is_definition || !self.visit_tokens(node.tokens.clone()) {
            let depth = self.definition_depth;
            self.definition_depth += u32::from(is_definition);
            for arm in arrow_arms(&node.tokens) {
                self.visit_macro_arm(arm, line_of(node.path.span()));
            }
            self.definition_depth = depth;
        }
        if !is_definition {
            self.visit_passed_names(node);
        }
        self.module = outer_module;
    }

    /// Declares the names that the call `node` passes to a `macro_rules!` macro defined
    /// before it in the file, for the macro's body to declare ([`tokens::passed_names`]), or
    /// records the call's line as too large to read.
    fn visit_passed_names(&mut self, node: &syn::Macro) {
        let Some(name) = node.path.get_ident() else {
            return;
        };
        let defined = self.macros.iter().rev().find(|definition| name == &definition.name);
        let Some(definition) = defined else {
            return;
        };
        let matched = tokens::arms_match(&definition.arms, &node.tokens);
        let declaring = self.declaring.contains(&definition.name);
        match tokens::passed_names(&definition.arms, &node.tokens) {
            Some(names) => {
                for (ident, site) in &names {
                    self.declare(ident, site_kind(*site), Chooser::Code);
                }
                let unmatched = matched == Some(false);
                assert!(!unmatched || names.is_empty(), "a call that matches no arm passes none");
                if declaring && unmatched && self.definition_depth == 0 {
                    self.unread.push((line_of(node.path.span()), Unread::Unmatched));
                }
            }
            None => self.oversized.push(line_of(node.path.span())),
        }
    }

    /// Records the `macro_rules!` macro `ident` as declaring if the body of one of its `arms`
    /// declares a name with a `$name`, and its line if its `attributes` also export it
    /// (`#[macro_export]`, also through `cfg_attr`).
    fn note_declaring(&mut self, ident: &Ident, arms: &[ArrowArm], attributes: &[syn::Attribute]) {
        if tokens::declares_passed_names(arms) != Some(true) {
            return;
        }
        assert!(!arms.is_empty(), "a macro whose body declares a name has an arm");
        self.declaring.push(ident.to_string());
        if applies(attributes, "macro_export") {
            self.unread.push((line_of(ident.span()), Unread::Escapes));
        }
    }

    /// Records the line of a `use` of `ident` that names a macro whose body declares a name
    /// with a `$name`: it lets the macro be called through a path, or from another file.
    fn note_macro_use(&mut self, ident: &Ident) {
        let macro_name = ident.to_string();
        if self.declaring.contains(&macro_name) {
            self.unread.push((line_of(ident.span()), Unread::Escapes));
        }
        assert!(self.declaring.len() <= self.macros.len(), "a declaring macro is defined");
    }

    /// Reads the names that `arm`'s body declares, as plain Rust ([`without_metavariables`]), or
    /// records the macro's `line` as too large to read.
    fn visit_macro_arm(&mut self, arm: ArrowArm, line: u32) {
        let rewritten = visibility_fragments(&arm.matcher)
            .and_then(|visibilities| without_metavariables(arm.body, &visibilities));
        match rewritten {
            Some(body) => {
                if !self.visit_tokens(body.clone()) {
                    self.visit_fragments(body);
                }
            }
            None => self.oversized.push(line),
        }
    }

    /// Reads the names that `tokens` declare, if they parse as items, comma-separated
    /// expressions or statements, and returns whether they did.
    fn visit_tokens(&mut self, tokens: proc_macro2::TokenStream) -> bool {
        if let Ok(file) = super::nesting::parse_tokens(tokens.clone()) {
            self.visit_file(&file);
        } else if let Ok(arguments) =
            Parser::parse2(MacroArguments::parse_terminated, tokens.clone())
        {
            for argument in &arguments {
                self.visit_expr(argument);
            }
        } else if let Ok(statements) = Parser::parse2(Block::parse_within, tokens) {
            for statement in &statements {
                self.visit_stmt(statement);
            }
        } else {
            return false;
        }
        true
    }

    /// Reads the names that an arm's body declares that parses as none of items, expressions
    /// or statements, but as a fragment of them: named fields (`pub a: u32,`), match arms
    /// (`a => 1,`) or parameters (`mut a: u32, b: u32`), tried in that order. A parameter list
    /// read so is not checked for `callbacks-last`.
    fn visit_fragments(&mut self, tokens: proc_macro2::TokenStream) {
        let braced = proc_macro2::Group::new(proc_macro2::Delimiter::Brace, tokens.clone());
        let fields = Parser::parse2(syn::FieldsNamed::parse, TokenTree::Group(braced).into());
        if let Ok(named) = fields {
            for field in &named.named {
                self.visit_field(field);
            }
            return;
        }
        if let Ok(arms) = Parser::parse2(match_arms, tokens.clone()) {
            for arm in &arms {
                self.visit_arm(arm);
            }
            return;
        }
        let parameters = Parser::parse2(Punctuated::<syn::FnArg, Comma>::parse_terminated, tokens);
        for parameter in parameters.iter().flatten() {
            if let syn::FnArg::Typed(typed) = parameter {
                self.declare_bindings(&typed.pat, Chooser::Code);
            }
        }
    }
}

/// Whether one of `attributes` is `name`, written alone or applied through `cfg_attr`, such as
/// `macro_export` in `#[cfg_attr(feature = "a", macro_export)]`.
fn applies(attributes: &[syn::Attribute], name: &str) -> bool {
    let conditional = attributes.iter().flat_map(conditionally_applied);
    let applied = conditional.filter(|meta| meta.path().is_ident(name)).count();
    assert!(!name.contains(':'), "an attribute's name is one segment");
    has_attribute(attributes, name) || applied > 0
}

/// The kind of a name that a macro body declares at `site`.
fn site_kind(site: tokens::Site) -> NameKind {
    match site {
        tokens::Site::Function => NameKind::Function,
        tokens::Site::Constant => NameKind::Constant,
        tokens::Site::Binding => NameKind::Binding,
        tokens::Site::Field => NameKind::Field,
        tokens::Site::Other => NameKind::Other,
    }
}

/// The traits that make a parameter a callback for `callbacks-last`, by the last segment of
/// their path.
const CALLBACK_TRAITS: [&str; 3] = ["Fn", "FnMut", "FnOnce"];

/// The types that hold a callback for a parameter, by the last segment of their path: a
/// parameter of type `Option<fn()>` or `Arc<dyn Fn()>` is a callback.
const CALLBACK_WRAPPER_TYPES: [&str; 4] = ["Arc", "Box", "Option", "Rc"];

/// Upper bound on the wrappers (`&`, `(..)` and [`CALLBACK_WRAPPER_TYPES`]) peeled off a
/// parameter's type, and the type aliases read through, on the way to the type that is tested
/// as a callback, so that aliases that name each other end the walk.
const CALLBACK_WRAPPERS_MAX: u32 = 8;

/// True if `bounds` hold a callback trait: `Fn`, `FnMut` or `FnOnce`.
fn has_callback_bound<'a>(bounds: impl IntoIterator<Item = &'a syn::TypeParamBound>) -> bool {
    bounds.into_iter().any(|bound| {
        let syn::TypeParamBound::Trait(traits) = bound else {
            return false;
        };
        let last = traits.path.segments.last();
        last.is_some_and(|segment| CALLBACK_TRAITS.iter().any(|name| segment.ident == name))
    })
}

/// The type parameters of `generics`, a function's, an `impl` block's or a trait's, each with
/// whether a callback trait bounds it inline, and as callbacks any single-name type that its
/// `where` clause bounds with one, such as an `impl` block's parameter in a method's `where`
/// clause.
fn generic_parameters(generics: &syn::Generics) -> Vec<(Ident, bool)> {
    let parameters = generics.type_params();
    let mut found: Vec<(Ident, bool)> = parameters
        .map(|parameter| (parameter.ident.clone(), has_callback_bound(&parameter.bounds)))
        .collect();
    let predicates = generics.where_clause.iter().flat_map(|clause| &clause.predicates);
    for predicate in predicates {
        if let syn::WherePredicate::Type(typed) = predicate
            && let syn::Type::Path(bounded) = &typed.bounded_ty
            && let Some(ident) = bounded.path.get_ident()
            && has_callback_bound(&typed.bounds)
        {
            found.push((ident.clone(), true));
        }
    }
    found
}

/// True if `written`, a parameter's type in `module`, is a callback: a function pointer, an
/// `impl` or `dyn` callback trait, or one of the type parameters `generics` that a callback
/// trait bounds, behind references, parentheses and [`CALLBACK_WRAPPER_TYPES`], and through
/// the file's type `aliases` ([`alias_of`]), fewer than [`CALLBACK_WRAPPERS_MAX`] wrappers,
/// aliases and type arguments on the way to the type tested. A type parameter shadows an alias,
/// or a module, of its name, so a path that starts at one, such as `T` or `T::Out`, names no
/// alias: one of `generics`, in the parameter's type, or one of the alias's own, in an alias's
/// type, which names no parameter of the function. An alias's type parameter stands for the
/// type argument that the path naming the alias binds to it ([`alias_arguments`]), read where
/// that path is written, so `Hold<fn()>` with `type Hold<T> = Box<T>;` is a callback, or for
/// its default if the path leaves it out, read where the alias is written; one that neither
/// binds is no callback. A module of `None`, as inside a block, whose own
/// items may shadow an alias, reads no alias. With [`AliasSources::imported`], for
/// `callbacks-last-imported`, a path that names none of the file's aliases is read through the
/// crate's ([`aliased_by`]).
fn is_callback<'ast>(
    written: &'ast syn::Type,
    generics: &[(Ident, bool)],
    module: Option<&[String]>,
    aliases: AliasSources<'_, 'ast>,
) -> bool {
    let names = generics.iter().map(|(name, _)| name.to_string()).collect();
    let written_in = module.map(<[String]>::to_vec);
    let start = CallbackReading { module: written_in, generics, parameters: names, bound: vec![] };
    // Each alias read through adds a reading, so they number at most one more than the steps.
    let (mut current, mut readings, mut index) = (written, vec![start], 0);
    for _ in 0..CALLBACK_WRAPPERS_MAX {
        let reading = readings.get(index).expect("the reading's index is in bounds");
        if let Some((argument, outer)) = bound_argument(current, reading) {
            assert!(
                outer <= index,
                "an argument is written in a reading before its alias's, or as a default in the \
                 alias's own"
            );
            (current, index) = (argument, outer);
            continue;
        }
        // A path that starts at a type parameter, such as `T` or `T::Out`, names no alias.
        let names_parameter = |segment: &syn::PathSegment| {
            reading.parameters.iter().any(|name| segment.ident == name)
        };
        let is_parameter = matches!(current, syn::Type::Path(path) if path.qself.is_none()
            && path.path.segments.first().is_some_and(names_parameter));
        if let Some(inner) = unwrapped(current) {
            current = inner;
        } else if is_callback_type(current, reading.generics) {
            return true;
        } else if let Some((alias, alias_module)) = reading
            .module
            .as_deref()
            .filter(|_| !is_parameter)
            .and_then(|inside| aliased_by(current, inside, aliases))
        {
            let next = CallbackReading {
                module: alias_module,
                generics: &[],
                parameters: alias.parameters.clone(),
                bound: alias_arguments(current, alias, (index, readings.len())),
            };
            assert!(
                next.bound.iter().all(|(_, _, outer)| *outer == index || *outer == readings.len()),
                "an alias's arguments are read in the reading that names the alias, and its \
                 defaults in its own"
            );
            readings.push(next);
            (current, index) = (alias.aliased, readings.len() - 1);
        } else {
            return false;
        }
    }
    false
}

/// The aliases that [`is_callback`] reads a type through.
#[derive(Clone, Copy)]
struct AliasSources<'map, 'ast> {
    /// The file's own aliases.
    file: &'map tokens::Aliases<'ast>,
    /// For `callbacks-last-imported`, the crate's, read after the file's; `None` for
    /// `callbacks-last`.
    imported: Option<&'map Imported<'ast>>,
}

/// The alias that `named`, a path written in `module`, names, with the module that the alias's
/// own type is read in: one of the file's ([`alias_of`]), read in its module; or else one of
/// the crate's ([`Imported::alias`]), read through no alias, since its paths are read from a
/// module of the file that declares it, which may be another.
fn aliased_by<'map, 'ast>(
    named: &syn::Type,
    module: &[String],
    aliases: AliasSources<'map, 'ast>,
) -> Option<(&'map tokens::Alias<'ast>, Option<Vec<String>>)> {
    if let Some(alias) = alias_of(named, module, aliases.file) {
        assert!(alias.module.len() <= aliases.file.deepest, "an alias lies in one of the modules");
        return Some((alias, Some(alias.module.clone())));
    }
    Some((aliases.imported?.alias(named, module)?, None))
}

/// A type that [`is_callback`] reads, from a parameter's type or an alias's: where its paths
/// start, what makes a name in it a callback, and what its alias's type parameters stand for.
struct CallbackReading<'ast, 'generics> {
    /// The module that its paths start from, or `None` inside a block, which reads no alias.
    module: Option<Vec<String>>,
    /// The function's generic parameters, each with whether a callback trait bounds it, for
    /// the parameter's type; none for an alias's type.
    generics: &'generics [(Ident, bool)],
    /// The names of the type parameters that it may name: the function's, or the alias's own.
    parameters: Vec<String>,
    /// The type argument bound to each of the alias's type parameters by the path that named
    /// the alias, with the index of the reading that the path is written in.
    bound: Vec<(String, &'ast syn::Type, usize)>,
}

/// The type argument that `written`, a bare name, stands for in `reading`, with the index of the
/// reading that it is written in, if the path that named `reading`'s alias bound one to it.
fn bound_argument<'ast>(
    written: &syn::Type,
    reading: &CallbackReading<'ast, '_>,
) -> Option<(&'ast syn::Type, usize)> {
    let syn::Type::Path(path) = written else {
        return None;
    };
    let name = path.qself.is_none().then(|| path.path.get_ident()).flatten()?;
    assert!(
        reading.bound.iter().all(|(parameter, _, _)| reading.parameters.contains(parameter)),
        "an argument is bound only to a type parameter of the alias"
    );
    let (_, argument, outer) = reading.bound.iter().find(|(parameter, _, _)| name == parameter)?;
    Some((*argument, *outer))
}

/// A type or const parameter of a type alias, which takes one argument of a path to the alias,
/// in order; a lifetime parameter takes no such slot.
enum AliasSlot<'ast> {
    /// A type parameter, with its name and its default, if it has one.
    Type {
        /// The parameter's name.
        name: String,
        /// The type it stands for when a path leaves it out.
        default: Option<&'ast syn::Type>,
    },
    /// A const parameter, which binds no type, and whether it has a default.
    Const {
        /// Whether a path may leave it out.
        defaulted: bool,
    },
}

impl<'ast> AliasSlot<'ast> {
    /// The slots of `generics`, an alias's: its type and const parameters, in order.
    fn of_generics(generics: &'ast syn::Generics) -> Vec<Self> {
        let slots: Vec<Self> = generics
            .params
            .iter()
            .filter_map(|parameter| match parameter {
                syn::GenericParam::Type(typed) => Some(Self::Type {
                    name: typed.ident.to_string(),
                    default: typed.default.as_ref().map(|(_, default)| default),
                }),
                syn::GenericParam::Const(constant) => {
                    Some(Self::Const { defaulted: constant.default.is_some() })
                }
                syn::GenericParam::Lifetime(_) => None,
            })
            .collect();
        // `alias_arguments` counts the slots without a default as the arguments a path needs,
        // which holds only while every default is trailing, as Rust requires.
        let first_default = slots.iter().position(Self::defaulted).unwrap_or(slots.len());
        assert!(
            slots.iter().skip(first_default).all(Self::defaulted),
            "an alias's parameters with a default come after every parameter without one"
        );
        slots
    }

    /// True if a path to the alias may leave this slot out.
    const fn defaulted(&self) -> bool {
        match self {
            Self::Type { default, .. } => default.is_some(),
            Self::Const { defaulted } => *defaulted,
        }
    }
}

/// The types that `named`, a path to `alias` written in the reading at index `outer`, binds to
/// the alias's type parameters, as Rust binds them: its type and const arguments take the
/// alias's type and const parameters in order ([`AliasSlot`]), so a const argument
/// written as a path, which parses as a type, takes its const parameter's slot; each type
/// parameter bound to a type argument comes with `outer`, and each that the path leaves to its
/// default with that default and `inner`, the index of the alias's own reading, where the
/// default is written. None if the path gives more arguments than the alias has slots, or
/// fewer than it has slots without a default, which Rust refuses.
fn alias_arguments<'ast>(
    named: &'ast syn::Type,
    alias: &tokens::Alias<'ast>,
    (outer, inner): (usize, usize),
) -> Vec<(String, &'ast syn::Type, usize)> {
    assert!(outer < inner, "an alias's own reading comes after the one that names it");
    let syn::Type::Path(path) = named else {
        return Vec::new();
    };
    let written: Vec<&'ast syn::GenericArgument> =
        match path.path.segments.last().map(|segment| &segment.arguments) {
            Some(syn::PathArguments::AngleBracketed(angle)) => angle.args.iter().collect(),
            Some(syn::PathArguments::None) => Vec::new(),
            Some(syn::PathArguments::Parenthesized(_)) | None => return Vec::new(),
        };
    // A lifetime takes a lifetime parameter and an associated item names no parameter; a type
    // or a const takes the next slot, a const binding no type.
    let arguments: Vec<Option<&'ast syn::Type>> = written
        .into_iter()
        .filter_map(|argument| {
            if let syn::GenericArgument::Type(bound) = argument {
                Some(Some(bound))
            } else if let syn::GenericArgument::Const(_) = argument {
                Some(None)
            } else {
                None
            }
        })
        .collect();
    let slots = AliasSlot::of_generics(alias.generics);
    let required = slots.iter().filter(|slot| !slot.defaulted()).count();
    if arguments.len() > slots.len() || arguments.len() < required {
        return Vec::new();
    }
    let mut bound = Vec::new();
    for (index, slot) in slots.iter().enumerate() {
        let AliasSlot::Type { name, default } = slot else {
            continue;
        };
        match (arguments.get(index), default) {
            (Some(Some(argument)), _) => bound.push((name.clone(), *argument, outer)),
            (None, Some(given)) => bound.push((name.clone(), *given, inner)),
            // A const expression in a type parameter's slot, which Rust refuses, binds nothing.
            (Some(None), _) | (None, None) => {}
        }
    }
    let positions: Vec<Option<usize>> = bound
        .iter()
        .map(|(name, ..)| alias.parameters.iter().position(|parameter| parameter == name))
        .collect();
    assert!(positions.iter().all(Option::is_some), "only the alias's type parameters are bound");
    assert!(
        positions.is_sorted_by(|earlier, later| earlier < later),
        "each of the alias's type parameters is bound at most once, in order"
    );
    bound
}

/// The type that `written` wraps, if it is a reference, a parenthesized type or one of
/// [`CALLBACK_WRAPPER_TYPES`] with a type argument.
fn unwrapped(written: &syn::Type) -> Option<&syn::Type> {
    if let syn::Type::Reference(reference) = written {
        Some(&reference.elem)
    } else if let syn::Type::Paren(inner) = written {
        Some(&inner.elem)
    } else if let syn::Type::Path(path) = written {
        let last = path.path.segments.last();
        let segment = last.filter(|segment| {
            CALLBACK_WRAPPER_TYPES.iter().any(|wrapper| segment.ident == wrapper)
        })?;
        let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments else {
            return None;
        };
        arguments.args.iter().find_map(|argument| {
            if let syn::GenericArgument::Type(inner) = argument { Some(inner) } else { None }
        })
    } else {
        None
    }
}

/// True if `written`, unwrapped, is a callback: a function pointer, an `impl` or `dyn` callback
/// trait, or one of the generic parameters `generics`.
fn is_callback_type(written: &syn::Type, generics: &[(Ident, bool)]) -> bool {
    if let syn::Type::ImplTrait(implemented) = written {
        has_callback_bound(&implemented.bounds)
    } else if let syn::Type::TraitObject(object) = written {
        has_callback_bound(&object.bounds)
    } else if let syn::Type::Path(path) = written {
        let is_bound = |ident: &Ident| generics.contains(&(ident.clone(), true));
        path.path.get_ident().is_some_and(is_bound)
    } else {
        matches!(written, syn::Type::FnPtr(_))
    }
}

/// The alias of the file that `named`, a path written in `module`, names: read as Rust reads a
/// path ([`tokens::within`]), so that `Visit` names the module's own alias, and `m::Visit`,
/// `self::Visit` and `super::Visit` the alias at that path, but only where nothing else can
/// take its name ([`tokens::Aliases::exact`]). `None` for any other type, for a path with a leading
/// `::`, which leaves the crate, and for a `crate::` path, since the file may not be the
/// crate's root.
fn alias_of<'map, 'ast>(
    named: &syn::Type,
    module: &[String],
    aliases: &'map tokens::Aliases<'ast>,
) -> Option<&'map tokens::Alias<'ast>> {
    let syn::Type::Path(path) = named else {
        return None;
    };
    if path.qself.is_some() || path.path.leading_colon.is_some() {
        return None;
    }
    let segments: Vec<String> =
        path.path.segments.iter().map(|segment| segment.ident.to_string()).collect();
    if segments.first().is_some_and(|first| first == "crate") {
        return None;
    }
    aliases.exact(module, &tokens::within(module, &segments)?)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::super::rust_source::check;
    use crate::tidy::scratch::Scratch;
    use crate::tidy::{Scope, Violation, files_below};

    /// The rules among the naming rules that fire on `text` at `relative`, with their lines.
    fn naming_at(relative: &str, text: &str) -> Vec<(&'static str, u32)> {
        let path = Path::new(relative);
        let report = check(path, text, Scope::of_path(path));
        let naming = ["abbreviation", "qualifier-last", "callbacks-last"];
        report
            .violations
            .iter()
            .filter(|violation| naming.contains(&violation.rule))
            .map(|violation| (violation.rule, violation.line))
            .collect()
    }

    /// The messages of the naming rules on `text` in an ordinary nami crate.
    fn naming_messages(text: &str) -> Vec<String> {
        let path = Path::new("crates/solver/src/example.rs");
        let report = check(path, text, Scope::of_path(path));
        let naming = ["abbreviation", "qualifier-last", "callbacks-last"];
        report
            .violations
            .into_iter()
            .filter(|violation| naming.contains(&violation.rule))
            .map(|violation| violation.message)
            .collect()
    }

    // Goal: a binding, parameter, field, function or constant that a nami crate names with a
    // qualifier first is reported, with the name rewritten, also where a trait chose it or a
    // macro call declares it; a test function's name and a type are not, and nor is anything
    // outside nami crates.
    #[test]
    fn qualifier_last_rule_fires() {
        let crate_file = "crates/solver/src/example.rs";
        let fires = |text: &str| naming_at(crate_file, text);
        assert_eq!(fires("const MAX_STEPS: u32 = 1;"), [("qualifier-last", 1)], "a constant");
        assert_eq!(fires("static MIN_DT: f64 = 1.0;"), [("qualifier-last", 1)], "a static");
        assert_eq!(fires("struct S {\n    num_cells: u32,\n}"), [("qualifier-last", 2)]);
        assert_eq!(fires("fn total_mass() {}"), [("qualifier-last", 1)], "a function");
        assert_eq!(fires("fn a(n_cells: u32) {}"), [("qualifier-last", 1)], "a parameter");
        assert_eq!(fires("fn a() {\n    let first_cell = 1;\n}"), [("qualifier-last", 2)]);
        assert_eq!(fires("fn a() { let f = |last_cell: u32| last_cell; }").len(), 1, "closure");
        assert_eq!(fires("fn a() { for count_x in 0..2 {} }").len(), 1, "a `for` binding");
        assert_eq!(fires("fn a() { match b { Some(max_y) => {} } }").len(), 1, "a match arm");
        assert_eq!(fires("fn a() { if let Some(min_z) = b {} }").len(), 1, "an `if let`");
        assert_eq!(fires("impl S { fn max_x(&self) {} }").len(), 1, "an inherent method");
        assert_eq!(fires("impl S { const MAX_X: u32 = 1; }").len(), 1, "an inherent constant");
        assert_eq!(fires("trait T { fn max_x(&self, n_y: u32); }").len(), 2, "a trait's own");
        assert_eq!(fires("trait T { const MAX_X: u32; }").len(), 1, "a trait's own constant");
        assert_eq!(fires("fn a<const N_X: usize>() {}").len(), 1, "a const parameter");
        let none: [(&str, u32); 0] = [];
        assert_eq!(fires("const STEPS_MAX: u32 = 1;\nfn cells_count(n: u32) {}"), none);
        assert_eq!(fires("const MAX: u32 = 1;\nfn max_() {}\nfn maximum() {}"), none, "no rest");
        assert_eq!(fires("struct MaxNorm;\ntrait MinMod {}\nenum Max { First }"), none, "types");
        assert_eq!(fires("fn a() { match b { MAX_X => {} } }"), none, "a constant matched");
        assert_eq!(fires("#[test]\nfn first_cell_is_interior() {}"), none, "a test's name");
        assert_eq!(fires("fn a() { let r#max_x = 1; }").len(), 1, "a raw identifier");
        assert_eq!(fires("fn a(_max_dt: f64) {}").len(), 1, "a leading underscore");
        let written = "fn a(maximum_speed: f64, minimum_dt: f64, number_of_cells: u32) {}";
        assert_eq!(fires(written).len(), 3, "qualifiers written out");
        let spelled = naming_messages("fn a(number_of_cells: u32, maximum_speed: f64) {}");
        assert!(spelled[0].contains("`cells_count`"), "{spelled:?}");
        assert!(spelled[1].contains("`speed_max`"), "{spelled:?}");
        assert_eq!(fires("fn a(maximal: f64, numbers: u32) {}"), none, "other words");
        let underscored = naming_messages("fn a(__n_cells: u32) {}");
        assert!(underscored[0].contains("`__cells_count`"), "kept in the rewrite: {underscored:?}");
        let raw_constant = "const STEPS_MAX: u32 = 1;\nfn a() { match b { r#MAX_X => {} } }";
        assert_eq!(fires(raw_constant), none, "a raw constant matched is no binding");
        let in_test = "#[test]\nfn a() { let max_x = 1; }";
        assert_eq!(fires(in_test).len(), 1, "a binding in a test is still checked");
        let dictated = "impl T for S { fn max_x(&self, n_y: u32) {} }";
        assert_eq!(fires(dictated).len(), 2, "a trait's names are not exempt from this rule");
        assert_eq!(fires("impl T for S { const MAX_X: u32 = 1; }").len(), 1, "nor its constants");
        let in_macro = "thread_local! { static MAX_X: u32 = 1; }
fn a() { assert!(b.all(|n_x| n_x)); }";
        assert_eq!(fires(in_macro).len(), 2, "names declared in a macro call");
        let nested = "impl T for S { fn a(&self) { fn max_x() {} } }";
        assert_eq!(fires(nested).len(), 1, "a nested function is not dictated");
        let inherent = "impl T for S { fn a(&self) { impl R { fn max_x() {} } } }";
        assert_eq!(fires(inherent).len(), 1, "nor a nested inherent impl's method");
        let after = "impl T for S { fn a(&self) {} }\nimpl S { fn max_x() {} }";
        assert_eq!(fires(after), [("qualifier-last", 2)], "the exemption ends with the impl");
        assert_eq!(naming_at("xtask/src/a.rs", "fn max_x() {}"), none, "tooling is not a crate");
        let messages = naming_messages("const MAX_STEPS: u32 = 1;\nfn n_cells() {}");
        assert!(messages[0].contains("`MAX_STEPS`"));
        assert!(messages[0].contains("`STEPS_MAX`"));
        assert!(messages[0].contains("qualifier `max`"), "{messages:?}");
        assert!(messages[1].contains("`cells_count`"), "`n_` becomes `_count`: {messages:?}");
    }

    // Goal: every name the code declares is split into segments at `_`, at a change from lower
    // to upper case and between letters and digits, and a segment that is a forbidden
    // abbreviation or its plural is reported, in every crate and in `lints/ui/`, the dylint
    // lints' compiler test input, like any other directory; names the code only uses and names
    // a trait dictates are not.
    #[test]
    fn abbreviation_rule_fires() {
        let tooling = |text: &str| naming_at("xtask/src/example.rs", text);
        let none: [(&str, u32); 0] = [];
        assert_eq!(tooling("fn a() {\n    let tmp = 1;\n}"), [("abbreviation", 2)], "a binding");
        assert_eq!(tooling("fn a(buf_len: u32) {}").len(), 1, "a segment of a parameter");
        assert_eq!(tooling("struct ReadBuf;").len(), 1, "a segment after a case change");
        assert_eq!(tooling("fn idx2() {}").len(), 1, "a segment before a digit");
        assert_eq!(tooling("fn a(r#tmp: u32) {}").len(), 1, "a raw identifier");
        assert_eq!(tooling("fn a2val() {}").len(), 1, "a segment after a digit");
        assert_eq!(tooling("const SRC_DIR: u32 = 1;").len(), 1, "a constant, in upper case");
        assert_eq!(tooling("static DST: u32 = 1;").len(), 1, "a static");
        assert_eq!(tooling("struct S { ctx: u32 }").len(), 1, "a field");
        assert_eq!(tooling("enum E { Info }").len(), 1, "a variant");
        assert_eq!(tooling("trait Data {}\ntype Res = u32;").len(), 2, "a trait and an alias");
        assert_eq!(tooling("union TmpBits { a: u32 }\nmod cfg {}").len(), 2, "union, module");
        assert_eq!(tooling("fn a<Val>() {}").len(), 1, "a generic parameter");
        let trait_generic = "trait T { fn a<Val>(&self); }";
        assert_eq!(tooling(trait_generic).len(), 1, "a trait method's generic parameter");
        let default_body = "trait T { fn a(&self) { let tmp = 1; } }";
        assert_eq!(tooling(default_body).len(), 1, "a binding in a trait method's default body");
        assert_eq!(tooling("use a::Reader as BufReader;").len(), 1, "a `use` rename");
        assert_eq!(tooling("fn a() { b.map(|ret| ret); }").len(), 1, "a closure parameter");
        assert_eq!(tooling("trait T { fn a(&self, cnt: u32); type Temp; }").len(), 2, "trait");
        assert_eq!(tooling("impl S { fn a(&self, cnt: u32) {} }").len(), 1, "an inherent method");
        assert_eq!(tooling("impl S { type Temp = u32; }").len(), 1, "an inherent associated type");
        let test = "#[test]\nfn reads_data() {}";
        assert_eq!(tooling(test).len(), 1, "a test's name is still checked");
        let used = "use std::io::BufReader;\n#[cfg_attr(test, derive(Debug))]\nstruct Reader;";
        assert_eq!(tooling(used), none, "names the code only uses");
        let written = "fn configuration(metadata: u32, temporary: u32, buffer: u32) {}";
        assert_eq!(tooling(written), none, "words written out, and a longer segment");
        assert_eq!(tooling("fn a(_: u32, _tmp: u32, __: u32) {}").len(), 1, "underscores");
        let dictated = "impl std::io::Write for S { fn w(&mut self, buf: u8) {} type Res = u32; }";
        assert_eq!(tooling(dictated), none, "a trait dictates the names of its implementations");
        let body = "impl std::io::Write for S { fn write(&mut self, buf: u8) { let tmp = buf; } }";
        assert_eq!(tooling(body).len(), 1, "but not the bindings in their bodies");
        let visitor =
            "impl<'ast> Visit<'ast> for S { fn visit_item(&mut self, ctx_item: &u32) {} }";
        assert_eq!(
            tooling(visitor).len(),
            1,
            "syn's visitor leaves its parameters' names to the code"
        );
        let conversion = "impl From<u32> for S { fn from(src_value: u32) -> Self { S } }";
        assert_eq!(tooling(conversion).len(), 1, "and so do the conversions");
        let names = "impl syn::visit::Visit for S { fn visit_data(&mut self, node: &u32) {} }";
        assert_eq!(tooling(names), none, "but not their methods' names");
        assert_eq!(naming_at("crates/solver/src/a.rs", "fn a(idx: u32) {}").len(), 1, "crates");
        assert_eq!(naming_at("lints/ui/a.rs", "fn a(idx: u32) {}").len(), 1, "compiler input");
        let messages = naming_messages("fn a(dst: u32, info: u32) {}");
        assert!(messages[0].contains("`dst`"));
        assert!(messages[0].contains("write target"));
        assert!(messages[1].contains("`info` says nothing of what the value is"), "{messages:?}");
        let plurals = "fn a(vals: u32, bufs: u32, src_files: u32, idxs: u32, datas: u32) {}";
        assert_eq!(tooling(plurals).len(), 5, "plurals, beside singular segments");
        assert_eq!(tooling("fn a(values: u32, buffers: u32, sources: u32) {}"), none, "words");
        assert_eq!(tooling("fn a() { let ptr = b; }").len(), 1, "`ptr`");
        let dealloc = "impl std::alloc::GlobalAlloc for A { fn dealloc(&self, ptr: *mut u8) {} }";
        assert_eq!(tooling(dealloc), none, "`ptr` where a trait chose it");
        let fill = "use rsa::rand_core::TryRng;\nimpl TryRng for A { fn f(&mut self, dst: u8) {} }";
        assert_eq!(tooling(fill), none, "`dst` where a trait chose it");
    }

    // Goal: a trait's implementation keeps only the parameter names that a trait outside the
    // tree dictates; every other parameter it names is read, such as one that the trait
    // declares as `_` or `_name`, whose name clippy's `renamed_function_params` leaves to it.
    #[test]
    fn abbreviation_reads_trait_parameters() {
        let tooling = |text: &str| naming_at("xtask/src/example.rs", text);
        let local = "trait Sink { fn put(&mut self, _: u32); }\n\
                     impl Sink for Log { fn put(&mut self, tmp: u32) {} }";
        assert_eq!(tooling(local), [("abbreviation", 2)], "a trait's `_` parameter");
        let marked = "impl Sink for Log { fn put(&mut self, idx: u32) {} }";
        assert_eq!(tooling(marked).len(), 1, "a trait declared in another file");
        let lint = "impl<'tcx> LateLintPass<'tcx> for L {\n    \
                    fn check_expr(&mut self, ctx: &LateContext<'tcx>, e: &Expr<'tcx>) {}\n}";
        assert_eq!(tooling(lint), [("abbreviation", 2)], "rustc's `_` parameters");
        let other = "impl std::io::Write for S { fn write_all(&mut self, src: u8) {} }";
        assert_eq!(tooling(other).len(), 1, "a name other than the row's");
        let pattern = "impl std::io::Write for S { fn write(&mut self, (buf, tmp): (u8, u8)) {} }";
        assert_eq!(tooling(pattern).len(), 2, "a row's name only as the whole parameter");
        let bound = "impl std::io::Write for S { fn f(&mut self, buf @ (tmp, b): (u8, u8)) {} }";
        assert_eq!(tooling(bound).len(), 2, "and only as a plain name, without a subpattern");
        let shadowed = "impl core::alloc::GlobalAlloc for A { fn dealloc(&self, buf: *mut u8) {} }";
        assert_eq!(tooling(shadowed).len(), 1, "another trait's row");
        let own = "trait Write { fn write(&mut self, _: u8); }\n\
                   impl Write for S { fn write(&mut self, buf: u8) {} }";
        assert_eq!(tooling(own), [("abbreviation", 2)], "a trait of the file's own");
        let crate_trait =
            "use crate::x::Write;\nimpl Write for S { fn write(&mut self, buf: u8) {} }";
        assert_eq!(tooling(crate_trait), [("abbreviation", 2)], "a trait of the crate's");
        for (path, parameters) in super::tokens::DICTATED_PARAMETERS {
            for parameter in parameters {
                let text = format!("fn a({parameter}: u32) {{}}");
                assert_eq!(tooling(&text).len(), 1, "{path}'s `{parameter}` is reported elsewhere");
            }
        }
    }

    // Goal: the names that a macro call declares are read where its tokens parse: as items,
    // expressions or statements, else each group after a `=>`, with a `macro_rules!` body's
    // `$` variables and repetitions read as plain Rust and its arm's `$vis:vis` left out; the
    // bindings of a `matches!` pattern, guard included, are read too.
    #[test]
    fn abbreviation_reads_macro_calls() {
        let tooling = |text: &str| naming_at("xtask/src/example.rs", text);
        let none: [(&str, u32); 0] = [];
        let thread_local = "thread_local! { static TMP_BITS: u32 = 1; }";
        assert_eq!(tooling(thread_local).len(), 1, "an item declared in a macro call");
        let argument = "fn a() { assert!(b.iter().all(|val| val > 0), \"c\"); }";
        assert_eq!(tooling(argument).len(), 1, "a closure in a macro's arguments");
        let rules = "macro_rules! m { () => { fn tmp() {} }; (x) => { let buf = 1; }; }";
        assert_eq!(tooling(rules).len(), 2, "items and statements in a `macro_rules!` body");
        let variables = "macro_rules! m { ($name:ident) => { fn $name(tmp: u32) {} }; }";
        assert_eq!(tooling(variables).len(), 1, "a body with `$` variables");
        let repeated = "macro_rules! m { ($($x:ident),*) => { $( fn $x(buf: u32) {} )* }; }";
        assert_eq!(tooling(repeated).len(), 1, "a repetition, read once");
        let separated = "macro_rules! m { () => { $( let a = 1; )+ $( fn tmp() {} );? }; }";
        assert_eq!(tooling(separated).len(), 1, "separators and operators dropped");
        let bare = "macro_rules! m { () => { fn val() -> u32 { $ } }; }";
        assert_eq!(tooling(bare), none, "a lone `$` stays, and the body does not parse");
        assert_eq!(tooling("macro_rules! tmp_rules { () => {}; }").len(), 1, "the macro's name");
        assert_eq!(tooling("fn a() { m!(let tmp = 1;); }").len(), 1, "statements in a call");
        let arms = "fn a() { m!(=> tmp); n!(a => { fn tmp() {} }); }";
        assert_eq!(tooling(arms).len(), 1, "a call's arms; an arrow before no group reads nothing");
        let mixed = "fn a() { n!(x, { let tmp = 1; } => { let buf = 2; }); }";
        assert_eq!(tooling(mixed).len(), 1, "what precedes an arrow is not read");
        let crate_file = |text: &str| naming_at("crates/solver/src/example.rs", text);
        let pattern = "fn a() { matches!(b, Some(max_len) | Ok(tmp)); }";
        assert_eq!(crate_file(pattern).len(), 2, "the bindings of a `matches!` pattern");
        let guarded = "fn a() { core::matches!(b, Some(max_len) if max_len > c(|val| val),); }";
        assert_eq!(crate_file(guarded).len(), 2, "with a guard, its closure, and a comma");
        let raw = "fn a() { r#matches!(b, Some(tmp)); }";
        assert_eq!(crate_file(raw).len(), 1, "a raw `r#matches!`");
        let visibility = "macro_rules! m { ($vis:vis $name:ident) => \
                          { $vis struct $name { max_len: usize } }; }";
        assert_eq!(crate_file(visibility).len(), 1, "a body whose `$vis` declares no name");
        let nested = "macro_rules! m { ($($v:vis),*) => { $( $v fn buf() {} )* }; }";
        assert_eq!(tooling(nested).len(), 1, "a `$v:vis` declared inside a repetition");
        let other_kind = "macro_rules! m { ($v:ident) => { struct $v { tmp: usize } }; }";
        assert_eq!(tooling(other_kind).len(), 1, "only a `vis` fragment is left out");
        let large = format!("macro_rules! m {{ () => {{ {} }}; }}", "a; ".repeat(50_001));
        assert_eq!(tooling(&large), [("abbreviation", 1)], "an arm too large to read");
        let messages = naming_messages(&large);
        assert!(messages[0].contains("too large for the naming rules"), "{messages:?}");
        let wide = format!("macro_rules! m {{ ({}) => {{}}; }}", "a, ".repeat(50_001));
        assert_eq!(tooling(&wide).len(), 1, "a matcher too large to read");
        let per_arm = "macro_rules! m { ($vis:vis) => {}; \
                       ($vis:ident) => { struct $vis { max_len: usize } }; }";
        assert_eq!(crate_file(per_arm).len(), 1, "a `$vis:vis` in another arm leaves `$vis`");
    }

    // Goal: a `macro_rules!` body that parses as none of items, expressions or statements is
    // read as named fields, match arms or parameters; and a call of a `macro_rules!` macro
    // defined before it in the file declares the names that it passes to the body to declare,
    // not those that the body only uses; a call too large to match is reported.
    #[test]
    fn naming_rules_read_macro_fragments_and_passed_names() {
        let tooling = |text: &str| naming_at("xtask/src/example.rs", text);
        let crate_file = |text: &str| naming_at("crates/solver/src/example.rs", text);
        let none: [(&str, u32); 0] = [];
        let fields = "macro_rules! m { ($f:ident) => { pub $f: u32, pub tmp_len: u32, }; }";
        assert_eq!(tooling(fields).len(), 1, "a body of named fields");
        let match_arms = "macro_rules! m { () => { Some(val) => 1, None => 2, }; }";
        assert_eq!(tooling(match_arms).len(), 1, "a body of match arms");
        let parameters = "macro_rules! m { () => { buf: &[u8], mut pos: u32 }; }";
        assert_eq!(tooling(parameters).len(), 1, "a body of parameters");
        assert_eq!(tooling("macro_rules! m { () => { a b }; }"), none, "none of these");
        let make = "macro_rules! make { ($name:ident) => { fn $name() {} }; }\nmake!(tmp);";
        assert_eq!(tooling(make), [("abbreviation", 2)], "a name that a call passes");
        let earlier = "make!(tmp);\nmacro_rules! make { ($name:ident) => { fn $name() {} }; }";
        assert_eq!(tooling(earlier), none, "a call before the definition");
        let used = "macro_rules! show { ($name:ident) => { f($name) }; }\nfn a() { show!(tmp); }";
        assert_eq!(tooling(used), none, "a name that the body only uses");
        let qualified = "macro_rules! m { ($($f:ident),*) => { struct S { $($f: u32,)* } }; }\n\
                         m!(cell, num_cells);";
        assert_eq!(crate_file(qualified), [("qualifier-last", 2)], "a field passed in a list");
        let large =
            format!("macro_rules! m {{ ($($x:tt)*) => {{}}; }}\nm!({});", "a; ".repeat(50_001));
        assert_eq!(tooling(&large), [("abbreviation", 2)], "a call too large to match");
        let messages = naming_messages(&large);
        assert!(messages[0].contains("this call of a macro has tokens, too large"), "{messages:?}");
    }

    // Goal: where the naming rules cannot read the names that a call passes to a macro whose
    // body declares a `$name`, they report it instead of passing it: a call that tidy's
    // reading of the arms does not match, and an item that lets the macro be called from
    // another file or through a path. A macro whose body declares no `$name` passes no names,
    // so neither is reported for it.
    #[test]
    fn naming_rules_report_names_passed_where_they_cannot_read_them() {
        let tooling = |text: &str| naming_at("xtask/src/example.rs", text);
        let none: [(&str, u32); 0] = [];
        let unread = |line: u32| vec![("abbreviation", line)];
        let make = "macro_rules! make { ($name:ident) => { fn $name() {} }; }\n";
        let nested = "macro_rules! make { ($($($x:ident)*);*) => { $( $( fn $x() {} )* )* }; }\n";
        assert_eq!(tooling(&format!("{nested}make!(tmp);")), unread(2), "a nested repetition");
        let greedy = "macro_rules! make { ($(a)* a ; $name:ident) => { fn $name() {} }; }\n";
        assert_eq!(tooling(&format!("{greedy}make!(a a ; tmp);")), unread(2), "a greedy repeat");
        let grouped = "macro_rules! make { ($t:ty [$name:ident]) => { fn $name() {} }; }\n";
        assert_eq!(tooling(&format!("{grouped}make!(u8 [tmp]);")), unread(2), "a group after `ty`");
        assert_eq!(tooling(&format!("{make}make!(cell);")), none, "a matched call is read");
        assert_eq!(tooling(&format!("{make}make!(a b);")), unread(2), "no arm matches");
        let exported = format!("#[macro_export]\n{make}");
        assert_eq!(tooling(&exported), unread(2), "`#[macro_export]`");
        assert_eq!(tooling(&format!("{make}pub(crate) use make;")), unread(2), "a `use` of it");
        assert_eq!(tooling(&format!("{make}use make as made;")), unread(2), "a renaming `use`");
        assert_eq!(tooling(&format!("{make}mod child;")), unread(2), "a module in another file");
        assert_eq!(tooling(&format!("mod child;\n{make}")), none, "a module before the macro");
        assert_eq!(tooling(&format!("{make}mod child {{}}")), none, "an inline module");
        assert_eq!(tooling("#[macro_use]\nmod child;"), unread(2), "`#[macro_use]` on a module");
        let recursive = "macro_rules! constants { () => {}; ($name:ident = $value:expr; \
                         $($rest:tt)*) => { const $name: u32 = $value; \
                         constants!($($rest)*); }; }\nconstants!(LIMIT = 1; WIDTH = 2;);";
        assert_eq!(tooling(recursive), none, "a recursive call in the macro's body");
        let conditional = format!("#[cfg_attr(test, macro_export)]\n{make}");
        assert_eq!(tooling(&conditional), unread(2), "`macro_export` through `cfg_attr`");
        let used = "#[cfg_attr(test, cfg_attr(unix, macro_use))]\nmod child;";
        assert_eq!(tooling(used), unread(2), "`macro_use` through nested `cfg_attr`s");
        let show = "#[macro_export]\nmacro_rules! show { ($name:ident) => { f($name) }; }\n";
        assert_eq!(
            tooling(&format!("{show}show!(a b);\nuse show;\nmod child;")),
            none,
            "no `$name`"
        );
        let messages = naming_messages(&format!("{nested}make!(tmp);\n{make}use make;"));
        assert!(messages[0].contains("matches none of the arms"), "{messages:?}");
        assert!(messages[1].contains("from another file or through a path"), "{messages:?}");
    }

    // Goal: `arms_match` says whether `passed_names` reads a call, the first arm that matches
    // it before any arm that stops the reading; `declares_passed_names` whether a body
    // declares a name with a `$name`, which a use of it does not.
    #[test]
    fn arms_match_tells_a_call_read_from_one_not_read() {
        let matched = |definition: &str, call: &str| {
            let tokens: proc_macro2::TokenStream =
                definition.parse().expect("the definition lexes");
            let call_tokens: proc_macro2::TokenStream = call.parse().expect("the call lexes");
            super::tokens::arms_match(&super::arrow_arms(&tokens), &call_tokens).expect("small")
        };
        let arms = "(a $x:ident) => { fn $x() {} }; ($x:ident) => { let $x = 1; };";
        assert!(matched(arms, "a tmp"), "the first arm");
        assert!(matched(arms, "tmp"), "the second arm");
        assert!(!matched(arms, "tmp buf"), "no arm matches it all");
        let nested = "($($($x:ident)*);*) => {}; ($x:ident) => { fn $x() {} };";
        assert!(!matched(nested, "tmp"), "a nested repetition stops the reading");
        assert!(matched("($x:ident) => {}; ($($($y:ident)*);*) => {};", "tmp"), "before it");
        assert!(!matched("$x:ident => { fn $x() {} };", "tmp"), "a matcher that is no group");
        assert!(!matched("($(a)* a ; $x:ident) => {};", "a a ; tmp"), "a repeat given back");
        let declares = |definition: &str| {
            let tokens: proc_macro2::TokenStream =
                definition.parse().expect("the definition lexes");
            super::tokens::declares_passed_names(&super::arrow_arms(&tokens)).expect("small")
        };
        assert!(declares("() => {}; ($x:ident) => { struct $x; };"), "a later arm declares");
        assert!(!declares("($x:ident) => { f($x); let a = $x; };"), "uses declare nothing");
    }

    // Goal: a parameter that is not a callback may not follow one; a callback is a function
    // pointer, an `impl` or `dyn` `Fn`, `FnMut` or `FnOnce`, or a generic parameter that one of
    // them bounds, behind references, parentheses, `Box`, `Arc`, `Rc` and `Option`. A trait's
    // implementation keeps the trait's order.
    #[test]
    fn callbacks_last_rule_fires() {
        let fires = |text: &str| naming_at("xtask/src/example.rs", text);
        let one = [("callbacks-last", 1)];
        assert_eq!(fires("fn a(f: impl Fn(), b: u32) {}"), one, "an `impl Fn`");
        assert_eq!(fires("fn a(f: &dyn FnMut(), b: u32) {}"), one, "a `&dyn FnMut`");
        assert_eq!(fires("fn a(f: &mut (dyn FnOnce()), b: u32) {}"), one, "in parentheses");
        assert_eq!(fires("fn a(f: Box<dyn Fn()>, b: u32) {}"), one, "in a `Box`");
        assert_eq!(fires("fn a(f: fn(), b: u32) {}"), one, "a function pointer");
        assert_eq!(fires("fn a<F: Fn()>(f: F, b: u32) {}"), one, "a bounded generic");
        assert_eq!(fires("fn a<F>(f: F, b: u32) where F: core::ops::Fn() {}"), one, "`where`");
        assert_eq!(fires("fn a(b: u32, f: fn(), c: u32) {}"), one, "in the middle");
        assert_eq!(fires("impl S { fn a(&self, f: fn(), b: u32) {} }"), one, "a method");
        assert_eq!(fires("trait T { fn a(&self, f: fn(), b: u32); }"), one, "a trait's own");
        let none: [(&str, u32); 0] = [];
        assert_eq!(fires("fn a(b: u32, f: impl Fn(), g: fn()) {}"), none, "callbacks last");
        assert_eq!(fires("fn a(&self, f: fn()) {}"), none, "after the receiver");
        assert_eq!(fires("fn a<F: Clone>(f: F, b: u32) {}"), none, "a generic, not a callback");
        assert_eq!(fires("fn a<F>(f: F, b: u32) where F: Clone {}"), none, "nor bounded later");
        assert_eq!(fires("fn a<F>(f: F, b: u32) where Vec<F>: Fn() {}"), none, "not a name");
        assert_eq!(fires("fn a(f: Box<u32>, g: Box<'static>, b: u32) {}"), none, "a `Box`");
        assert_eq!(fires("fn a(f: Arc<u32>, g: Rc<str>, h: Option<u32>) {}"), none, "other boxes");
        assert_eq!(fires("fn a(f: impl Clone, g: &dyn Debug, b: u32) {}"), none, "other traits");
        assert_eq!(fires("fn a(f: Option<fn()>, b: u32) {}"), one, "in an `Option`");
        assert_eq!(fires("fn a(f: Arc<dyn Fn()>, b: u32) {}"), one, "in an `Arc`");
        assert_eq!(fires("fn a(f: Rc<dyn FnMut()>, b: u32) {}"), one, "in an `Rc`");
        assert_eq!(fires("fn a(f: Option<Box<dyn Fn()>>, b: u32) {}"), one, "nested wrappers");
        assert_eq!(fires("fn a(f: Vec<fn()>, b: u32) {}"), none, "a callback inside another type");
        assert_eq!(fires("fn a(f: (u32, u32), b: [u32; 2]) {}"), none, "neither");
        let deep = "fn a(f: &&&&&&&&&&fn(), b: u32) {}";
        assert_eq!(fires(deep), none, "too deep to unwrap: the walk is bounded");
        assert_eq!(fires("impl T for S { fn a(&self, f: fn(), b: u32) {} }"), none, "dictated");
        let visit = "impl Visit for S { fn a(&self, f: fn(), b: u32) {} }";
        assert_eq!(fires(visit), none, "a trait that names no parameter still sets their order");
        let two = "fn a<G: Fn(), F: Fn()>(g: G, f: F, b: u32) where G: FnOnce() {}";
        assert_eq!(fires(two), one, "two generics, one bounded twice");
        let twice = "fn a<F: Fn()>(f: F, b: u32) where F: FnOnce() {}";
        assert_eq!(fires(twice), one, "a generic bounded inline and in the `where` clause");
        let outer = "impl<T> S<T> { fn a(&self, value: u32) where T: Fn() {} }";
        assert_eq!(fires(outer), none, "a `where` clause on the block's generic");
        let solver = "trait Solver<F: Fn(f64) -> f64> { fn step(&self, flux: F, dt: f64); }";
        assert_eq!(fires(solver), one, "a callback generic declared on the trait");
        let block = "impl<F: Fn(u32)> Cache<F> { fn get(&self, f: F, key: u32) {} }";
        assert_eq!(fires(block), one, "a callback generic declared on the `impl` block");
        let block_where = "impl<F> Cache<F> where F: FnMut() { fn get(&self, f: F, key: u32) {} }";
        assert_eq!(fires(block_where), one, "bounded in the block's `where` clause");
        let after = "impl<F: Fn()> Cache<F> {}\nfn get<F: Clone>(f: F, key: u32) {}";
        assert_eq!(fires(after), none, "the block's generics end with the block");
        let nested = "impl<F: Fn()> Cache<F> { fn run(&self) { fn helper<F>(f: F, n: u32) {} } }";
        assert_eq!(fires(nested), none, "nor reach an item nested in a method's body");
        let in_default = "trait T<F: Fn()> { fn run(&self) { fn helper<F>(f: F, n: u32) {} } }";
        assert_eq!(fires(in_default), none, "nor one nested in a trait's default method");
        let method_where = "impl<T> S<T> { fn a(&self, f: T, value: u32) where T: Fn() {} }";
        assert_eq!(fires(method_where), one, "the method's `where` clause on the block's generic");
        assert_eq!(naming_at("lints/ui/a.rs", "fn a(f: fn(), b: u32) {}"), one, "test input");
        let messages = naming_messages("fn walk(visit: fn(), (a, b): (u32, u32), depth: u32) {}");
        assert_eq!(messages.len(), 1, "one report per function: {messages:?}");
        assert!(messages[0].contains("`visit` of `walk` comes before parameter 2"), "{messages:?}");
        let named = naming_messages("fn walk(visit: fn(), depth: u32) {}");
        assert!(named[0].contains("before `depth`"), "{named:?}");
    }

    // Goal: the abbreviations are tidy's alone. `clippy.toml` configures no `disallowed-names`,
    // whose lint would report a name that a trait chose and an implementation may keep
    // (ADR-20261204-1501, point 3), and tidy's sorted list holds exactly the words of Naming's
    // sentence "none contains `tmp`, ... as a word".
    #[test]
    fn abbreviations_are_tidy_s_alone() {
        let configuration = fs::read_to_string(crate::workspace_root().join("clippy.toml"))
            .expect("clippy.toml is readable");
        let configured = configuration.lines().any(|line| {
            let setting = line.split('#').next().unwrap_or_default();
            let written = setting.split_once('=').map_or("", |(key, _value)| key);
            let key = written.trim().trim_matches(['"', '\'']);
            key == "disallowed-names" || key == "disallowed_names"
        });
        assert!(!configured, "clippy.toml leaves the abbreviations to tidy");
        let words: Vec<&str> = super::ABBREVIATIONS.iter().map(|(short, _long)| *short).collect();
        assert!(words.is_sorted(), "tidy's list is sorted");
        let guide = fs::read_to_string(crate::workspace_root().join("docs/TIGER_STYLE.md"))
            .expect("the style guide is readable");
        let (_before, after) = guide.split_once("none contains ").expect("Naming's list");
        let (list, _rest) = after.split_once(" as a word").expect("the list ends");
        let mut listed: Vec<&str> = list.split('`').skip(1).step_by(2).collect();
        listed.sort_unstable();
        assert_eq!(listed, words, "Naming and tidy forbid the same words");
    }

    // Goal: `clippy.toml` allows exactly the equation symbols of up to two characters that
    // Naming lists as short names, at the threshold that reports other names that short (but
    // those `min_ident_chars` spares, such as generic parameters), so adding `dt` or
    // `id` to the allowed list alone, or a short symbol to Naming alone, is seen here.
    #[test]
    fn short_names_are_naming_s_symbols() {
        let root = crate::workspace_root();
        let configuration =
            fs::read_to_string(root.join("clippy.toml")).expect("clippy.toml is readable");
        let value = |key: &str| -> String {
            let line = configuration.lines().find(|line| line.starts_with(key)).expect("the key");
            let (_key, value) = line.split_once('=').expect("a key = value line");
            value.trim().to_owned()
        };
        assert_eq!(value("min-ident-chars-threshold"), "2", "names of up to two characters");
        let allowed = value("allowed-idents-below-min-chars");
        let mut configured: Vec<&str> = allowed.split('"').skip(1).step_by(2).collect();
        configured.sort_unstable();
        let guide = fs::read_to_string(root.join("docs/TIGER_STYLE.md")).expect("the guide");
        let (_before, after) = guide.split_once("referenced equations**").expect("the symbols");
        let (list, _rest) = after.split_once(')').expect("the list ends");
        let mut symbols: Vec<&str> = list
            .split('`')
            .skip(1)
            .step_by(2)
            .filter(|symbol| symbol.chars().count() <= 2)
            .collect();
        symbols.sort_unstable();
        assert_eq!(configured, symbols, "clippy.toml allows exactly Naming's short symbols");
    }

    /// The path and line of each `callbacks-last-imported` report on a crate `crates/demo`
    /// whose files are `files`, each a path below `crates/demo/src/` and its text.
    fn imported(name: &str, files: &[(&str, &str)]) -> Vec<(String, u32)> {
        let scratch = Scratch::new(name);
        scratch.write("crates/demo/Cargo.toml", "[package]\nname = \"demo\"\n");
        for (relative, text) in files {
            scratch.write(&format!("crates/demo/src/{relative}"), text);
        }
        let paths = files_below(scratch.root(), Path::new("")).expect("readable");
        let violations = super::imported_callbacks(scratch.root(), &paths).expect("readable");
        assert!(violations.iter().all(|violation| violation.rule == "callbacks-last-imported"));
        let shown = |violation: &Violation| {
            let path = violation.path.to_string_lossy();
            (path.trim_start_matches("crates/demo/src/").to_owned(), violation.line)
        };
        violations.iter().map(shown).collect()
    }

    // Goal: `callbacks-last-imported` reads a parameter's type through an alias that another
    // file of the crate declares, reached through a `use`, renamed or not, or a `crate::`,
    // `super::` or module path, with its type arguments bound, from a file below another.
    #[test]
    fn callbacks_last_imported_reads_another_file_s_alias() {
        let types = ("types.rs", "pub type Hook = fn(u32);\npub type Hold<T> = Box<T>;\n");
        let fires = |name: &str, lib: &str| imported(name, &[("lib.rs", lib), types]);
        let run = "pub fn run(hook: Hook, count: u32) {}\n";
        let used = format!("mod types;\nuse crate::types::Hook;\n{run}");
        assert_eq!(fires("imported-use", &used), [("lib.rs".to_owned(), 3)], "a `use`");
        let renamed =
            "mod types;\nuse types::Hook as Callback;\nfn run(hook: Callback, n: u8) {}\n";
        assert_eq!(fires("imported-rename", renamed), [("lib.rs".to_owned(), 3)], "a rename");
        let pathed = "mod types;\nfn run(hook: crate::types::Hook, count: u32) {}\n";
        assert_eq!(fires("imported-crate", pathed), [("lib.rs".to_owned(), 2)], "`crate::`");
        let module = "mod types;\nfn run(hook: types::Hook, count: u32) {}\n";
        assert_eq!(fires("imported-module", module), [("lib.rs".to_owned(), 2)], "a module");
        let held = "mod types;\nfn run(hook: types::Hold<fn()>, count: u32) {}\n";
        assert_eq!(fires("imported-held", held), [("lib.rs".to_owned(), 2)], "a type argument");
        let below = "use super::types::Hook;\npub fn run(hook: Hook, count: u32) {}\n";
        let nested = imported(
            "imported-super",
            &[("lib.rs", "mod types;\nmod a;\n"), types, ("a.rs", "mod b;\n"), ("a/b.rs", below)],
        );
        assert_eq!(nested, [], "`super` of `a::b` is `a`, which declares no `types`");
        let above = "use super::super::types::Hook;\npub fn run(hook: Hook, count: u32) {}\n";
        let reached = imported(
            "imported-super-super",
            &[("lib.rs", "mod types;\nmod a;\n"), types, ("a.rs", "mod b;\n"), ("a/b.rs", above)],
        );
        assert_eq!(reached, [("a/b.rs".to_owned(), 2)], "a `super::` path to the root");
    }

    // Goal: `callbacks-last-imported` reads no alias where another may take its name or the path
    // may lead elsewhere: an alias or a `mod` under `cfg`, a glob or a gated `use`, a struct, a
    // re-export, an alias of an alias, a list that `callbacks-last` reports already, a test
    // module, a file that two roots reach, a `#[path]` module and a macro invoked as an item.
    #[test]
    fn callbacks_last_imported_reads_no_uncertain_alias() {
        let hook = ("types.rs", "pub type Hook = fn(u32);\n");
        let run = "fn run(hook: Hook, count: u32) {}\n";
        let lib = |head: &str| format!("{head}{run}");
        let quiet = |name: &str, files: &[(&str, &str)]| {
            let found = imported(name, files);
            assert_eq!(found, [], "{name}: no alias is read");
        };
        let gated = ("types.rs", "#[cfg(unix)]\npub type Hook = fn(u32);\n");
        quiet("gated-alias", &[("lib.rs", &lib("mod types;\nuse types::Hook;\n")), gated]);
        let module = lib("#[cfg(unix)]\nmod types;\nuse types::Hook;\n");
        quiet("gated-module", &[("lib.rs", &module), hook]);
        let globbed = lib("mod types;\nuse types::Hook;\nuse std::fmt::*;\n");
        quiet("glob", &[("lib.rs", &globbed), hook]);
        let twice = lib("mod types;\nuse types::Hook;\n#[cfg(unix)]\nuse std::fmt::Hook;\n");
        quiet("gated-use", &[("lib.rs", &twice), hook]);
        let structure = ("types.rs", "pub struct Hook(fn(u32));\n");
        quiet("struct", &[("lib.rs", &lib("mod types;\nuse types::Hook;\n")), structure]);
        let exported = ("a.rs", "pub use crate::types::Hook;\n");
        let through = lib("mod types;\nmod a;\nuse a::Hook;\n");
        quiet("re-export", &[("lib.rs", &through), hook, exported]);
        let chained = ("types.rs", "pub type Hook = Inner;\npub type Inner = fn(u32);\n");
        quiet("chained", &[("lib.rs", &lib("mod types;\nuse types::Hook;\n")), chained]);
        let direct = "mod types;\nfn run(first: fn(u32), hook: types::Hook, count: u32) {}\n";
        quiet("reported", &[("lib.rs", direct), hook]);
        let test_module = "mod types;\n#[cfg(test)]\nmod tests {\n    use super::types::Hook;\n";
        quiet("test-module", &[("lib.rs", &format!("{test_module}    {run}}}\n")), hook]);
        let both = lib("mod types;\nuse types::Hook;\n");
        quiet("two-roots", &[("lib.rs", &both), ("main.rs", "mod types;\nfn main() {}\n"), hook]);
        let moved = lib("#[path = \"types.rs\"]\nmod types;\nuse types::Hook;\n");
        quiet("path", &[("lib.rs", &moved), hook]);
        let declared = lib("mod types;\nuse types::Hook;\nmake_items!();\n");
        quiet("macro-module", &[("lib.rs", &declared), hook]);
    }

    // Goal: `callbacks-last` binds a path's arguments to an alias's parameters as Rust does:
    // a const parameter takes its argument's slot, also when the argument is written as
    // a path, which parses as a type; a parameter that the path leaves out stands for its
    // default, read where the alias is written; a path that gives more arguments than the
    // alias has parameters, or fewer than it has without a default, binds nothing.
    #[test]
    fn callbacks_last_rule_reads_an_alias_s_const_parameters_and_defaults() {
        let fires = |text: &str| naming_at("xtask/src/example.rs", text);
        let second = [("callbacks-last", 2)];
        let third = [("callbacks-last", 3)];
        let none: [(&str, u32); 0] = [];
        let given = "type Hold<T, U = fn()> = Box<U>;\nfn walk(visit: Hold<u32>, count: u32) {}";
        assert_eq!(fires(given), second, "the issue's callback given as a default");
        let bare = "type Hold<T = fn()> = Box<T>;\nfn walk(visit: Hold, count: u32) {}";
        assert_eq!(fires(bare), second, "a path with no arguments binds every default");
        let earlier = "type Hold<T, U = T> = Option<U>;\nfn walk(visit: Hold<fn()>, count: u32) {}";
        assert_eq!(fires(earlier), second, "a default that names an earlier parameter");
        let constant = "type Hold<const N: usize, T = u32, U = u32> = Box<T>;\n\
                        fn walk<F: Fn()>(visit: Hold<N, F>, count: u32) {}";
        assert_eq!(fires(constant), second, "the issue's const argument written as a path");
        let block = "type Hold<const N: usize, T = u32> = Box<T>;\n\
                     fn walk(visit: Hold<{ 2 }, fn()>, count: u32) {}";
        assert_eq!(fires(block), second, "a const argument written as a block");
        let lifetime = "type Visit = fn();\ntype Hold<'a, const N: usize, T> = &'a T;\n\
                        fn walk(visit: Hold<'static, 2, Visit>, count: u32) {}";
        assert_eq!(fires(lifetime), third, "a lifetime takes no slot of a type or a const");
        let unread = "type Hold<const N: usize, T = u32, U = u32> = Box<U>;\n\
                      fn walk<F: Fn()>(count: Hold<N, F>, depth: u32) {}";
        assert_eq!(fires(unread), none, "`N` takes the const slot: `U` keeps u32");
        let overriding = "type Hold<T = fn()> = Box<T>;\nfn walk(count: Hold<u32>, depth: u32) {}";
        assert_eq!(fires(overriding), none, "an argument given replaces the default");
        let more = "type Hold<T = u32> = Box<T>;\nfn walk(count: Hold<fn(), u32>, depth: u32) {}";
        assert_eq!(fires(more), none, "more arguments than parameters bind nothing");
        let fewer = "type Hold<T, U> = Box<T>;\nfn walk(count: Hold<fn()>, depth: u32) {}";
        assert_eq!(fires(fewer), none, "fewer arguments than parameters without a default");
    }
}
