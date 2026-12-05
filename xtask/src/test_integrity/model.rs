//! What `test-integrity` compares: the tests of one tree, read with `syn`.
//!
//! A test is a function with `test` among its attributes, bare or inside a `cfg_attr` at any
//! depth, identified by its file, module path and name, so that a renamed or moved test counts
//! as removed. For each the model keeps the assertion macros its body invokes, the float
//! literals in it, its `ignore` and `should_panic` attributes by predicate, whether its body
//! names a way to catch a panic, and the predicates of the modules that enclose it. It also keeps
//! every constant whose name ends in `_TOLERANCE` or `_THRESHOLD`, anywhere, and the `cfg`
//! gates of test code.
//!
//! **Gates** (ADR-20261202-1021, point 4; the plan's "Skips under a `cfg` predicate"). Test code
//! is every test, every module that encloses one, every item in a module whose predicate names
//! `test`, and every file under `tests/`. A gate is a predicate there, of a `cfg`, a `cfg_attr`,
//! one nested in those or a `cfg!`, keyed by the place it gates. An item's place is its path and
//! the tokens that name it (`fn helper`), with its own predicates. Inside a function, a
//! statement's place is the function, the statement's index, the predicate's position among the
//! statement's and the statement's tokens. That is stricter than the node the predicate gates:
//! any change to a gated statement, or a shift of its index, makes its gates new, as "when in
//! doubt, it counts" asks. A `cfg` or `cfg_attr` that the check cannot split into a predicate,
//! such as `cfg` as a macro's argument, is a gate whose predicate is `?` and the tokens around
//! it. The bare predicate `test` is no gate, and a predicate that names `miri` is left to the
//! rule that no label lifts.
//!
//! The tokens of a syntax node are read again from the file's text, by the node's span: `syn`
//! prints a node only through `quote`, which is not a dependency of `xtask` (ADR-0001).

use std::collections::{BTreeMap, BTreeSet};
use std::mem;
use std::str::FromStr;

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Attribute, Lit};

use super::{GROUPS_MAX, sequences};

/// Where something stands: a file, relative to the root, and a line, from 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Spot {
    /// The file.
    pub path: String,
    /// The line.
    pub line: u32,
}

/// What a `should_panic` expects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Expected {
    /// No `expected`: any panic passes.
    Absent,
    /// A string literal, read through its escapes.
    Text(String),
    /// Something the check cannot read as a string literal, by its tokens.
    Unread(String),
}

/// One `should_panic` of a test, under its predicate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShouldPanic {
    /// The predicates of the `cfg_attr`s around it, empty for the bare attribute.
    pub predicate: String,
    /// What it expects.
    pub expected: Expected,
}

/// One test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Test {
    /// Where its name stands.
    pub spot: Spot,
    /// The assertion macros its body invokes, at any depth.
    pub assertions: u32,
    /// Its float literals, each by its value's bits where it parses, sorted.
    pub floats: Vec<String>,
    /// The predicates of its `ignore` attributes, empty for a bare one.
    pub ignores: BTreeSet<String>,
    /// Its `should_panic` attributes.
    pub should_panics: Vec<ShouldPanic>,
    /// True if its body names `catch_unwind` or an identifier that begins with `spawn`.
    pub catches_panics: bool,
    /// The gates of the modules that enclose it.
    pub enclosing_gates: Vec<String>,
}

/// A constant whose name ends in `_TOLERANCE` or `_THRESHOLD`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Constant {
    /// Where its name stands.
    pub spot: Spot,
    /// The tokens of its value.
    pub value: String,
}

/// The tests, constants and gates of one tree.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Model {
    /// The tests, by identity.
    pub tests: BTreeMap<String, Test>,
    /// The constants, by identity.
    pub constants: BTreeMap<String, Constant>,
    /// The gates of test code, as (place, predicate), with where each stands.
    pub gates: BTreeMap<(String, String), Spot>,
}

