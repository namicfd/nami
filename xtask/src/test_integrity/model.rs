//! What `test-integrity` compares: the tests of one tree, read with `syn`.
//!
//! A test is a function with `test` among its attributes, bare or inside a `cfg_attr` at any
//! depth, identified by its file, module path and name, so that a renamed or moved test counts
//! as removed. For each the model keeps the assertion macros its body invokes, normalised, the
//! gates of its own attributes, the float literals in it, its `ignore` and `should_panic`
//! attributes by predicate, whether its body names a way to catch a panic, and the gates of the
//! modules that enclose it, by place and
//! predicate, with its file's own gates kept apart (ADR-20261206-1321), and those that stand
//! around it on every route of module declarations down to its file. It also keeps
//! every constant whose name holds `TOLERANCE` or `THRESHOLD` as a word between underscores,
//! anywhere: `MASS_TOLERANCE`, and `PRESSURE_TOLERANCE_RELATIVE` in the qualifier-last form
//! that the naming rules ask for (ADR-0033); and the `cfg` gates of test code.
//!
//! **Gates** (ADR-20261202-1021, point 4, amended by ADR-20261205-1700; the plan's "Skips under a
//! `cfg` predicate"). Test code is every test, every module that encloses one, every item in a
//! module whose predicate requires `test` (names it outside a `not(..)`), the items and methods of
//! impls and traits there, every file under `tests/`, and every file that a module declaration in
//! test code reaches, such as `#[cfg(test)] mod tests;`. The modules that enclose a test include
//! its file and, across files, every module declared without a body on the way down to it, at any
//! depth, with the modules around each declaration; a test keeps its file's own gates apart from
//! those of the other modules around it, since a new test may stand under an unchanged file gate
//! without the label (ADR-20261206-1321). A gate is a predicate in test code, of a `cfg`, a
//! `cfg_attr`, one nested in those or a `cfg!`, keyed by the place it gates. An item's
//! place is its path and the tokens that name it (`fn helper`), with its own predicates. Inside a
//! function, a statement's place is the function, the statement's index, the predicate's position
//! among the statement's and the statement's tokens. That is stricter than the node the predicate
//! gates: any change to a gated statement, or a shift of its index, makes its gates new, as "when
//! in doubt, it counts" asks. A `cfg` or `cfg_attr` that the check cannot split into a predicate,
//! such as `cfg` as a macro's argument, is a gate whose predicate is `?` and the tokens around it.
//! The bare predicate `test` is no gate, nor is that of a `cfg_attr` that applies only [`HARMLESS`]
//! attributes, and a predicate that names `miri` is left to the rule that no label lifts.
//!
//! The tokens of a syntax node are read again from the file's text, by the node's span: `syn`
//! prints a node only through `quote`, which is not a dependency of `xtask` (ADR-0001).

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Attribute, Lit};

use super::{GROUPS_MAX, sequences};
use crate::tidy::nesting;

/// The name of the module that a file itself is: no module identifier can spell it, so the
/// place of a file's own gates differs from that of any module's, an inline `mod file` included.
const FILE: &str = "<file>";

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
    /// The assertion macros its body invokes, at any depth, each normalised to its name and
    /// condition arguments ([`assertions`]), sorted.
    pub assertions: Vec<Assertion>,
    /// Its float literals, each by its value's bits where it parses, sorted.
    pub floats: Vec<String>,
    /// The predicates of its `ignore` attributes, empty for a bare one.
    pub ignores: BTreeSet<String>,
    /// Its `should_panic` attributes.
    pub should_panics: Vec<ShouldPanic>,
    /// True if its body names `catch_unwind` or an identifier that begins with `spawn`.
    pub catches_panics: bool,
    /// The gates of its own attributes, such as `#[cfg(target_os = "linux")]` or the
    /// `feature = "slow"` of `#[cfg_attr(feature = "slow", ignore)]`, as (place, predicate),
    /// the keys under which [`Model::gates`] holds them. A new test may carry them without the
    /// label (ADR-20261217-1031).
    pub own_gates: Vec<(String, String)>,
    /// The gates of its file's own inner attributes, such as `#![cfg(unix)]`, as (place,
    /// predicate), the keys under which [`Model::gates`] holds them.
    pub file_gates: Vec<(String, String)>,
    /// The gates of the modules that enclose it, except its file's own (ADR-20261206-1321):
    /// those of the modules inside its file, and those of the files and module declarations
    /// above it, as (place, predicate), the keys under which [`Model::gates`] holds them.
    pub enclosing_gates: Vec<(String, String)>,
    /// The gates that stand around it on every route of module declarations, as (place,
    /// predicate): its file's own, those of the modules inside its file, and those of the files
    /// and module declarations above it that every route of declarations down to its file
    /// carries ([`required_gates`]).
    pub required_gates: BTreeSet<(String, String)>,
}

