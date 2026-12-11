//! The dialect of Rust that the `syn` checks read soundly (ADR-0022).
//!
//! The rule-set check reads the head's registry, the `check_*` call sites of its rule modules
//! and the lint library's declarations as data, without running the head. That is sound only
//! if the code that the compiler builds is the code that was read. A reader cannot follow
//! everything Rust can express: attributes that remove code, macros that generate it, names
//! that resolve to something else. So the rule paths are held to a small dialect, defined by
//! what it allows. A file outside it gives no verdict, so the code owner decides; it never
//! passes.
//!
//! In every rule-path Rust file, no raw identifier (`r#name`) appears anywhere. Beyond that:
//!
//! - **The registry** ([`registry`]): the tables `RULES`, `PATH_BANS`, `MACRO_BANS` and `PLANNED`,
//!   written as slices of struct literals or `planned(..)` calls whose arguments are string
//!   literals, `&[..]` of string literals, or enum variants written with their full type path
//!   (`BanScope::Everywhere`); doc comments only on the tables and nothing inside them.
//! - **A rule module** ([`rules`]): the attributes `doc`, `derive`, `must_use`, `inline` and
//!   `expect` on items, fields and variants only, and `#[cfg(test)]` only on an inline `mod tests`,
//!   which the readers skip; no other module; no item macro and no macro but the standard
//!   expression macros of [`rules::MACROS`]; no glob or renamed import; a table, or the `registry`
//!   module, named only as the registry's own; and every `check_*` name either the definition of a
//!   top-level function or of a method in an inherent `impl`, or a call `self.check_*(..)` or
//!   `check_*(..)` that resolves to such a definition in the file.
//! - **The lint library** ([`lints`]): exactly the files that `lib.rs` declares with `mod`; no
//!   `#[path]`, no `include!` and no `macro_rules!`; `#[cfg(test)]` only on an inline module; each
//!   lint declared at the top of a file with `declare_lint!` or `declare_tool_lint!` in the form
//!   `pub NAME, Level, "description"`, and no other binding of its name.
//!
//! The dialect makes the readings sound; it does not keep existing code as it was. Whether a
//! diff changes existing rule code at all is the class's question ([`super::class`]): an edit
//! needs the reviewer app's approval, or a code owner's.

pub mod lints;
pub mod registry;
pub mod rules;

use std::path::Path;

use proc_macro2::{TokenStream, TokenTree};

use crate::tidy::nesting;

/// The names of the registry's tables of rules and bans.
///
/// Rule code may not bind these names, nor import or name them from anywhere but the registry
/// ([`rules`]). The rule-set check reads the rows of all but `NAME_BANS` ([`registry`]); to it, a
/// change to `NAME_BANS` is rule code.
pub const TABLES: [&str; 4] = ["RULES", "PATH_BANS", "MACRO_BANS", "NAME_BANS"];

/// Upper bound on the token trees of one file, so that every walk is bounded.
const TOKENS_MAX: u32 = 2_000_000;

/// The no-verdict message for a file outside the dialect.
fn outside(relative: &str, problem: &str) -> String {
    format!(
        "{relative} holds {problem}, which is outside the dialect that the ratchet reads soundly \
         (ADR-0022); the rule-set check gives no verdict, so the code owner decides"
    )
}