/// The model of the Rust files `files`, each a path relative to the root and its text. A file
/// that `syn` cannot parse adds nothing, so its tests in the other tree read as removed or new.
pub(crate) fn model(files: &[(String, String)]) -> Model {
    let mut model = Model::default();
    for (path, text) in files {
        let Ok(file) = syn::parse_file(text) else {
            continue;
        };
        let source = Source::new(text);
        let mut reader = Reader {
            path,
            source: &source,
            in_tests: super::walk::is_under_tests(path),
            modules: Vec::new(),
            scope: Vec::new(),
            pending: Vec::new(),
            model: &mut model,
        };
        reader.read(&file);
    }
    assert!(model.tests.values().all(|test| test.spot.line > 0), "lines count from 1");
    model
}

/// A file's text, with where each line starts, to read a node's tokens again by its span.
pub(crate) struct Source<'text> {
    /// The text.
    text: &'text str,
    /// The byte where each line starts.
    line_starts: Vec<usize>,
}

impl<'text> Source<'text> {
    /// The source `text`.
    pub(crate) fn new(text: &'text str) -> Self {
        let mut line_starts = vec![0];
        line_starts.extend(text.match_indices('\n').map(|(offset, _)| offset + 1));
        let forward = line_starts.array_windows().all(|[first, second]| first < second);
        assert!(forward, "lines run forward");
        Self { text, line_starts }
    }

    /// The byte of the line and column `place`, which `proc_macro2` counts from line 1 and
    /// character 0.
    fn byte(&self, place: proc_macro2::LineColumn) -> usize {
        let index = place.line.saturating_sub(1);
        let start = self.line_starts.get(index).copied().unwrap_or(self.text.len());
        let line = self.text.get(start..).unwrap_or_default();
        let offset = line.char_indices().nth(place.column).map_or(line.len(), |(byte, _)| byte);
        start + offset
    }

    /// The tokens that `span` covers, lexed again; none if they do not lex on their own.
    pub(crate) fn tokens(&self, span: Span) -> TokenStream {
        let (start, end) = (self.byte(span.start()), self.byte(span.end()));
        assert!(start <= end, "a span runs forward");
        let slice = self.text.get(start..end).unwrap_or_default();
        TokenStream::from_str(slice).unwrap_or_default()
    }
}

/// A module that the reader is inside.
struct Module {
    /// Its gates.
    gates: Vec<String>,
    /// True if one of its predicates names `test`, which makes everything in it test code.
    names_test: bool,
}

/// A module's gate, which counts only if the module turns out to enclose a test.
struct PendingGate {
    /// The module's identity followed by `::`, which a test inside it starts with.
    prefix: String,
    /// The gate.
    gate: (String, String),
    /// Where it stands.
    spot: Spot,
}

/// Reads one file into the model, through `syn::visit` under the tooling exception that
/// `tidy::rust_source` states.
struct Reader<'model> {
    /// The file, relative to the root.
    path: &'model str,
    /// The file's text.
    source: &'model Source<'model>,
    /// True for a file under `tests/`, which is test code throughout.
    in_tests: bool,
    /// The modules around the item being read, the file itself first.
    modules: Vec<Module>,
    /// The names of the modules, impls, traits and functions around the item being read.
    scope: Vec<String>,
    /// The modules' gates, kept until the file is read.
    pending: Vec<PendingGate>,
    /// The model being built.
    model: &'model mut Model,
}