/// One assertion macro that a test invokes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Assertion {
    /// Its name and condition arguments, normalised ([`normalised_assertion`]).
    pub text: String,
    /// The float literals in its condition arguments, as [`Test::floats`] keeps them, sorted.
    pub floats: Vec<String>,
}

/// A constant whose name holds `TOLERANCE` or `THRESHOLD` as a word.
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
/// that `syn` cannot parse adds nothing, so its tests in the other tree read as removed or new;
/// a new or changed head file that does not parse is a finding of its own (`unparsed` in the
/// parent module).
///
/// A file that a module declaration in test code reaches, such as `#[cfg(test)] mod tests;`, is
/// test code throughout. Which files those are shows only once the files that declare them are
/// read, so the files are read again until no new one is reached; each round reaches at least
/// one more file, so there are at most as many rounds as files.
pub(crate) fn model(files: &[(String, String)]) -> Model {
    let parsed: Vec<(&str, Source<'_>, syn::File)> = files
        .iter()
        .filter_map(|(path, text)| {
            let file = nesting::parse_file(text).ok()?;
            Some((path.as_str(), Source::new(text), file))
        })
        .collect();
    let mut test_files: BTreeSet<String> = BTreeSet::new();
    for _ in 0..=parsed.len() {
        let (model, declared) = read_all(&parsed, &test_files);
        let reached: BTreeSet<String> = declared
            .into_iter()
            .filter(|declaration| declaration.in_test_code)
            .flat_map(|declaration| declaration.files)
            .collect();
        if reached.is_subset(&test_files) {
            assert!(model.tests.values().all(|test| test.spot.line > 0), "lines count from 1");
            return model;
        }
        test_files.extend(reached);
    }
    panic!("the files that test code reaches grew in more rounds than there are files");
}

/// The model of the parsed files `parsed`, each a path, its source and its syntax tree, where
/// `test_files` are test code throughout; and every module declaration without a body in them.
/// A module's gate counts once a test stands in it, in any of the files.
fn read_all(
    parsed: &[(&str, Source<'_>, syn::File)],
    test_files: &BTreeSet<String>,
) -> (Model, Vec<Declared>) {
    let mut model = Model::default();
    let mut pending = Vec::new();
    let mut declared = Vec::new();
    for (path, source, file) in parsed {
        let mut reader = Reader {
            path,
            source,
            in_tests: super::walk::is_under_tests(path) || test_files.contains(*path),
            modules: Vec::new(),
            scope: Vec::new(),
            pending: &mut pending,
            declared: &mut declared,
            model: &mut model,
        };
        reader.read(file);
    }
    for gate in pending {
        if model.tests.keys().any(|test| test.starts_with(&gate.prefix)) {
            let _: Option<Spot> = model.gates.insert(gate.gate, gate.spot);
        }
    }
    let inherited = inherited_gates(&declared);
    let required = required_gates(&declared, &inherited);
    for test in model.tests.values_mut() {
        let own = test.file_gates.iter().chain(&test.enclosing_gates).cloned();
        test.required_gates = own.collect();
        test.required_gates.extend(required.get(&test.spot.path).into_iter().flatten().cloned());
        let Some(gates) = inherited.get(&test.spot.path) else {
            continue;
        };
        test.enclosing_gates.extend(gates.keys().cloned());
        model.gates.extend(gates.iter().map(|(gate, spot)| (gate.clone(), spot.clone())));
    }
    assert!(model.gates.values().all(|spot| spot.line > 0), "lines count from 1");
    (model, declared)
}

/// The gates that enclose each file through the module declarations `declared`, at any depth:
/// those of every module around a declaration, its file's own included, and of the declaration
/// itself, passed down to the files it may stand in. A round updates the files in place, so a
/// gate may cross several declarations in one; after `k` rounds it has reached at least every
/// file `k` declarations below it. No chain is longer than the declarations, cycles included, so
/// one round after that many nothing changes.
fn inherited_gates(declared: &[Declared]) -> BTreeMap<String, BTreeMap<(String, String), Spot>> {
    let mut inherited = BTreeMap::new();
    for _ in 0..=declared.len() {
        if !inherit_once(declared, &mut inherited) {
            return inherited;
        }
    }
    panic!("the gates of {} module declarations spread in more rounds than that", declared.len());
}

/// One round of [`inherited_gates`]: true if a file gained a gate.
fn inherit_once(
    declared: &[Declared],
    inherited: &mut BTreeMap<String, BTreeMap<(String, String), Spot>>,
) -> bool {
    let mut grew = false;
    for declaration in declared {
        let mut gates: BTreeMap<(String, String), Spot> =
            declaration.gates.iter().cloned().collect();
        gates.extend(inherited.get(&declaration.from).cloned().unwrap_or_default());
        for file in &declaration.files {
            let held = inherited.entry(file.clone()).or_default();
            let before = held.len();
            held.extend(gates.clone());
            grew |= held.len() > before;
        }
    }
    grew
}

/// The gates that every route of the module declarations `declared` down to each file carries,
/// as (place, predicate): for a file that declarations reach, the gates that each of them holds,
/// a declaration's own and those around it in its file joined to those that its declaring file
/// requires. A file that no declaration reaches requires none; a crate root that one reaches
/// gets no ungated route of its own, since the check cannot tell it from another file. It starts
/// from `inherited`, the gates of any route ([`inherited_gates`]), which holds what each round
/// keeps, and narrows it until a round changes nothing; a round that changes something removes
/// a gate, so there are at most as many rounds as gates, plus one. A file that only a cycle of
/// declarations reaches keeps the gates of the cycle.
fn required_gates(
    declared: &[Declared],
    inherited: &BTreeMap<String, BTreeMap<(String, String), Spot>>,
) -> BTreeMap<String, BTreeSet<(String, String)>> {
    let mut required: BTreeMap<String, BTreeSet<(String, String)>> = inherited
        .iter()
        .map(|(file, gates)| (file.clone(), gates.keys().cloned().collect()))
        .collect();
    let gates: usize = required.values().map(BTreeSet::len).sum();
    for _ in 0..=gates {
        let narrowed = narrow_once(declared, &required);
        if narrowed == required {
            return required;
        }
        required = narrowed;
    }
    panic!("{gates} gates narrowed in more rounds than there are gates");
}

/// One round of [`required_gates`]: for each file that `declared` reaches, the gates that every
/// declaration of it holds, given `required` for the declaring files.
fn narrow_once(
    declared: &[Declared],
    required: &BTreeMap<String, BTreeSet<(String, String)>>,
) -> BTreeMap<String, BTreeSet<(String, String)>> {
    let mut met: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();
    for declaration in declared {
        let mut route: BTreeSet<(String, String)> =
            declaration.gates.iter().map(|(gate, _)| gate.clone()).collect();
        route.extend(required.get(&declaration.from).into_iter().flatten().cloned());
        for file in &declaration.files {
            match met.get_mut(file) {
                Some(held) => held.retain(|gate| route.contains(gate)),
                None => {
                    let _: Option<BTreeSet<(String, String)>> =
                        met.insert(file.clone(), route.clone());
                }
            }
        }
    }
    assert!(
        met.iter().all(|(file, gates)| required.get(file).is_some_and(|was| gates.is_subset(was))),
        "a round only narrows the gates of a file that declarations reach"
    );
    met
}

/// One gate of a module: its place and predicate, and where it stands.
type Gate = ((String, String), Spot);

/// A module declared without a body, `mod name;`: the file that declares it, the files it may
/// stand in, whether the declaration stands in test code, and the gates around it.
struct Declared {
    /// The declaring file.
    from: String,
    /// The files: `name.rs` and `name/mod.rs`, both beside the declaring file and in the
    /// directory named after it, since the check cannot tell a crate root from another file.
    files: Vec<String>,
    /// True if the declaration stands in test code, or its predicates require `test`.
    in_test_code: bool,
    /// The gates of the declaration and of every module around it in the declaring file.
    gates: Vec<Gate>,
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

/// Where the reader reads an item's members.
#[derive(Clone, Copy)]
enum Members {
    /// On their own: a function's statements, an impl's or a trait's items.
    Apart,
    /// Within the item's tokens.
    Within,
}

/// A module that the reader is inside.
struct Module {
    /// Its name; [`FILE`] for the file itself.
    name: String,
    /// Its gates.
    gates: Vec<Gate>,
    /// True if one of its predicates requires `test`, which makes everything in it test code.
    names_test: bool,
}

/// A module's gate, which counts only if the module turns out to enclose a test.
struct PendingGate {
    /// What the identity of a test inside the module starts with: the module's identity, or
    /// the file's path, followed by `::`.
    prefix: String,
    /// The gate.
    gate: (String, String),
    /// Where it stands.
    spot: Spot,
}

/// Reads one file into the model, through `syn::visit`, whose recursion the file's nesting
/// bounds, as `tidy::rust_source` says.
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
    /// The modules' gates, kept until every file is read.
    pending: &'model mut Vec<PendingGate>,
    /// The modules declared without a body.
    declared: &'model mut Vec<Declared>,
    /// The model being built.
    model: &'model mut Model,
}

impl Reader<'_> {
    /// Reads `file`.
    fn read(&mut self, file: &syn::File) {
        let predicates = self.attribute_predicates(&file.attrs);
        self.enter_module(None, &predicates);
        self.visit_file(file);
        let _: Option<Module> = self.modules.pop();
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

    /// Enters `module` with `predicates`, or the file itself for `None`, and records its gates:
    /// at once in test code, otherwise once the files show that the module encloses a test. A
    /// module without a body is recorded as declared, with the files it may stand in and the
    /// gates around it, which [`inherited_gates`] passes down to them.
    fn enter_module(&mut self, module: Option<&syn::ItemMod>, predicates: &[String]) {
        let name = module.map_or_else(|| FILE.to_owned(), |node| node.ident.to_string());
        let line = module.map_or(1, |node| line_of(node.ident.span()));
        let names_test = predicates.iter().any(|predicate| requires_test(predicate));
        let is_test_code = self.in_test_code() || names_test;
        let place = format!("{} mod [{}]", self.identity(&name), predicates.join("; "));
        let spot = Spot { path: self.path.to_owned(), line };
        let gates: Vec<Gate> = gates_only(predicates)
            .into_iter()
            .map(|predicate| ((place.clone(), predicate), spot.clone()))
            .collect();
        if is_test_code {
            self.model.gates.extend(gates.iter().cloned());
        }
        match module {
            Some(node) if node.content.is_none() => {
                let mut around: Vec<Gate> =
                    self.modules.iter().flat_map(|outer| outer.gates.clone()).collect();
                around.extend(gates.iter().cloned());
                let files = self.module_files(&name);
                let from = self.path.to_owned();
                let in_test_code = is_test_code;
                self.declared.push(Declared { from, files, in_test_code, gates: around });
            }
            _ if is_test_code => {}
            _ => {
                let prefix = match module {
                    None => format!("{}::", self.path),
                    Some(_) => format!("{}::", self.identity(&name)),
                };
                self.pending.extend(gates.iter().cloned().map(|(gate, standing)| PendingGate {
                    prefix: prefix.clone(),
                    gate,
                    spot: standing,
                }));
            }
        }
        self.modules.push(Module { name, gates, names_test });
    }

    /// The files that the module `name`, declared without a body inside the current modules,
    /// may stand in. `path` attributes are forbidden, so these are Cargo's two forms, beside the
    /// file for a crate root or `mod.rs` and in the directory named after it otherwise; the
    /// check cannot tell which, so it takes both.
    fn module_files(&self, name: &str) -> Vec<String> {
        let (directory, file) = self.path.rsplit_once('/').unwrap_or(("", self.path));
        let stem = file.strip_suffix(".rs").unwrap_or(file);
        let inline: Vec<&str> =
            self.modules.iter().skip(1).map(|module| module.name.as_str()).collect();
        let mut files = Vec::new();
        for base in [directory.to_owned(), join_path(directory, stem)] {
            let mut module = base;
            for part in inline.iter().copied().chain([name]) {
                module = join_path(&module, part);
            }
            files.push(format!("{module}.rs"));
            files.push(format!("{module}/mod.rs"));
        }
        assert_eq!(files.len(), 4, "two forms in two directories");
        files
    }

    /// Records the gates of the item named `naming` with `predicates` at `line`, and returns
    /// their keys.
    fn item_gates(
        &mut self,
        naming: &str,
        predicates: &[String],
        line: u32,
    ) -> Vec<(String, String)> {
        let place = format!("{} [{}]", self.identity(naming), predicates.join("; "));
        let spot = Spot { path: self.path.to_owned(), line };
        let keys: Vec<(String, String)> = gates_only(predicates)
            .into_iter()
            .map(|predicate| (place.clone(), predicate))
            .collect();
        for key in &keys {
            let _: Option<Spot> = self.model.gates.insert(key.clone(), spot.clone());
        }
        assert!(keys.iter().all(|(gated, _)| *gated == place), "every gate stands at the item");
        keys
    }

    /// Records the gates of the item at `span`: those of its whole tokens, so that a `cfg!` in
    /// a constant's value or a gate inside an item macro counts, except for an item whose
    /// `members` (a function's statements, an impl's or a trait's items) are read on their own,
    /// whose leading attributes alone are read here.
    fn whole_item_gates(&mut self, span: Span, members: Members) {
        let tokens = self.source.tokens(span);
        let (attributes, naming) = leading_attributes(tokens.clone());
        let read = match members {
            Members::Apart => attributes,
            Members::Within => tokens,
        };
        let _: Vec<(String, String)> =
            self.item_gates(&naming, &token_predicates(read), line_of(span));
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

    /// Adds the test `node`, named `identity`, whose own attributes' gates are `own_gates`, to
    /// the model.
    fn add_test(&mut self, identity: &str, node: &syn::ItemFn, own_gates: Vec<(String, String)>) {
        let (ignores, should_panics) = skips(&self.attribute_tokens(&node.attrs));
        let body = self.source.tokens(node.block.span());
        let (file, inner) = self.modules.split_first().expect("the file is the first module");
        assert_eq!(file.name, FILE, "the first module is the file itself");
        assert!(inner.iter().all(|module| module.name != FILE), "only the first is the file");
        let file_gates = file.gates.iter().map(|(gate, _)| gate.clone()).collect();
        let enclosing_gates = inner
            .iter()
            .flat_map(|module| module.gates.iter().map(|(gate, _)| gate.clone()))
            .collect();
        let test = Test {
            spot: Spot { path: self.path.to_owned(), line: line_of(node.sig.ident.span()) },
            assertions: assertions(body.clone()),
            floats: floats(body.clone()),
            ignores,
            should_panics,
            catches_panics: catches_panics(body),
            own_gates,
            file_gates,
            enclosing_gates,
            required_gates: BTreeSet::new(),
        };
        let key =
            (1..=self.model.tests.len() + 1)
                .map(|copy| {
                    if copy == 1 {
                        identity.to_owned()
                    } else {
                        format!("{identity} (copy {copy})")
                    }
                })
                .find(|key| !self.model.tests.contains_key(key))
                .expect("one of n + 1 keys is free among n tests");
        let _: Option<Test> = self.model.tests.insert(key, test);
    }

    /// Adds the constant `name` with the value spanning `value`, if its name marks it as a
    /// tolerance or a threshold.
    fn add_constant(&mut self, name: &syn::Ident, value: Span) {
        let text = name.to_string();
        let is_limit = text.split('_').any(|word| word == "TOLERANCE" || word == "THRESHOLD");
        if !is_limit {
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
            let members = if matches!(node, syn::Item::Impl(_) | syn::Item::Trait(_)) {
                Members::Apart
            } else {
                Members::Within
            };
            self.whole_item_gates(node.span(), members);
        }
        visit::visit_item(self, node);
    }

    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        let predicates = self.attribute_predicates(&node.attrs);
        self.enter_module(Some(node), &predicates);
        self.scope.push(node.ident.to_string());
        visit::visit_item_mod(self, node);
        let _: Option<String> = self.scope.pop();
        let _: Option<Module> = self.modules.pop();
    }

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        let name = node.sig.ident.to_string();
        let identity = self.identity(&name);
        let is_test = is_test(&self.attribute_tokens(&node.attrs));
        if is_test || self.in_test_code() {
            let predicates = self.attribute_predicates(&node.attrs);
            let line = line_of(node.sig.ident.span());
            let own_gates = self.item_gates(&format!("fn {name}"), &predicates, line);
            if is_test {
                self.add_test(&identity, node, own_gates);
            }
            self.statement_gates(&identity, &node.block);
        }
        self.scope.push(name);
        visit::visit_item_fn(self, node);
        let _: Option<String> = self.scope.pop();
    }

    fn visit_impl_item(&mut self, node: &'ast syn::ImplItem) {
        if self.in_test_code() {
            let members =
                if matches!(node, syn::ImplItem::Fn(_)) { Members::Apart } else { Members::Within };
            self.whole_item_gates(node.span(), members);
        }
        visit::visit_impl_item(self, node);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        let name = node.sig.ident.to_string();
        if self.in_test_code() {
            let identity = self.identity(&name);
            self.statement_gates(&identity, &node.block);
        }
        self.scope.push(name);
        visit::visit_impl_item_fn(self, node);
        let _: Option<String> = self.scope.pop();
    }

    fn visit_trait_item(&mut self, node: &'ast syn::TraitItem) {
        if self.in_test_code() {
            let members = if matches!(node, syn::TraitItem::Fn(_)) {
                Members::Apart
            } else {
                Members::Within
            };
            self.whole_item_gates(node.span(), members);
        }
        visit::visit_trait_item(self, node);
    }

    fn visit_trait_item_fn(&mut self, node: &'ast syn::TraitItemFn) {
        let name = node.sig.ident.to_string();
        if let Some(block) = &node.default
            && self.in_test_code()
        {
            let identity = self.identity(&name);
            self.statement_gates(&identity, block);
        }
        self.scope.push(name);
        visit::visit_trait_item_fn(self, node);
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

/// `name` in `directory`, both relative to the root, with `/` between them.
fn join_path(directory: &str, name: &str) -> String {
    assert!(!name.is_empty(), "a path component has a name");
    if directory.is_empty() { name.to_owned() } else { format!("{directory}/{name}") }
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

/// The attributes that change neither whether an item is compiled nor whether a test runs: a
/// `cfg_attr` that applies only these, each named by one identifier, gates nothing, as in the
/// crate roots' `#![cfg_attr(not(test), no_std)]`. Any other attribute, a path such as
/// `tool::name` included, may be a macro that removes the item, so it counts
/// (ADR-20261205-1700, point 1; adding a name needs a policy ADR, point 3).
const HARMLESS: [&str; 12] = [
    "no_std",
    "allow",
    "warn",
    "deny",
    "forbid",
    "expect",
    "doc",
    "inline",
    "cold",
    "must_use",
    "deprecated",
    "repr",
];

/// The predicates in `tokens`, at any depth: of `cfg(..)`, `cfg_attr(..)` and `cfg!(..)`. A
/// `cfg` or `cfg_attr` that is none of these is the predicate `?` and the tokens around it, so
/// that a form the check cannot split still counts. A `cfg_attr` that applies only [`HARMLESS`]
/// attributes has no predicate here.
pub(crate) fn token_predicates(tokens: TokenStream) -> Vec<String> {
    let mut found = Vec::new();
    for sequence in sequences(tokens) {
        for (index, tree) in sequence.iter().enumerate() {
            let name = ident_name(tree);
            if name.as_deref() != Some("cfg") && name.as_deref() != Some("cfg_attr") {
                continue;
            }
            let next = sequence.get(index + 1);
            if name.as_deref() == Some("cfg_attr") && applies_only_harmless(next) {
                continue;
            }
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

/// True if `arguments`, the group after a `cfg_attr`, applies at least one attribute, and only
/// [`HARMLESS`] ones.
fn applies_only_harmless(arguments: Option<&TokenTree>) -> bool {
    let Some(TokenTree::Group(group)) = arguments else {
        return false;
    };
    let parts = split_commas(group.stream());
    let attributes = parts.get(1..).unwrap_or_default();
    group.delimiter() == Delimiter::Parenthesis
        && !attributes.is_empty()
        && attributes.iter().all(is_harmless)
}

/// True if `attribute`, the tokens of one attribute, is a [`HARMLESS`] one named by one
/// identifier.
fn is_harmless(attribute: &TokenStream) -> bool {
    let trees: Vec<TokenTree> = attribute.clone().into_iter().collect();
    let is_path = trees.get(1).is_some_and(|tree| is_punct(tree, ':'));
    let known =
        trees.first().and_then(ident_name).is_some_and(|word| HARMLESS.contains(&word.as_str()));
    known && !is_path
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

/// True if `predicate` names `test` outside every `not(..)`, so that what it gates is compiled
/// for the tests; `not(test)`, as in `#![cfg_attr(not(test), no_std)]`, is the opposite
/// (ADR-20261205-1700, point 2). A predicate that does not lex counts if it names `test` at all.
fn requires_test(predicate: &str) -> bool {
    let Ok(tokens) = TokenStream::from_str(predicate) else {
        return names(predicate, "test");
    };
    let mut pending = vec![tokens];
    for _ in 0..GROUPS_MAX {
        let Some(stream) = pending.pop() else {
            return false;
        };
        let trees: Vec<TokenTree> = stream.into_iter().collect();
        let mut previous: Option<String> = None;
        for tree in &trees {
            let name = ident_name(tree);
            if name.as_deref() == Some("test") {
                return true;
            }
            if let TokenTree::Group(group) = tree
                && previous.as_deref() != Some("not")
            {
                pending.push(group.stream());
            }
            previous = name;
        }
    }
    panic!(
        "{GROUPS_MAX} or more token sequences in the predicate {predicate}, the predicate and its \
         groups outside every `not(..)`"
    );
}

/// True if the tokens printed as `text` hold the identifier `name`, raw or not.
pub(crate) fn names(text: &str, name: &str) -> bool {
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
    panic!(
        "{GROUPS_MAX} or more attributes on one function, those inside its `cfg_attr`s included"
    );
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
    panic!("{GROUPS_MAX} or more attributes on one test, those inside its `cfg_attr`s included");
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

/// The assertion macros invoked in `body`, at any depth: `assert*!` and `debug_assert*!`, each
/// normalised to its name, `!` and its condition arguments' tokens in parentheses
/// ([`conditions_of`], [`normalised`]), whatever the delimiter, the spacing, the comments and
/// the message in the file, such as `assert_eq!(a, b)`; sorted, so a multiset. An assertion
/// inside another's arguments counts on its own as well.
fn assertions(body: TokenStream) -> Vec<Assertion> {
    let mut found = Vec::new();
    for sequence in sequences(body) {
        for (index, window) in sequence.array_windows::<2>().enumerate() {
            let [first, bang] = window;
            let name = ident_name(first).unwrap_or_default();
            if is_punct(bang, '!')
                && (name.starts_with("assert") || name.starts_with("debug_assert"))
            {
                found.push(normalised_assertion(&name, sequence.get(index + 2)));
            }
        }
    }
    assert!(found.iter().all(|assertion| assertion.text.contains("!(")), "each is normalised");
    found.sort();
    found
}

/// The assertion macro `name` with `arguments`, the tree after its `!`, normalised to its
/// name, `!` and its condition arguments ([`conditions_of`]) in parentheses, with the float
/// literals of those arguments.
fn normalised_assertion(name: &str, arguments: Option<&TokenTree>) -> Assertion {
    let kept = match arguments {
        Some(TokenTree::Group(group)) => conditions_of(name, group.stream()),
        _ => Vec::new(),
    };
    let floats = own_floats(kept.iter().cloned().collect());
    let text: Vec<String> = kept.into_iter().map(normalised).collect();
    assert!(name.contains("assert"), "only an assertion macro is normalised");
    Assertion { text: format!("{name}!({})", text.join(", ")), floats }
}

/// The condition arguments of the assertion macro `name` among its `arguments`, without the
/// message (ADR-20261217-1031): the first of `assert!` and `debug_assert!`, the first two of
/// `assert_eq!`, `assert_ne!` and their `debug_` forms, and for any other assertion macro,
/// such as `approx`'s, every argument before the first one after the first that is a lone
/// string literal, the format string, so named arguments such as `epsilon = 1e-12` stay.
fn conditions_of(name: &str, arguments: TokenStream) -> Vec<TokenStream> {
    let mut parts = argument_parts(arguments);
    let kept = match name {
        "assert" | "debug_assert" => 1,
        "assert_eq" | "assert_ne" | "debug_assert_eq" | "debug_assert_ne" => 2,
        _ => parts
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, part)| is_string_literal(part))
            .map_or(parts.len(), |(index, _)| index),
    };
    parts.truncate(kept);
    assert!(parts.len() <= kept, "at most the condition arguments are kept");
    parts
}

/// True if `part` is one string literal, raw or not, such as a format string.
fn is_string_literal(part: &TokenStream) -> bool {
    let trees: Vec<TokenTree> = part.clone().into_iter().collect();
    matches!(trees.as_slice(), [TokenTree::Literal(literal)]
        if matches!(Lit::new(literal.clone()), Lit::Str(_)))
}

/// The parts of a macro's `arguments` between its top-level commas, a trailing empty part left
/// out. A comma inside generic arguments, which are no group, does not split, such as in
/// `f::<A, B>()`, `x as Map<A, B>` or `<Vec<A, B> as T>::f()`. A `<` opens generic arguments
/// where an operand cannot end before it ([`opens_generics`]), and a `>` closes one but in
/// `->` and `=>`, so that `x <= tol` compares. A `<` taken wrongly for an opener only joins
/// parts, which keeps more of the message, never less of a condition.
fn argument_parts(arguments: TokenStream) -> Vec<TokenStream> {
    let mut parts = vec![TokenStream::new()];
    let (mut depth, mut splits): (u32, usize) = (0, 0);
    let mut previous: Option<TokenTree> = None;
    let mut after_as = false;
    for tree in arguments {
        let joins_arrow = matches!(&previous, Some(TokenTree::Punct(punct))
            if matches!(punct.as_char(), '-' | '=')
                && punct.spacing() == proc_macro2::Spacing::Joint);
        after_as |= depth == 0 && ident_name(&tree).is_some_and(|name| name == "as");
        if is_punct(&tree, '<') && (depth > 0 || after_as || opens_generics(previous.as_ref())) {
            depth += 1;
        } else if is_punct(&tree, '>') && depth > 0 && !joins_arrow {
            depth -= 1;
        } else if is_punct(&tree, ',') && depth == 0 {
            splits += 1;
            parts.push(TokenStream::new());
            (previous, after_as) = (None, false);
            continue;
        } else {
            // Any other token joins the current part as it is.
        }
        previous = Some(tree.clone());
        if let Some(last) = parts.last_mut() {
            last.extend([tree]);
        }
    }
    if parts.last().is_some_and(TokenStream::is_empty) {
        let _: Option<TokenStream> = parts.pop();
    }
    assert!(parts.len() <= splits + 1, "one part per splitting comma, and one more");
    parts
}

/// True if a `<` after `previous`, at the top level of an argument, opens generic arguments:
/// at the argument's start, or after a punctuation mark, where no operand ends and a `<` cannot
/// compare, such as `::` or `== <T as U>::f()`; not after `?`, which ends an operand, nor
/// after a `<`, as in the shift `<<`.
fn opens_generics(previous: Option<&TokenTree>) -> bool {
    match previous {
        None => true,
        Some(TokenTree::Punct(punct)) => !matches!(punct.as_char(), '?' | '<'),
        Some(TokenTree::Group(_) | TokenTree::Ident(_) | TokenTree::Literal(_)) => false,
    }
}

/// A piece of a token stream that [`normalised`] prints.
enum Printed {
    /// A token tree, still to print.
    Tree(TokenTree),
    /// A group's closing delimiter.
    Close(&'static str),
}

/// The tokens of `stream` as text, one space between tokens but inside a joint punctuation
/// such as `==`, with each float literal written by its value and suffix, so that `1e-12` and
/// `1.0e-12` read alike, as [`floats`] compares them. Walked with a work list, no recursion.
fn normalised(stream: TokenStream) -> String {
    let mut pending: Vec<Printed> = stream.into_iter().map(Printed::Tree).collect();
    pending.reverse();
    let mut text = String::new();
    for _ in 0..GROUPS_MAX {
        let Some(next) = pending.pop() else {
            assert!(!text.ends_with(' '), "no trailing space");
            return text;
        };
        let (piece, joint) = match next {
            Printed::Close(close) => (close.to_owned(), false),
            Printed::Tree(TokenTree::Group(group)) => {
                let (open, close) = match group.delimiter() {
                    Delimiter::Parenthesis => ("(", ")"),
                    Delimiter::Brace => ("{", "}"),
                    Delimiter::Bracket => ("[", "]"),
                    Delimiter::None => ("", ""),
                };
                pending.push(Printed::Close(close));
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                pending.extend(inner.into_iter().rev().map(Printed::Tree));
                (open.to_owned(), true)
            }
            Printed::Tree(TokenTree::Punct(punct)) => {
                (punct.as_char().to_string(), punct.spacing() == proc_macro2::Spacing::Joint)
            }
            Printed::Tree(TokenTree::Literal(literal)) => (float_text(&literal), false),
            Printed::Tree(TokenTree::Ident(ident)) => (ident.to_string(), false),
        };
        text.push_str(&piece);
        if !joint && !piece.is_empty() {
            text.push(' ');
        }
        if matches!(pending.last(), Some(Printed::Close(_)) | None) && text.ends_with(' ') {
            let _: Option<char> = text.pop();
        }
    }
    panic!("{GROUPS_MAX} or more tokens in one assertion");
}

/// `literal` as text, a float literal by its value and suffix, such as `1e-12f64`.
fn float_text(literal: &proc_macro2::Literal) -> String {
    let tree = TokenTree::Literal(literal.clone());
    let Some(digits) = float_digits(&tree) else {
        return literal.to_string();
    };
    let parsed = Lit::new(literal.clone());
    let suffix = if let Lit::Float(float) = &parsed {
        float.suffix()
    } else if let Lit::Int(int) = &parsed {
        int.suffix()
    } else {
        ""
    };
    let value = digits.parse::<f64>().map_or(digits, |value| format!("{value:e}"));
    assert!(!value.is_empty(), "a float literal has digits");
    format!("{value}{suffix}")
}

/// The float literals in `tokens`, an assertion's condition arguments, as [`floats`] keeps
/// them, but those inside the arguments of an assertion nested in them, which belong to that
/// assertion: each float of a test's body belongs to at most one of its assertions, so that the
/// floats of its moved assertions are among the test's own (ADR-20261217-1031). Walked with a
/// work list, no recursion.
fn own_floats(tokens: TokenStream) -> Vec<String> {
    let mut pending = vec![tokens];
    let mut found = Vec::new();
    for _ in 0..GROUPS_MAX {
        let Some(next) = pending.pop() else {
            found.sort();
            return found;
        };
        let sequence: Vec<TokenTree> = next.into_iter().collect();
        for (index, tree) in sequence.iter().enumerate() {
            match tree {
                TokenTree::Group(group) if !nested_arguments(&sequence, index) => {
                    pending.push(group.stream());
                }
                TokenTree::Literal(_) => found.extend(floats(TokenStream::from(tree.clone()))),
                TokenTree::Group(_) | TokenTree::Ident(_) | TokenTree::Punct(_) => {}
            }
        }
    }
    panic!("{GROUPS_MAX} or more token sequences in one assertion");
}

/// True if the tree at `index` of `sequence` is the arguments of an assertion macro: it
/// follows `assert*!` or `debug_assert*!`, as [`assertions`] finds them.
fn nested_arguments(sequence: &[TokenTree], index: usize) -> bool {
    let Some(before) = index.checked_sub(2) else {
        return false;
    };
    let name = sequence.get(before).and_then(ident_name).unwrap_or_default();
    let bang = sequence.get(before + 1).is_some_and(|tree| is_punct(tree, '!'));
    bang && (name.starts_with("assert") || name.starts_with("debug_assert"))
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
