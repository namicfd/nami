//! `ci`'s gate runs every recipe of `just check-full`, each once (ADR-0009). The gate's jobs
//! name their recipes on `run: just ...` lines of `.github/workflows/ci.yml` instead of running
//! `just check-full`, so a recipe added to `check-full` runs in CI only once a job names it.
//! This test, which `just check` runs, fails until then.
//!
//! Both files are read only in the shapes they use; any other shape fails the test, so that a
//! recipe cannot escape the comparison by being written differently.

use std::fs;
use std::path::Path;

/// The most recipes that the expansion of `check-full` may visit: a bound on its loop
/// (ADR-0006), far above the dozen the justfile has.
const VISIT_LIMIT: u32 = 64;

/// A recipe of the justfile: its name, the recipes it depends on, and whether it has a body.
struct Recipe {
    name: String,
    dependencies: Vec<String>,
    has_body: bool,
}

/// The text of the file at `relative` from the repository root.
fn read(relative: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask is a member");
    let path = root.join(relative);
    assert!(path.is_file(), "{} exists", path.display());
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// True if `word` is a plain recipe name: a lowercase letter, then lowercase letters, digits
/// and dashes. A flag such as `--list` is not one.
fn is_recipe_name(word: &str) -> bool {
    word.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
        && word.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The recipes of `justfile`, in order. A line at the margin is a comment, a `set`, or a
/// recipe's header `name [parameters]: [dependencies]`; an indented line is the body of the
/// recipe above it. Anything else fails.
fn recipes(justfile: &str) -> Vec<Recipe> {
    let mut found: Vec<Recipe> = Vec::new();
    for line in justfile.lines() {
        if line.trim().is_empty() || line.starts_with('#') || line.starts_with("set ") {
            continue;
        }
        if line.starts_with(' ') {
            let recipe = found.last_mut().expect("an indented line follows a recipe's header");
            recipe.has_body = true;
            continue;
        }
        let (head, tail) = line.split_once(':').unwrap_or_else(|| panic!("a header: {line}"));
        let name = head.split_whitespace().next().unwrap_or_else(|| panic!("named: {line}"));
        let dependencies: Vec<String> = tail.split_whitespace().map(str::to_owned).collect();
        assert!(is_recipe_name(name), "a plain recipe name: {line}");
        assert!(dependencies.iter().all(|d| is_recipe_name(d)), "plain dependencies: {line}");
        found.push(Recipe { name: name.to_owned(), dependencies, has_body: false });
    }
    assert!(!found.is_empty(), "the justfile has recipes");
    found
}

/// The recipes that `just <recipe>` runs, sorted: its dependencies, where a dependency that
/// only groups others (dependencies and no body) stands for those others in turn.
fn leaf_recipes(all: &[Recipe], recipe: &str) -> Vec<String> {
    let find = |name: &str| {
        all.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("a recipe `{name}`"))
    };
    let top = find(recipe);
    assert!(!top.has_body && !top.dependencies.is_empty(), "`{recipe}` only groups recipes");
    let mut pending: Vec<String> = top.dependencies.clone();
    let mut leaves: Vec<String> = Vec::new();
    for _ in 0..VISIT_LIMIT {
        let Some(name) = pending.pop() else { break };
        let found = find(&name);
        match (found.dependencies.is_empty(), found.has_body) {
            (false, false) => pending.extend(found.dependencies.iter().cloned()),
            (true, true) => leaves.push(name),
            _ => panic!("`{name}` has either dependencies or a body, not both"),
        }
    }
    assert!(pending.is_empty(), "`{recipe}` expands into at most {VISIT_LIMIT} recipes");
    leaves.sort();
    leaves
}

/// True if `line` names `just` as a word, as a command does.
fn mentions_just(line: &str) -> bool {
    line.match_indices("just").any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let after = line[at + "just".len()..].chars().next();
        let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        !before.is_some_and(is_word) && !after.is_some_and(is_word)
    })
}

/// The recipes that the `run: just ...` lines of `workflow` run, sorted. Outside comments, a
/// line that names `just` is such a `run:` line or a step's `name:`; anything else fails, as a
/// recipe run from a script would escape the comparison.
fn workflow_recipes(workflow: &str) -> Vec<String> {
    let mut recipes: Vec<String> = Vec::new();
    for line in workflow.lines().map(str::trim) {
        if line.starts_with('#') || !mentions_just(line) {
            continue;
        }
        if let Some(command) = line.strip_prefix("run: just ") {
            let names = command.split_whitespace();
            assert!(names.clone().all(is_recipe_name), "plain recipe names only: {line}");
            recipes.extend(names.map(str::to_owned));
            continue;
        }
        assert!(
            line.starts_with("- name: ") || line.starts_with("name: "),
            "`just` runs only on a line of its own, `run: just <recipes>`: {line}"
        );
    }
    recipes.sort();
    recipes
}

// Goal: the gate jobs of `ci.yml` run every recipe of `just check-full`, each once, and
// nothing else. Method: expand `check-full` through the recipes that only group others, read
// the recipes on `ci.yml`'s `run: just` lines, and compare the two sorted lists. A recipe that
// `check-full` gains, or a job loses, makes them differ; so does a recipe run twice.
#[test]
fn ci_gate_runs_every_check_full_recipe_once() {
    let expected = leaf_recipes(&recipes(&read("justfile")), "check-full");
    let run = workflow_recipes(&read(".github/workflows/ci.yml"));
    let mut unique = expected.clone();
    unique.dedup();
    assert_eq!(unique, expected, "check-full reaches each recipe once");
    assert_eq!(
        run, expected,
        "the `run: just` lines of .github/workflows/ci.yml must run every recipe of `just \
         check-full`, each once: add a missing recipe to a gate job's `run: just` line"
    );
}

// Goal: the readers fail closed. Method: a recipe run from a script, with arguments or with a
// comment, fails the workflow reader; a header without a colon and a recipe with both
// dependencies and a body fail the justfile reader.
#[test]
fn unexpected_shapes_fail() {
    let workflow = |text: &'static str| std::panic::catch_unwind(|| workflow_recipes(text));
    assert!(workflow("run: |\n  just test\n").is_err(), "a script");
    assert!(workflow("run: just test --flag\n").is_err(), "an argument");
    assert!(workflow("run: just test # why\n").is_err(), "a trailing comment");
    assert_eq!(
        workflow("# just test\n- name: just test\nrun: just a b\n").ok(),
        Some(vec!["a".to_owned(), "b".to_owned()])
    );
    let justfile = |text: &'static str| {
        std::panic::catch_unwind(|| leaf_recipes(&recipes(text), "check-full"))
    };
    assert!(justfile("check-full a\n").is_err(), "a header without a colon");
    assert!(justfile("check-full: a\na: b\n    x\nb:\n    y\n").is_err(), "a mixed recipe");
    assert_eq!(
        justfile("check-full: a b\na: c\nb:\n    y\nc:\n    z\n").ok(),
        Some(vec!["b".to_owned(), "c".to_owned()])
    );
}