impl Reader<'_> {
    /// Reads `file`, then keeps each pending module gate whose module encloses a test.
    fn read(&mut self, file: &syn::File) {
        let predicates = self.attribute_predicates(&file.attrs);
        self.enter_module("file", &predicates, 1);
        self.visit_file(file);
        let _: Option<Module> = self.modules.pop();
        for pending in mem::take(&mut self.pending) {
            if self.model.tests.keys().any(|test| test.starts_with(&pending.prefix)) {
                let _: Option<Spot> = self.model.gates.insert(pending.gate, pending.spot);
            }
        }
        assert!(self.modules.is_empty(), "every module was left");
        assert!(self.scope.is_empty(), "every scope was left");
    }

    /// True while the reader is inside test code by its modules or its file.
    fn in_test_code(&self) -> bool {
        self.in_tests || self.modules.iter().any(|module| module.names_test)
    }

    /// The identity of the item `name` in the current scope.
    fn identity(&self, name: &str) -> String {
        let mut parts = vec![self.path.to_owned()];
        parts.extend(self.scope.iter().cloned());
        parts.push(name.to_owned());
        parts.join("::")
    }

    /// Enters the module `name` with `predicates` at `line`, and records its gates: at once in
    /// test code, otherwise once the file shows that the module encloses a test.
    fn enter_module(&mut self, name: &str, predicates: &[String], line: u32) {
        let names_test = predicates.iter().any(|predicate| names(predicate, "test"));
        let gates = gates_only(predicates);
        let place = format!("{} mod [{}]", self.identity(name), predicates.join("; "));
        let spot = Spot { path: self.path.to_owned(), line };
        let is_test_code = self.in_test_code() || names_test;
        let prefix = format!("{}::", self.identity(name));
        for predicate in &gates {
            let gate = (place.clone(), predicate.clone());
            if is_test_code {
                let _: Option<Spot> = self.model.gates.insert(gate, spot.clone());
            } else {
                self.pending.push(PendingGate { prefix: prefix.clone(), gate, spot: spot.clone() });
            }
        }
        self.modules.push(Module { gates, names_test });
    }

    /// Records the gates of the item named `naming` with `predicates` at `line`.
    fn item_gates(&mut self, naming: &str, predicates: &[String], line: u32) {
        let place = format!("{} [{}]", self.identity(naming), predicates.join("; "));
        let spot = Spot { path: self.path.to_owned(), line };
        for predicate in gates_only(predicates) {
            let _: Option<Spot> = self.model.gates.insert((place.clone(), predicate), spot.clone());
        }
    }

    /// Records the gates in the statements of the function `function`'s `block`.
    fn statement_gates(&mut self, function: &str, block: &syn::Block) {
        for (index, statement) in block.stmts.iter().enumerate() {
            let tokens = self.source.tokens(statement.span());
            let line = line_of(statement.span());
            let predicates = token_predicates(tokens.clone()).into_iter().enumerate();
            for (position, predicate) in predicates.filter(|(_, predicate)| is_gate(predicate)) {
                let place = format!("{function} #{index}.{position} {tokens}");
                let spot = Spot { path: self.path.to_owned(), line };
                let _: Option<Spot> = self.model.gates.insert((place, predicate), spot);
            }
        }
    }

    /// The predicates of `attributes`.
    fn attribute_predicates(&self, attributes: &[Attribute]) -> Vec<String> {
        let tokens = attributes.iter().map(|attribute| self.source.tokens(attribute.span()));
        token_predicates(tokens.collect())
    }

    /// The tokens inside each of `attributes`' brackets.
    fn attribute_tokens(&self, attributes: &[Attribute]) -> Vec<TokenStream> {
        bracket_contents(self.source, attributes)
    }

    /// Adds the test `node`, named `identity`, to the model.
    fn add_test(&mut self, identity: &str, node: &syn::ItemFn) {
        let (ignores, should_panics) = skips(&self.attribute_tokens(&node.attrs));
        let body = self.source.tokens(node.block.span());
        let enclosing_gates = self.modules.iter().flat_map(|module| module.gates.clone()).collect();
        let test = Test {
            spot: Spot { path: self.path.to_owned(), line: line_of(node.sig.ident.span()) },
            assertions: assertions(body.clone()),
            floats: floats(body.clone()),
            ignores,
            should_panics,
            catches_panics: catches_panics(body),
            enclosing_gates,
        };
        let key =
            (1..GROUPS_MAX)
                .map(|copy| {
                    if copy == 1 {
                        identity.to_owned()
                    } else {
                        format!("{identity} (copy {copy})")
                    }
                })
                .find(|key| !self.model.tests.contains_key(key))
                .unwrap_or_else(|| panic!("more than {GROUPS_MAX} tests named {identity}"));
        let _: Option<Test> = self.model.tests.insert(key, test);
    }

    /// Adds the constant `name` with the value spanning `value`, if its name marks it as a
    /// tolerance or a threshold.
    fn add_constant(&mut self, name: &syn::Ident, value: Span) {
        let text = name.to_string();
        if !text.ends_with("_TOLERANCE") && !text.ends_with("_THRESHOLD") {
            return;
        }
        let spot = Spot { path: self.path.to_owned(), line: line_of(name.span()) };
        let constant = Constant { spot, value: self.source.tokens(value).to_string() };
        let _: Option<Constant> = self.model.constants.insert(self.identity(&text), constant);
    }
}