/// Every identifier in `stream`, macro bodies included, in order.
pub(crate) fn identifiers(stream: TokenStream) -> Vec<proc_macro2::Ident> {
    let mut pending: Vec<TokenTree> = stream.into_iter().collect();
    pending.reverse();
    let mut found = Vec::new();
    for _ in 0..TOKENS_MAX {
        let Some(tree) = pending.pop() else {
            return found;
        };
        match tree {
            TokenTree::Ident(ident) => found.push(ident),
            TokenTree::Group(group) => {
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                pending.extend(inner.into_iter().rev());
            }
            TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
    panic!("a file has {TOKENS_MAX} or more token trees");
}

/// Every string literal in `stream`, macro bodies included, by value, and the value of every
/// `concat!` of string literals, so that an id split across a `concat!` is still seen.
fn string_literals(stream: TokenStream) -> Vec<String> {
    let mut pending: Vec<Vec<TokenTree>> = vec![stream.into_iter().collect()];
    let mut found = Vec::new();
    for _ in 0..TOKENS_MAX {
        let Some(sequence) = pending.pop() else {
            return found;
        };
        for (index, tree) in sequence.iter().enumerate() {
            if let TokenTree::Literal(literal) = tree {
                found.extend(string_value(literal));
            }
            let TokenTree::Group(group) = tree else {
                continue;
            };
            let inner: Vec<TokenTree> = group.stream().into_iter().collect();
            found.extend(follows_concat(&sequence, index).then(|| concatenated(&inner)));
            pending.push(inner);
        }
    }
    panic!("a file has more than {TOKENS_MAX} token sequences");
}

/// True if the group at `index` of `sequence` is the body of `concat!`.
fn follows_concat(sequence: &[TokenTree], index: usize) -> bool {
    let Some(start) = index.checked_sub(2) else {
        return false;
    };
    let name = matches!(sequence.get(start), Some(TokenTree::Ident(name)) if name == "concat");
    let bang =
        matches!(sequence.get(start + 1), Some(TokenTree::Punct(bang)) if bang.as_char() == '!');
    name && bang
}

/// The string literals among `parts`, joined: what `concat!` makes of them.
fn concatenated(parts: &[TokenTree]) -> String {
    let values: Vec<String> = parts
        .iter()
        .filter_map(|part| {
            let TokenTree::Literal(literal) = part else {
                return None;
            };
            string_value(literal)
        })
        .collect();
    values.concat()
}

/// The unescaped value of `literal` if it is a string literal, raw or not; `None` for any other
/// literal.
fn string_value(literal: &proc_macro2::Literal) -> Option<String> {
    syn::parse_str::<syn::LitStr>(&literal.to_string()).ok().map(|text| text.value())
}

/// Parses `text`, and refuses a raw identifier anywhere in it.
///
/// # Errors
///
/// No verdict: the file does not parse, or holds `r#name`.
fn parse(relative: &str, text: &str) -> Result<syn::File, String> {
    let stream: TokenStream =
        text.parse().map_err(|error| format!("{relative} does not lex: {error}"))?;
    if let Some(raw) = identifiers(stream).iter().find(|ident| ident.to_string().starts_with("r#"))
    {
        return Err(outside(relative, &format!("the raw identifier `{raw}`")));
    }
    nesting::parse_file(text).map_err(|error| format!("{relative} does not parse: {error}"))
}

/// True for a doc comment, which is `#[doc = "..."]`.
fn is_doc(attribute: &syn::Attribute) -> bool {
    attribute.path().is_ident("doc") && matches!(attribute.meta, syn::Meta::NameValue(_))
}

/// True for exactly `#[cfg(test)]`.
fn is_test_only(attribute: &syn::Attribute) -> bool {
    attribute.path().is_ident("cfg")
        && attribute.parse_args::<syn::Ident>().is_ok_and(|ident| ident == "test")
}

/// True for an inline `mod tests { .. }` whose only attributes are docs and `#[cfg(test)]`.
pub(crate) fn is_test_module(module: &syn::ItemMod) -> bool {
    let test_only = module.attrs.iter().filter(|attribute| is_test_only(attribute)).count();
    let others = module.attrs.iter().all(|attribute| is_doc(attribute) || is_test_only(attribute));
    module.ident == "tests" && module.content.is_some() && test_only == 1 && others
}

/// Checks every rule-path Rust file of the head against the dialect.
///
/// # Errors
///
/// No verdict: a file that cannot be read, or that is outside the dialect.
pub fn check_head(head: &Path) -> Result<(), String> {
    if let Some(text) = super::source::read_optional(head, super::source::REGISTRY)? {
        registry::check(&text)?;
    }
    let _library = lints::library(head)?;
    for relative in super::source::RULE_MODULES {
        if let Some(text) = super::source::read_optional(head, relative)? {
            let _sites = rules::call_sites(relative, &text)?;
        }
    }
    Ok(())
}

/// A path as written, such as `syn::visit::Visit`.
pub(crate) fn path_text(path: &syn::Path) -> String {
    let names: Vec<String> =
        path.segments.iter().map(|segment| segment.ident.to_string()).collect();
    let text = names.join("::");
    if path.leading_colon.is_some() { format!("::{text}") } else { text }
}

/// The tokens of `text` without its test module: the top-level run `#[cfg(test)] mod tests
/// { .. }`, which the compiler leaves out of the tidy binary.
///
/// # Errors
///
/// No verdict: the file does not lex.
fn without_tests(relative: &str, text: &str) -> Result<TokenStream, String> {
    let stream: TokenStream =
        text.parse().map_err(|error| format!("{relative} does not lex: {error}"))?;
    let all: Vec<TokenTree> = stream.into_iter().collect();
    let is_test_run = |run: &[TokenTree]| match run {
        [
            TokenTree::Punct(hash),
            TokenTree::Group(attribute),
            TokenTree::Ident(keyword),
            TokenTree::Ident(name),
            TokenTree::Group(body),
        ] => {
            let inside: String =
                attribute.stream().to_string().chars().filter(|c| !c.is_whitespace()).collect();
            hash.as_char() == '#'
                && inside == "cfg(test)"
                && keyword == "mod"
                && name == "tests"
                && body.delimiter() == proc_macro2::Delimiter::Brace
        }
        _ => false,
    };
    let mut kept = Vec::with_capacity(all.len());
    let mut index = 0;
    for _ in 0..all.len() {
        let Some(tree) = all.get(index) else {
            break;
        };
        if all.get(index..index + 5).is_some_and(is_test_run) {
            index += 5;
        } else {
            kept.push(tree.clone());
            index += 1;
        }
    }
    assert!(kept.len() <= all.len(), "only tokens are dropped");
    Ok(kept.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::iter;

    use super::{check_head, lints, registry, rules};
    use crate::ratchet;
    use crate::tidy::scratch::Scratch;

    /// The frozen copy of the rule-path file `relative` ([`crate::ratchet::frozen`]).
    fn real(relative: &str) -> String {
        ratchet::frozen(relative)
    }

    /// Replaces the one occurrence of `from` in `text`.
    fn replaced(text: &str, from: &str, target: &str) -> String {
        assert_eq!(text.matches(from).count(), 1, "the probe's anchor `{from}`");
        text.replacen(from, target, 1)
    }

    // Goal: one probe per rule of a rule module's dialect, each the only form outside it in
    // its module, gives no verdict with its own reason; and the forms the dialect allows pass.
    #[test]
    fn each_rule_module_rule_holds_alone() {
        let refused = [
            ("fn a() { let PATH_BANS = 1; }", "a binding named `PATH_BANS`"),
            ("const RULES: u8 = 0;", "a constant named `RULES`"),
            ("static MACRO_BANS: u8 = 0;", "a static named `MACRO_BANS`"),
            ("struct A;\nimpl A { const RULES: u8 = 0; }", "an associated constant named"),
            ("trait T { #[cfg(unix)] fn f(); }", "on a trait method"),
            ("struct S { #[cfg(unix)] a: u8 }", "on a field"),
            ("enum E { #[cfg(unix)] A }", "on a variant"),
            ("fn a() -> u8 { crate::other::PATH_BANS }", "the path `crate::other::PATH_BANS`"),
            ("fn a() -> u8 { other::RULES }", "the path `other::RULES`"),
            ("use crate::other::PATH_BANS;", "the import `crate::other::PATH_BANS`"),
            ("use crate::other::registry;", "the import `crate::other::registry`"),
            ("use other::registry::{self};", "the import `other::registry::self`"),
            ("fn a() { let _ = concat!(\"a\", 1); }", "a `concat!` of something other"),
        ];
        for (text, reason) in refused {
            let error = rules::call_sites("m.rs", text).unwrap_err();
            assert!(error.contains(reason), "{text}: {error}");
        }
        let allowed = [
            "use super::registry::{self, PATH_BANS};",
            "use crate::tidy::registry::RULES;\nfn a() -> u8 { registry::MACRO_BANS }",
            "use std::fmt::{self};\nfn a() -> u8 { super::registry::RULES }",
            "fn a() { let _ = concat!(\"a\", \"b\"); }",
        ];
        for text in allowed {
            assert!(rules::call_sites("m.rs", text).is_ok(), "{text}");
        }
    }

    // Goal: the literals of a module outside its test module are read, with each `concat!` of
    // literals joined, and only the exact `#[cfg(test)] mod tests { .. }` is left out.
    #[test]
    fn literals_are_read_outside_the_tests() {
        let text = "fn a() { let _ = concat!(\"li\", \"bm\"); let _ = vec![\"x\", \"y\"]; }\n\
                    #[cfg(test)]\nmod tests { const T: &str = \"test\"; }\n\
                    #[doc = \"d\"]\nmod tests { const K: &str = \"kept\"; }\n\
                    #[must_use]\nimpl tests { const L: &str = \"also\"; }\n";
        let found = rules::literals("m.rs", text).unwrap();
        let expected: BTreeSet<String> =
            ["li", "bm", "libm", "x", "y", "d", "kept", "also"].map(str::to_owned).into();
        assert_eq!(found, expected);
    }

    // Goal: a registration counts only as an unconditional statement of `register_lints`: an
    // `if` or a closure around one, or a way out before one, also after another lint's
    // registration, gives no verdict; a way out after the last statement does not.
    #[test]
    fn registration_is_unconditional() {
        let registration = "    lint_store.register_lints(&[NAMI_RECURSION]);";
        let conditional = "    if session.is_nightly_build() {\n        \
                           lint_store.register_lints(&[NAMI_RECURSION]);\n    }";
        let guarded =
            library_with("ratchet-lints-if", &[], |text| replaced(text, registration, conditional));
        assert!(guarded.unwrap_err().contains("unconditional"), "an `if` around it");
        let closure = "    let register = || lint_store.register_lints(&[NAMI_RECURSION]);\n    \
                       register();";
        let probe = library_with("ratchet-lints-closure", &[], |text| {
            replaced(text, registration, closure)
        });
        assert!(probe.is_err(), "a closure around it");
        let exits = [
            "    if session.is_nightly_build() { return; }\n",
            "    session.opts().map(|_| ()).ok()?;\n",
            "    quiet!();\n",
        ];
        for (index, exit) in exits.iter().enumerate() {
            let name = format!("ratchet-lints-exit-{index}");
            let early = library_with(&name, &[], |text| {
                replaced(text, registration, &format!("{exit}{registration}"))
            });
            assert!(early.unwrap_err().contains("unconditional"), "{exit}");
        }
        let last = "    lint_store.register_late_lint_pass(Box::new(|_| \
                    Box::new(NamiUnderscoreMustUse)));";
        let after = format!("{last}\n    if session.is_nightly_build() {{ return; }}");
        let late = library_with("ratchet-lints-late", &[], |text| replaced(text, last, &after));
        assert!(late.is_ok(), "a way out after the registrations: {late:?}");
    }

    // Goal: a registration of the allowed form in a module other than `lib.rs` gives no
    // verdict, and the error names that module and the reason, not `lib.rs`'s call count.
    #[test]
    fn registration_outside_the_root_names_its_module() {
        let module = "lints/src/stray.rs";
        let text = "pub fn register(lint_store: &mut LintStore) {\n    \
                    lint_store.register_lints(&[NAMI_RECURSION]);\n}\n";
        let probe = library_with("ratchet-lints-outside-root", &[(module, text)], |library| {
            replaced(library, "mod recursion;\n", "mod recursion;\nmod stray;\n")
        });
        let Err(error) = probe else {
            panic!("a registration in {module} must give no verdict");
        };
        assert!(error.starts_with(&format!("{module} holds ")), "the module: {error}");
        let reason = "a `register_lints` call other than `register_lints(&[NAME, ..])` in `lib.rs`";
        assert!(error.contains(reason), "the reason: {error}");
    }

    // Goal: the real rule-path files are in the dialect, so the check never stops honest PRs.
    #[test]
    fn the_rule_paths_are_in_the_dialect() {
        let root = crate::workspace_root();
        assert_eq!(check_head(&root), Ok(()));
    }

    // Goal: a head gives no verdict, with a reason that names the file and what is wrong with it,
    // when its registry or a rule module is outside the dialect or is not a file, and one that
    // names the library's directory when its lint library is outside the dialect.
    #[test]
    fn a_head_outside_the_dialect_gives_no_verdict() {
        let registry_path = super::super::source::REGISTRY;
        let marked_registry = Scratch::new("ratchet-dialect-head");
        let table = "pub const PATH_BANS: &[PathBan] = &[PathBan {";
        let marked = "pub const PATH_BANS: &[PathBan] = &[#[cfg(test)] PathBan {";
        marked_registry.write(registry_path, &replaced(&real(registry_path), table, marked));
        let registry_directory = Scratch::new("ratchet-dialect-head");
        registry_directory.write(&format!("{registry_path}/inside.rs"), "");
        let stray_lint = Scratch::new("ratchet-dialect-head");
        stray_lint.write("lints/src/stray.rs", "");
        let module_path = "xtask/src/tidy/docs.rs";
        let binding_module = Scratch::new("ratchet-dialect-head");
        binding_module.write(module_path, "fn a() { let PATH_BANS = 1; }\n");
        let module_directory = Scratch::new("ratchet-dialect-head");
        module_directory.write(&format!("{module_path}/inside.rs"), "");
        let not_a_file = "is not a regular file";
        let heads = [
            (&marked_registry, registry_path, "a row of `PATH_BANS` that is not a plain"),
            (&registry_directory, registry_path, not_a_file),
            (&stray_lint, "lints/src/", "Rust files without `lib.rs`"),
            (&binding_module, module_path, "a binding named `PATH_BANS`"),
            (&module_directory, module_path, not_a_file),
        ];
        for (head, named, reason) in heads {
            let Err(refused) = check_head(head.root()) else {
                panic!("the head {} gives no verdict", head.root().display());
            };
            assert!(refused.starts_with(named), "{refused}");
            assert!(refused.contains(reason), "{refused}");
        }
    }

    // Goal: each of these ways to hide a loosening in the registry's tables, and its neighbours,
    // gives no verdict: an attribute inside a table, a variant path that is not `Enum::Variant`, a
    // computed value. A change outside the tables is in the dialect: it makes the diff an edit
    // (`class`).
    #[test]
    fn registry_forms_outside_the_dialect_give_no_verdict() {
        let base = real(super::super::source::REGISTRY);
        assert_eq!(registry::check(&base), Ok(()));
        let table = "pub const PATH_BANS: &[PathBan] = &[PathBan {";
        let libm_scope = "    scope: BanScope::Everywhere,\n    message: \"direct use of `libm`";
        let outside_the_tables =
            replaced(&base, "use super::Scope;", "use super::Scope;\nfn extra() {}");
        assert_eq!(registry::check(&outside_the_tables), Ok(()), "an edit, not the dialect's");
        let probes = [
            replaced(&base, table, "pub const PATH_BANS: &[PathBan] = &[#[cfg(test)] PathBan {"),
            replaced(
                &base,
                libm_scope,
                "    scope: Everywhere,\n    message: \"direct use of `libm`",
            ),
            replaced(
                &base,
                libm_scope,
                "    scope: self::BanScope::Everywhere,\n    message: \"direct use of `libm`",
            ),
            replaced(
                &base,
                libm_scope,
                "    scope: BanScope::Somewhere,\n    message: \"direct use of `libm`",
            ),
            replaced(&base, "    segment: \"libm\",", "    #[cfg(test)]\n    segment: \"libm\","),
            replaced(&base, "    segment: \"libm\",", "    segment: concat!(\"li\", \"bm\"),"),
            replaced(&base, "pub const RULES: &[Rule]", "#[cfg(any())]\npub const RULES: &[Rule]"),
            format!("{base}\nconst r#PATH_BANS: &[PathBan] = &[];\n"),
            replaced(
                &base,
                "    planned(\n        \"alloc-after-init\",",
                "    unplanned(\n        \"alloc-after-init\",",
            ),
            replaced(&base, "    segment: \"libm\",", "    segment: \"libm\"suffix,"),
            replaced(
                &base,
                libm_scope,
                "    scope: ::BanScope::Everywhere,\n    message: \
                                         \"direct use of `libm`",
            ),
        ];
        for (index, probe) in probes.iter().enumerate() {
            let verdict = registry::check(probe);
            assert!(verdict.is_err(), "probe {index} must give no verdict");
        }
    }

    // Goal: each value outside the registry's dialect gives no verdict with its own reason: a
    // computed value, a list with an element that is not a string literal, a reference to
    // something other than a list, and a name that is not `Enum::Variant`.
    #[test]
    fn registry_values_outside_the_dialect_give_their_reason() {
        let base = real(super::super::source::REGISTRY);
        let segment = "    segment: \"libm\",";
        let allowed = "    allowed: &[\"crates/kernels/src/math.rs\"],";
        let probes = [
            (
                segment,
                "    segment: concat!(\"li\", \"bm\"),",
                "a value that is not a plain string literal, a list of them or an enum variant",
            ),
            (
                allowed,
                "    allowed: &[\"crates/kernels/src/math.rs\", concat!(\"a\", \"b\")],",
                "a list element that is not a string literal",
            ),
            (allowed, "    allowed: &ALLOWED,", "not written as `&[..]`"),
            (
                "    scope: BanScope::Everywhere,\n    message: \"direct use of `libm`",
                "    scope: Everywhere,\n    message: \"direct use of `libm`",
                "a name that is not `Enum::Variant` of a known enum",
            ),
        ];
        for (from, target, reason) in probes {
            let Err(refused) = registry::check(&replaced(&base, from, target)) else {
                panic!("`{target}` gives no verdict");
            };
            assert!(refused.contains(reason), "{target}: {refused}");
        }
    }

    // Goal: a registry that starts with a byte order mark, a shebang line or both reads with no
    // unproven change against the same registry without them, on either side.
    #[test]
    fn a_marked_registry_reads_the_same_rows() {
        let base = real(super::super::source::REGISTRY);
        let marked = [
            format!("\u{feff}{base}"),
            format!("#!/bin/sh —\n{base}"),
            format!("\u{feff}#!/bin/sh\n{base}"),
        ];
        for text in &marked {
            let first = text.lines().next();
            assert_eq!(registry::unproven_rows(&base, text), Ok(Vec::new()), "{first:?}");
            assert_eq!(registry::unproven_rows(text, &base), Ok(Vec::new()), "{first:?}");
        }
    }

    // Goal: a registry row change needs no mutant if every field it changes is one the
    // rule-set check compares or one that only documents: a reworded message, summary,
    // reference, description or detail, a shrunk allowed list and a new ban row are covered.
    #[test]
    fn registry_rows_are_covered_field_by_field() {
        let base = real(super::super::source::REGISTRY);
        let ban = "pub const PATH_BANS: &[PathBan] = &[PathBan {";
        let covered = [
            base.clone(),
            replaced(&base, "direct use of `libm`;", "a direct use of `libm`;"),
            replaced(
                &base,
                "summary: \"Every ADR is listed in `docs/design/README.md`.\",\n        \
                 detail: \"\",\n        reference: \"ADR-0000\",",
                "summary: \"Every ADR is listed.\",\n        detail: \"Read from the index.\",\n  \
                 \x20     reference: \"ADR-0001\",",
            ),
            replaced(&base, "proves that nothing allocates after init.", "proves it."),
            replaced(&base, "so that `cfg_attr` and macro bodies are included.", "so."),
            replaced(&base, "allowed: &[\"crates/kernels/src/math.rs\"]", "allowed: &[]"),
            replaced(
                &base,
                ban,
                "pub const PATH_BANS: &[PathBan] = &[PathBan { identifier: \"a-new-ban\", segment: \
                 \"banned\", allowed: &[], scope: BanScope::Everywhere, message: \"a ban\" }, \
                 PathBan {",
            ),
        ];
        for (index, probe) in covered.iter().enumerate() {
            assert_eq!(registry::unproven_rows(&base, probe), Ok(Vec::new()), "probe {index}");
        }
    }

    // Goal: a row's identifier field is read as `id` or as `identifier`, so renaming it in
    // every row matches each row to itself and leaves nothing unproven, whichever side has
    // which spelling; a row with both, or with neither, gives no verdict.
    #[test]
    fn registry_rows_are_matched_by_either_identifier_field() {
        let base = real(super::super::source::REGISTRY);
        let renamed = base.replace(" identifier: \"", " id: \"");
        assert!(renamed.contains("    id: \"direct-libm\","), "the rows are renamed");
        assert!(!renamed.contains(" identifier: \""), "no row keeps `identifier`");
        assert_eq!(registry::unproven_rows(&base, &renamed), Ok(Vec::new()), "head `id`");
        assert_eq!(registry::unproven_rows(&renamed, &base), Ok(Vec::new()), "base `id`");
        let row = "    identifier: \"direct-libm\",\n";
        let both = replaced(&base, row, &format!("{row}    id: \"direct-libm\",\n"));
        let twice = registry::unproven_rows(&base, &both).unwrap_err();
        assert!(twice.contains("a row of `PATH_BANS`"), "{twice}");
        assert!(twice.contains("has both `id` and `identifier`"), "{twice}");
        let neither = registry::unproven_rows(&renamed, &replaced(&base, row, "")).unwrap_err();
        assert!(neither.contains("neither `id` nor `identifier`"), "{neither}");
    }

    // Goal: a changed `mechanism`, a planned row added or removed, and a field no check knows
    // are unproven, each naming the field, the row and the table. A row without an id, or two
    // rows that share one, give no verdict.
    #[test]
    fn registry_rows_outside_the_checks_are_unproven() {
        let base = real(super::super::source::REGISTRY);
        let alloc = "    planned(\n        \"alloc-after-init\",\n        \"test\",";
        let alloc_line = base[..base.find(alloc).unwrap()].lines().count() + 1;
        let unproven = [
            (
                replaced(&base, alloc, &alloc.replace("\"test\"", "\"ci\"")),
                format!(
                    "the change at xtask/src/tidy/registry.rs:{alloc_line} to `mechanism` of \
                     `alloc-after-init` in `PLANNED` is neither compared"
                ),
                1,
            ),
            (
                replaced(
                    &base,
                    alloc,
                    &format!("    planned(\"new\", \"ci\", \"A.\", \"ADR-0001\"),\n{alloc}"),
                ),
                "to `id` of `new` in `PLANNED`".to_owned(),
                2,
            ),
            (
                replaced(&base, alloc, &alloc.replace("alloc-after-init", "alloc-at-init")),
                format!("registry.rs:{alloc_line} of the base to `id` of `alloc-after-init`"),
                4,
            ),
            (
                replaced(
                    &base,
                    "    segment: \"libm\",",
                    "    segment: \"libm\",\n    also: \"x\",",
                ),
                "to `also` of `direct-libm` in `PATH_BANS`".to_owned(),
                1,
            ),
        ];
        for (probe, expected, count) in &unproven {
            let found = registry::unproven_rows(&base, probe).unwrap();
            assert!(found.iter().any(|item| item.contains(expected.as_str())), "{found:?}");
            assert_eq!(found.len(), *count, "{found:?}");
        }
        let anonymous = replaced(&base, "    identifier: \"direct-libm\",\n", "");
        let no_id = registry::unproven_rows(&base, &anonymous).unwrap_err();
        assert!(no_id.contains("a row of `PATH_BANS` in xtask/src/tidy/registry.rs has no id"));
        let twice = replaced(&base, "identifier: \"adr-number\"", "identifier: \"adr-index\"");
        let shared = registry::unproven_rows(&base, &twice).unwrap_err();
        assert!(shared.contains("two rows of `RULES`"), "{shared}");
    }

    // Goal: each of these ways to hide a loosening in a rule module gives no verdict:
    // `#[cfg(test)]` on a statement, a raw identifier, `#[path]` with a renamed registry, and
    // calls of a `check_*` name in another form; and so do their neighbours.
    #[test]
    fn rule_module_forms_outside_the_dialect_give_no_verdict() {
        let module = "xtask/src/tidy/rust_source.rs";
        let base = real(module);
        assert!(rules::call_sites(module, &base).is_ok());
        let derives = "        self.check_derives(&node.attrs);\n        visit::visit_item_struct";
        let bans = "        for ban in PATH_BANS {\n            let applies";
        let import = "use super::registry::{self, MACRO_BANS, PATH_BANS};";
        let statements = [
            "#[cfg(test)]\nself.check_derives(&node.attrs);",
            "#[expect(unused)]\nself.check_derives(&node.attrs);",
            "Self::check_derives(self, &node.attrs);",
            "let f = Self::check_derives;",
            "fn check_derives(_: &[Attribute]) {}",
            "let _ = format!(\"{}\", stringify!(check_derives));",
            "let _ = include_str!(\"x\");",
        ];
        let mut probes: Vec<String> = statements
            .iter()
            .map(|statement| {
                replaced(&base, derives, &format!("{statement}\n        visit::visit_item_struct"))
            })
            .collect();
        probes.extend([
            replaced(
                &base,
                bans,
                "const r#PATH_BANS: &[registry::PathBan] = &[];\nfor ban in \
                                   PATH_BANS {\nlet applies",
            ),
            replaced(
                &base,
                import,
                "use super::registry as rules;\n#[path = \"tables.rs\"]\nmod \
                                     registry;\nuse registry::{MACRO_BANS, PATH_BANS};",
            ),
            replaced(&base, import, "use crate::other::{self as registry, MACRO_BANS, PATH_BANS};"),
            replaced(&base, import, "use super::registry::*;"),
            format!("{base}\ntrait Look {{ fn check_derives(&mut self, _: &[Attribute]); }}\n"),
            format!("{base}\n#[cfg(unix)]\nfn extra() {{}}\n"),
            format!("{base}\n#[cfg_attr(test, derive(Debug))]\nstruct Extra;\n"),
            format!("{base}\nmod extra {{}}\n"),
            format!("{base}\nfn extra() {{ impl Visitor<'_> {{ fn check_more(&self) {{}} }} }}\n"),
        ]);
        for (index, probe) in probes.iter().enumerate() {
            assert!(
                rules::call_sites(module, probe).is_err(),
                "probe {index} must give no verdict"
            );
        }
    }

    // Goal: a call redirected from `self.check_derives` to a free function of the same name is
    // in the dialect, but it is another call site, so the rule-set check reports it.
    #[test]
    fn a_look_alike_call_is_another_call_site() {
        let module = "xtask/src/tidy/rust_source.rs";
        let base = real(module);
        let unqualified = replaced(
            &base,
            "        self.check_derives(&node.attrs);\n        visit::visit_item_struct",
            "        check_derives(&node.attrs);\n        visit::visit_item_struct",
        );
        let head = format!("{unqualified}\nfn check_derives(_: &[Attribute]) {{}}\n");
        let before = rules::call_sites(module, &base).unwrap();
        let after = rules::call_sites(module, &head).unwrap();
        let site = ("Visitor::visit_item_struct".to_owned(), "self.check_derives".to_owned());
        assert!(before.contains(&site), "{after:?}");
        assert!(!after.contains(&site), "{after:?}");
    }

    /// A tree whose lint library is the real one, with `edit` applied to `lib.rs` and `extra`
    /// files written.
    fn library_with(
        name: &str,
        extra: &[(&str, &str)],
        edit: impl Fn(&str) -> String,
    ) -> Result<lints::Library, String> {
        let scratch = Scratch::new(name);
        let modules = [
            "lints/src/float_reduction.rs",
            "lints/src/recursion.rs",
            "lints/src/unbounded_for.rs",
            "lints/src/underscore_must_use.rs",
        ];
        for file in modules {
            scratch.write(file, &real(file));
        }
        scratch.write("lints/src/lib.rs", &edit(&real("lints/src/lib.rs")));
        for (relative, text) in extra {
            scratch.write(relative, text);
        }
        lints::library(scratch.root())
    }

    // Goal: the lint library is read with its levels and registrations, and each of these
    // ways to hide a lowered lint gives no verdict: a description that is not a literal, another
    // visibility, an uncompiled file, `#[path]`, a shadowing static, a renamed declaring macro, a
    // declaration inside a function, and a macro that may declare a lint.
    #[test]
    fn lint_library_forms_outside_the_dialect_give_no_verdict() {
        let real_library = library_with("ratchet-lints-real", &[], str::to_owned).unwrap();
        let levels: Vec<(String, &str)> = real_library
            .declarations
            .iter()
            .map(|lint| (lint.name.clone(), lint.level.as_str()))
            .collect();
        let expected = ["float_reduction", "recursion", "unbounded_for", "underscore_must_use"]
            .map(|lint| (format!("nami_{lint}"), "Deny"));
        assert_eq!(levels, expected);
        assert_eq!(real_library.registered.len(), 4);
        let declaration =
            "    pub NAMI_RECURSION,\n    Deny,\n    \"function that can call itself (ADR-0006)\"";
        let edits: [(&str, &str); 8] = [
            (
                declaration,
                "    pub NAMI_RECURSION,\n    Warn,\n    concat!(\"function that can call itself \
                 (ADR-0006)\")",
            ),
            (
                declaration,
                "    pub(crate) NAMI_RECURSION,\n    Warn,\n    \"function that can call itself \
                 (ADR-0006)\"",
            ),
            ("mod recursion;", "#[path = \"recursion.rs\"]\nmod recursion;"),
            (
                "    dylint_linting::init_config(session);",
                "    static NAMI_RECURSION: u8 = 0;\n    dylint_linting::init_config(session);",
            ),
            (
                "use rustc_session::Session;",
                "use rustc_session::Session;\nuse dylint_linting::declare_lint as quiet;",
            ),
            (
                "    dylint_linting::init_config(session);",
                "    dylint_linting::declare_lint! { pub NAMI_X, Allow, \"x\" }\n    \
                 dylint_linting::init_config(session);",
            ),
            (
                "dylint_linting::dylint_library!();",
                "dylint_linting::dylint_library!();\ndylint_linting::declare_late_lint! { pub \
                 NAMI_Y, Warn, \"y\" }",
            ),
            (
                "dylint_linting::dylint_library!();",
                "dylint_linting::dylint_library!();\ninclude!(\"more.rs\");",
            ),
        ];
        let description = "\"function that can call itself (ADR-0006)\"\n}";
        let more: [(&str, &str); 3] = [
            ("    Deny,\n    \"function that can", "    Denied,\n    \"function that can"),
            (description, "\"function that can call itself (ADR-0006)\"suffix\n}"),
            (description, "\"function that can call itself (ADR-0006)\", extra\n}"),
        ];
        for (index, (old, new)) in edits.iter().chain(&more).enumerate() {
            let probe = library_with("ratchet-lints-probe", &[], |text| replaced(text, old, new));
            assert!(probe.is_err(), "probe {index} must give no verdict: {probe:?}");
        }
        let stray = [("lints/src/notes/levels.rs", "pub NAMI_RECURSION, Deny, \"x\"\n")];
        let uncompiled = library_with("ratchet-lints-stray", &stray, str::to_owned).unwrap_err();
        assert!(uncompiled.contains("does not declare"), "{uncompiled}");
    }

    // Goal: each lint declaration outside the literal form gives no verdict with its reason: an
    // attribute on the declaring macro, an attribute other than a doc comment inside it, a `#`
    // that starts no attribute, no `pub`, a missing comma after the name or the level, a level
    // that is not a name, and an unknown level.
    #[test]
    fn lint_declaration_forms_give_their_reason() {
        let first = "dylint_linting::dylint_library!();\n\ndylint_linting::declare_lint! {";
        let name = "    pub NAMI_RECURSION,\n    Deny,";
        let not_literal = "a lint declaration not in the form `pub NAME, Level, \"description\"`";
        let probes = [
            (
                first,
                "dylint_linting::dylint_library!();\n\n#[cfg(any())]\n\
                 dylint_linting::declare_lint! {",
                "an attribute on a lint declaration",
            ),
            (name, "    #[cfg(any())]\n    pub NAMI_RECURSION,\n    Deny,", not_literal),
            (name, "    # pub NAMI_RECURSION,\n    Deny,", not_literal),
            (name, "    NAMI_RECURSION,\n    Deny,", not_literal),
            (name, "    pub NAMI_RECURSION\n    Deny,", not_literal),
            (name, "    pub NAMI_RECURSION,\n    \"Deny\",", not_literal),
            (name, "    pub NAMI_RECURSION,\n    Deny", not_literal),
            (name, "    pub NAMI_RECURSION,\n    Denied,", not_literal),
        ];
        for (old, new, reason) in probes {
            let probe = library_with("ratchet-lints-reason", &[], |text| replaced(text, old, new));
            let Err(refused) = probe else {
                panic!("`{new}` gives no verdict");
            };
            assert!(refused.contains(reason), "{new}: {refused}");
        }
    }

    // Goal: in a module file of the lint library, each form outside the dialect gives no
    // verdict with its own reason: a `#[cfg(test)]` that is not on `mod tests`, a declaration
    // below the top, a file module outside `lib.rs`, an `include` inside a macro, and a binding
    // of a declared lint's name.
    #[test]
    fn lint_module_forms_outside_the_dialect_give_no_verdict() {
        let in_module = [
            ("#[cfg(test)]\nmod other {}\n", "`#[cfg(test)]` on the module `other`"),
            ("#[cfg(test)]\nfn other() {}\n", "`#[cfg(test)]` on the function `other`"),
            ("mod inner { dylint_linting::declare_lint! { pub NAMI_Z, Deny, \"z\" } }\n", "below"),
            ("mod deeper;\n", "the file module `deeper` outside `lib.rs`"),
            ("fn f() { let _ = format!(\"{}\", include_str!(\"x\")); }\n", "`include_str` inside"),
            ("use crate::NAMI_RECURSION;\n", "an import named `NAMI_RECURSION`"),
            ("const NAMI_RECURSION: u8 = 0;\n", "a constant named `NAMI_RECURSION`"),
            ("fn f() { let NAMI_RECURSION = 0; }\n", "a binding named `NAMI_RECURSION`"),
        ];
        for (extra, reason) in in_module {
            let text = format!("{}\n{extra}", real("lints/src/recursion.rs"));
            let files = [("lints/src/recursion.rs", text.as_str())];
            let error = library_with("ratchet-lints-module", &files, str::to_owned).unwrap_err();
            assert!(error.contains(reason), "{extra}: {error}");
        }
    }

    /// A type of 600 nested generic arguments, `V<V<…u8…>>`: twice the depth at which `syn`'s
    /// parser overflows a test thread's 2 MiB stack.
    fn too_deep() -> String {
        format!("type T = {}u8{};\n", "V<".repeat(600), ">".repeat(600))
    }

    // Goal: a file of the dialect nested too deep for `syn` is outside the dialect, with an
    // error that names the depth, not a stack overflow that aborts the ratchet.
    #[test]
    fn a_file_too_deep_for_syn_does_not_parse() {
        let Err(refused) = super::parse("lints/src/deep.rs", &too_deep()) else {
            panic!("a file too deep for syn is refused");
        };
        assert!(refused.starts_with("lints/src/deep.rs does not parse: "), "{refused}");
        assert!(refused.contains("levels deep, more than the 512"), "{refused}");
    }

    // Goal: a path is written back with its leading `::`, which makes it another path.
    #[test]
    fn a_path_keeps_its_leading_colons() {
        let absolute: syn::Path = syn::parse_quote!(::syn::visit::Visit);
        let relative: syn::Path = syn::parse_quote!(syn::visit::Visit);
        assert_eq!(super::path_text(&absolute), "::syn::visit::Visit");
        assert_eq!(super::path_text(&relative), "syn::visit::Visit");
    }

    // Goal: a file of one token tree fewer than the bound is read whole: the walk needs one pass
    // per tree and one more to find the stack empty, and has exactly that many.
    #[test]
    fn identifiers_reads_a_file_just_within_the_bound() {
        let last = proc_macro2::Ident::new("last", proc_macro2::Span::call_site());
        let filler = proc_macro2::TokenTree::Punct(proc_macro2::Punct::new(
            ';',
            proc_macro2::Spacing::Alone,
        ));
        let fillers = usize::try_from(super::TOKENS_MAX - 2).expect("the bound fits a usize");
        let stream: proc_macro2::TokenStream =
            iter::repeat_n(filler, fillers).chain([proc_macro2::TokenTree::Ident(last)]).collect();
        let found = super::identifiers(stream);
        let names: Vec<String> = found.iter().map(ToString::to_string).collect();
        assert_eq!(names, ["last"], "the walk reaches the last tree");
    }

    // Goal: a file of as many token trees as the bound is refused: its walk needs one pass more
    // than the bound allows.
    #[test]
    #[should_panic(expected = "a file has 2000000 or more token trees")]
    fn identifiers_refuses_a_file_at_the_bound() {
        let filler = proc_macro2::TokenTree::Punct(proc_macro2::Punct::new(
            ';',
            proc_macro2::Spacing::Alone,
        ));
        let trees = usize::try_from(super::TOKENS_MAX).expect("the bound fits a usize");
        let _found = super::identifiers(iter::repeat_n(filler, trees).collect());
    }

    // Goal: identifiers come in the order they are written, those inside a group in their place.
    #[test]
    fn identifiers_come_in_written_order() {
        let stream: proc_macro2::TokenStream = "a (b, [c d]) e".parse().expect("the text lexes");
        let names: Vec<String> =
            super::identifiers(stream).iter().map(ToString::to_string).collect();
        assert_eq!(names, ["a", "b", "c", "d", "e"]);
    }
}