impl<'ast> Visit<'ast> for Reader<'_> {
    fn visit_item(&mut self, node: &'ast syn::Item) {
        let is_own = matches!(node, syn::Item::Fn(_) | syn::Item::Mod(_));
        if !is_own && self.in_test_code() {
            let (attributes, naming) = leading_attributes(self.source.tokens(node.span()));
            self.item_gates(&naming, &token_predicates(attributes), line_of(node.span()));
        }
        visit::visit_item(self, node);
    }

    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        let predicates = self.attribute_predicates(&node.attrs);
        let name = node.ident.to_string();
        self.enter_module(&name, &predicates, line_of(node.ident.span()));
        self.scope.push(name);
        visit::visit_item_mod(self, node);
        let _: Option<String> = self.scope.pop();
        let _: Option<Module> = self.modules.pop();
    }

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        let name = node.sig.ident.to_string();
        let identity = self.identity(&name);
        let is_test = is_test(&self.attribute_tokens(&node.attrs));
        if is_test {
            self.add_test(&identity, node);
        }
        if is_test || self.in_test_code() {
            let predicates = self.attribute_predicates(&node.attrs);
            self.item_gates(&format!("fn {name}"), &predicates, line_of(node.sig.ident.span()));
            self.statement_gates(&identity, &node.block);
        }
        self.scope.push(name);
        visit::visit_item_fn(self, node);
        let _: Option<String> = self.scope.pop();
    }

    fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
        self.scope.push(format!("impl {}", self.source.tokens(node.self_ty.span())));
        visit::visit_item_impl(self, node);
        let _: Option<String> = self.scope.pop();
    }

    fn visit_item_trait(&mut self, node: &'ast syn::ItemTrait) {
        self.scope.push(format!("trait {}", node.ident));
        visit::visit_item_trait(self, node);
        let _: Option<String> = self.scope.pop();
    }

    fn visit_item_const(&mut self, node: &'ast syn::ItemConst) {
        self.add_constant(&node.ident, node.expr.span());
        visit::visit_item_const(self, node);
    }

    fn visit_item_static(&mut self, node: &'ast syn::ItemStatic) {
        self.add_constant(&node.ident, node.expr.span());
        visit::visit_item_static(self, node);
    }

    fn visit_impl_item_const(&mut self, node: &'ast syn::ImplItemConst) {
        self.add_constant(&node.ident, node.expr.span());
        visit::visit_impl_item_const(self, node);
    }

    fn visit_trait_item_const(&mut self, node: &'ast syn::TraitItemConst) {
        if let Some((_, value)) = &node.default {
            self.add_constant(&node.ident, value.span());
        }
        visit::visit_trait_item_const(self, node);
    }
}

/// The tokens inside the brackets of each of `attributes`, read from `source`.
pub(crate) fn bracket_contents(source: &Source<'_>, attributes: &[Attribute]) -> Vec<TokenStream> {
    let inner = |attribute: &Attribute| match source.tokens(attribute.span()).into_iter().last() {
        Some(TokenTree::Group(group)) => group.stream(),
        _ => TokenStream::new(),
    };
    let contents: Vec<TokenStream> = attributes.iter().map(inner).collect();
    assert_eq!(contents.len(), attributes.len(), "one content per attribute");
    contents
}

/// The outer attributes at the start of an item's tokens `tokens`, and the tokens that name the
/// item: those after the attributes, up to its first brace, `=` or `;`.
fn leading_attributes(tokens: TokenStream) -> (TokenStream, String) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut attributes = TokenStream::new();
    let mut rest = trees.as_slice();
    for _ in 0..trees.len() {
        let [pound, TokenTree::Group(group), tail @ ..] = rest else {
            break;
        };
        if !is_punct(pound, '#') || group.delimiter() != Delimiter::Bracket {
            break;
        }
        attributes.extend([pound.clone(), TokenTree::Group(group.clone())]);
        rest = tail;
    }
    let is_end = |tree: &&TokenTree| {
        let is_body =
            matches!(tree, TokenTree::Group(group) if group.delimiter() == Delimiter::Brace);
        is_body || is_punct(tree, '=') || is_punct(tree, ';')
    };
    let naming: Vec<String> =
        rest.iter().take_while(|tree| !is_end(tree)).map(ToString::to_string).collect();
    (attributes, naming.join(" "))
}

/// The predicates in `tokens`, at any depth: of `cfg(..)`, `cfg_attr(..)` and `cfg!(..)`. A
/// `cfg` or `cfg_attr` that is none of these is the predicate `?` and the tokens around it, so
/// that a form the check cannot split still counts.
pub(crate) fn token_predicates(tokens: TokenStream) -> Vec<String> {
    let mut found = Vec::new();
    for sequence in sequences(tokens) {
        for (index, tree) in sequence.iter().enumerate() {
            let name = ident_name(tree);
            if name.as_deref() != Some("cfg") && name.as_deref() != Some("cfg_attr") {
                continue;
            }
            let next = sequence.get(index + 1);
            let is_bang = next.is_some_and(|after| is_punct(after, '!'));
            let predicate = match (next, sequence.get(index + 2)) {
                (Some(TokenTree::Group(group)), _)
                    if group.delimiter() == Delimiter::Parenthesis =>
                {
                    split_commas(group.stream()).first().map(ToString::to_string)
                }
                (_, Some(TokenTree::Group(group))) if is_bang && name.as_deref() == Some("cfg") => {
                    Some(group.stream().to_string())
                }
                _ => None,
            };
            let whole: TokenStream = sequence.iter().cloned().collect();
            found.push(predicate.unwrap_or_else(|| format!("? {whole}")));
        }
    }
    found
}

/// The name of `tree` if it is an identifier, its raw prefix left out.
fn ident_name(tree: &TokenTree) -> Option<String> {
    let TokenTree::Ident(ident) = tree else {
        return None;
    };
    let name = ident.to_string();
    Some(name.strip_prefix("r#").map_or(name.clone(), str::to_owned))
}

/// The parts of `tokens` between its top-level commas, a trailing empty part left out.
fn split_commas(tokens: TokenStream) -> Vec<TokenStream> {
    let mut parts = vec![TokenStream::new()];
    for tree in tokens {
        if is_punct(&tree, ',') {
            parts.push(TokenStream::new());
            continue;
        }
        if let Some(last) = parts.last_mut() {
            last.extend([tree]);
        }
    }
    if parts.last().is_some_and(TokenStream::is_empty) {
        let _: Option<TokenStream> = parts.pop();
    }
    parts
}

/// One attribute inside brackets or a `cfg_attr`: the last segment of its path, the tokens of
/// its parenthesised arguments, and the tokens after its `=`.
struct Piece {
    /// The last segment of its path.
    name: String,
    /// The inside of its parentheses, if it has them.
    arguments: Option<TokenStream>,
    /// What follows its `=`, if it has one.
    value: Option<TokenStream>,
}

/// The attribute `tokens` as a [`Piece`], or `None` if it does not start with a path.
fn piece(tokens: &TokenStream) -> Option<Piece> {
    let trees: Vec<TokenTree> = tokens.clone().into_iter().collect();
    let path_end = trees.iter().position(|tree| !is_punct(tree, ':') && ident_name(tree).is_none());
    let path = trees.get(..path_end.unwrap_or(trees.len()))?;
    let name = path.iter().rev().find_map(ident_name)?;
    let rest = trees.get(path.len()..).unwrap_or_default();
    let arguments = match rest.first() {
        Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Parenthesis => {
            Some(group.stream())
        }
        _ => None,
    };
    let value = rest
        .first()
        .filter(|tree| is_punct(tree, '='))
        .map(|_| rest.iter().skip(1).cloned().collect());
    Some(Piece { name, arguments, value })
}

/// The gates among `predicates`.
fn gates_only(predicates: &[String]) -> Vec<String> {
    predicates.iter().filter(|predicate| is_gate(predicate)).cloned().collect()
}

/// True if `predicate` is a gate: not the bare `test`, and not naming `miri`.
fn is_gate(predicate: &str) -> bool {
    predicate != "test" && !names(predicate, "miri")
}

/// True if the tokens printed as `text` hold the identifier `name`, raw or not.
fn names(text: &str, name: &str) -> bool {
    let is_name =
        |character: char| character.is_alphanumeric() || character == '_' || character == '#';
    text.split(|character: char| !is_name(character))
        .any(|word| word.strip_prefix("r#").unwrap_or(word) == name)
}

/// True if `tree` is the punctuation `character`.
pub(crate) fn is_punct(tree: &TokenTree, character: char) -> bool {
    matches!(tree, TokenTree::Punct(punct) if punct.as_char() == character)
}

/// True if the attributes whose bracket contents are `attributes` make a function a test:
/// `test` among them, bare or inside a `cfg_attr` at any depth.
pub(crate) fn is_test(attributes: &[TokenStream]) -> bool {
    let mut pending: Vec<TokenStream> = attributes.to_vec();
    for _ in 0..GROUPS_MAX {
        let Some(tokens) = pending.pop() else {
            return false;
        };
        let Some(found) = piece(&tokens) else {
            continue;
        };
        if found.name == "test" && found.value.is_none() {
            return true;
        }
        if found.name == "cfg_attr"
            && let Some(arguments) = found.arguments
        {
            pending.extend(split_commas(arguments).into_iter().skip(1));
        }
    }
    panic!("more than {GROUPS_MAX} attributes on one function");
}

/// True if `attribute` is the one allowed Miri skip, `#[cfg_attr(miri, ignore = "reason")]`:
/// its predicate exactly `miri`, exactly that one attribute, and a reason that is not empty.
pub(crate) fn is_allowed_skip(attribute: &Attribute) -> bool {
    let syn::Meta::List(list) = &attribute.meta else {
        return false;
    };
    let trees: Vec<TokenTree> = list.tokens.clone().into_iter().collect();
    let [
        TokenTree::Ident(miri),
        comma,
        TokenTree::Ident(ignore),
        equals,
        TokenTree::Literal(reason),
    ] = trees.as_slice()
    else {
        return false;
    };
    let is_reason = matches!(Lit::new(reason.clone()), Lit::Str(text) if !text.value().is_empty());
    let is_form =
        *miri == "miri" && *ignore == "ignore" && is_punct(comma, ',') && is_punct(equals, '=');
    list.path.is_ident("cfg_attr") && is_form && is_reason
}

/// The `ignore` predicates and the `should_panic`s of the attributes whose bracket contents are
/// `attributes`, each under the predicates of the `cfg_attr`s around it, joined by `; `.
fn skips(attributes: &[TokenStream]) -> (BTreeSet<String>, Vec<ShouldPanic>) {
    let mut ignores = BTreeSet::new();
    let mut should_panics = Vec::new();
    let mut pending: Vec<(TokenStream, String)> =
        attributes.iter().map(|tokens| (tokens.clone(), String::new())).collect();
    for _ in 0..GROUPS_MAX {
        let Some((tokens, predicate)) = pending.pop() else {
            return (ignores, should_panics);
        };
        let Some(found) = piece(&tokens) else {
            continue;
        };
        match found.name.as_str() {
            "ignore" => {
                let _: bool = ignores.insert(predicate);
            }
            "should_panic" => {
                should_panics.push(ShouldPanic { predicate, expected: expected(&found) });
            }
            "cfg_attr" => {
                let parts = split_commas(found.arguments.unwrap_or_default());
                let Some((inner, metas)) = parts.split_first() else {
                    continue;
                };
                let joined = if predicate.is_empty() {
                    inner.to_string()
                } else {
                    format!("{predicate}; {inner}")
                };
                pending.extend(metas.iter().map(|meta| (meta.clone(), joined.clone())));
            }
            _ => {}
        }
    }
    panic!("more than {GROUPS_MAX} attributes on one test");
}

/// What the `should_panic` `found` expects: `#[should_panic = ".."]` and
/// `#[should_panic(expected = "..")]` alike.
fn expected(found: &Piece) -> Expected {
    let read = |value: &TokenStream| {
        let trees: Vec<TokenTree> = value.clone().into_iter().collect();
        match trees.as_slice() {
            [TokenTree::Literal(literal)] => {
                if let Lit::Str(text) = Lit::new(literal.clone()) {
                    Expected::Text(text.value())
                } else {
                    Expected::Unread(value.to_string())
                }
            }
            _ => Expected::Unread(value.to_string()),
        }
    };
    match (&found.arguments, &found.value) {
        (_, Some(value)) => read(value),
        (Some(arguments), None) => {
            let parts = split_commas(arguments.clone());
            let named = parts.iter().filter_map(piece).find(|part| part.name == "expected");
            match named.and_then(|part| part.value) {
                Some(value) if parts.len() == 1 => read(&value),
                _ => Expected::Unread(arguments.to_string()),
            }
        }
        (None, None) => Expected::Absent,
    }
}

/// The assertion macros invoked in `body`, at any depth: `assert*!` and `debug_assert*!`.
fn assertions(body: TokenStream) -> u32 {
    let mut count: u32 = 0;
    for sequence in sequences(body) {
        for window in sequence.array_windows::<2>() {
            let [first, bang] = window;
            let name = ident_name(first).unwrap_or_default();
            if is_punct(bang, '!')
                && (name.starts_with("assert") || name.starts_with("debug_assert"))
            {
                count += 1;
            }
        }
    }
    count
}

/// The float literals in `body`, at any depth, each as the bits of its value where it parses
/// and as its digits otherwise, sorted.
fn floats(body: TokenStream) -> Vec<String> {
    let mut found = Vec::new();
    for sequence in sequences(body) {
        for digits in sequence.iter().filter_map(float_digits) {
            let parsed = digits.parse::<f64>();
            found.push(parsed.map_or(digits, |value| format!("{:016x}", value.to_bits())));
        }
    }
    found.sort();
    found
}

/// The digits of `tree` if it is a float literal: one with a point or an exponent, or an
/// integer with the suffix `f32` or `f64`.
fn float_digits(tree: &TokenTree) -> Option<String> {
    let TokenTree::Literal(literal) = tree else {
        return None;
    };
    let parsed = Lit::new(literal.clone());
    if let Lit::Float(float) = &parsed {
        return Some(float.base10_digits().to_owned());
    }
    if let Lit::Int(int) = &parsed
        && ["f32", "f64"].contains(&int.suffix())
    {
        return Some(int.base10_digits().to_owned());
    }
    None
}

/// True if `body` names `catch_unwind` or an identifier that begins with `spawn`, raw or not,
/// at any depth (ADR-20261202-2046, point 5).
fn catches_panics(body: TokenStream) -> bool {
    sequences(body)
        .iter()
        .flatten()
        .filter_map(ident_name)
        .any(|name| name == "catch_unwind" || name.starts_with("spawn"))
}

/// The line where `span` starts, from 1.
fn line_of(span: Span) -> u32 {
    let line = u32::try_from(span.start().line).expect("a file has fewer than 2^32 lines");
    line.max(1)
}
