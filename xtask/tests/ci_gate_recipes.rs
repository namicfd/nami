//! `ci`'s gate runs every recipe of `just check-full`, each once (ADR-0009). The gate's jobs
//! name their recipes on `run: just ...` lines of `.github/workflows/ci.yml` instead of running
//! `just check-full`, so a recipe added to `check-full` runs in CI only once a job names it.
//! This test, which `just check` runs, fails until then.
//!
//! Both files are read only in the shapes they use; any other shape fails the test, so that a
//! recipe cannot escape the comparison by being written differently.

use std::fs;
use std::panic::{UnwindSafe, catch_unwind};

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
    let root = xtask::workspace_root();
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

/// The recipes on the `run: just ...` lines of `text`, a job's lines or the lines before the
/// jobs, in order. Outside comments, a line that names `just` is such a `run:` line or a
/// step's `name:`; anything else fails, as a recipe run from a script would escape the
/// comparison.
fn run_recipes(text: &str) -> Vec<String> {
    let mut recipes: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim) {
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
    recipes
}

/// A job of a workflow: its key, and the lines below its header, comments left out.
struct Job {
    key: String,
    body: String,
}

/// The text of `workflow` before its line `jobs:`, and the jobs after it. A job's header is
/// its key, indented two spaces, then a colon; a line indented deeper belongs to the job
/// above. Blank lines and comments are skipped; anything else fails.
fn jobs(workflow: &str) -> (String, Vec<Job>) {
    let (preamble, rest) = workflow.split_once("\njobs:\n").expect("a line `jobs:`");
    let mut found: Vec<Job> = Vec::new();
    for line in rest.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if line.starts_with("    ") {
            let job = found.last_mut().unwrap_or_else(|| panic!("a job's line: {line}"));
            job.body.push_str(line);
            job.body.push('\n');
            continue;
        }
        let header = line.strip_prefix("  ").and_then(|text| text.strip_suffix(':'));
        let key = header
            .filter(|name| is_recipe_name(name))
            .unwrap_or_else(|| panic!("a job's header `  <key>:`: {line}"));
        found.push(Job { key: key.to_owned(), body: String::new() });
    }
    assert!(!found.is_empty(), "the workflow has jobs");
    (preamble.to_owned(), found)
}

/// The jobs that `gate` needs, from its one line `needs: [<jobs>]`.
fn gate_needs(gate: &Job) -> Vec<String> {
    let lines: Vec<&str> =
        gate.body.lines().map(str::trim).filter(|line| line.starts_with("needs:")).collect();
    let [line] = lines.as_slice() else { panic!("`gate` has one `needs:` line: {lines:?}") };
    let inner = line.strip_prefix("needs: [").and_then(|text| text.strip_suffix(']'));
    let list = inner.unwrap_or_else(|| panic!("`needs: [<jobs>]`: {line}"));
    let needs: Vec<String> = list.split(',').map(|key| key.trim().to_owned()).collect();
    assert!(needs.iter().all(|key| is_recipe_name(key)), "job keys only: {line}");
    needs
}

/// Checks that `gate` reads the result of each job in `needs` once, into a variable
/// `<NAME>: ${{ needs.<job>.result }}`, and names each such variable once more, in its loop
/// over the parts. A part left out of the loop would let `gate` pass while that part fails.
fn check_gate_loop(gate: &Job, needs: &[String]) {
    let mut read: Vec<String> = Vec::new();
    for line in gate.body.lines().map(str::trim).filter(|line| line.contains("needs.")) {
        let parts =
            line.strip_suffix(".result }}").and_then(|text| text.split_once(": ${{ needs."));
        let (name, job) =
            parts.unwrap_or_else(|| panic!("`<NAME>: ${{{{ needs.<job>.result }}}}`: {line}"));
        let uses = gate.body.matches(&format!("${{{name}}}")).count();
        assert_eq!(uses, 1, "the loop of `gate` names `${{{name}}}`, the result of `{job}`, once");
        read.push(job.to_owned());
    }
    read.sort();
    let mut expected = needs.to_vec();
    expected.sort();
    assert_eq!(read, expected, "`gate` reads the result of each job it needs, once");
}

/// The recipes that the jobs `gate` needs run on their `run: just ...` lines, sorted, after
/// checking `gate`'s loop ([`check_gate_loop`]). Any other job that runs a recipe fails:
/// `gate` would pass without it.
fn workflow_recipes(workflow: &str) -> Vec<String> {
    let (preamble, all) = jobs(workflow);
    assert!(run_recipes(&preamble).is_empty(), "recipes run only in jobs");
    let gate = all.iter().find(|job| job.key == "gate").expect("a job `gate`");
    let needs = gate_needs(gate);
    assert!(
        needs.iter().all(|key| all.iter().any(|job| &job.key == key)),
        "`gate` needs only jobs of the workflow: {needs:?}"
    );
    check_gate_loop(gate, &needs);
    let mut recipes: Vec<String> = Vec::new();
    for job in &all {
        let run = run_recipes(&job.body);
        assert!(
            run.is_empty() || needs.contains(&job.key),
            "job `{}` runs recipes, but `gate` does not need it",
            job.key
        );
        recipes.extend(run);
    }
    recipes.sort();
    recipes
}

// Goal: the jobs that `ci.yml`'s `gate` needs run every recipe of `just check-full`, each
// once, and nothing else, and `gate` fails when any of them fails. Method: expand `check-full`
// through the recipes that only group others, read the recipes on the `run: just` lines of
// `gate`'s needed jobs, and compare the two sorted lists. A recipe that `check-full` gains, or
// a job loses, makes them differ; so does a recipe run twice. A recipe run by a job that
// `gate` does not need, or a needed job that `gate`'s loop leaves out, fails the reader.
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

/// The message of the panic that `run` raises; fails if it returns instead.
fn panic_message<T>(run: impl FnOnce() -> T + UnwindSafe) -> String {
    let payload = catch_unwind(run).err().expect("the reader panics");
    let owned = payload.downcast_ref::<String>().cloned();
    let message = owned.or_else(|| payload.downcast_ref::<&str>().map(|text| (*text).to_owned()));
    message.expect("the panic carries a text message")
}

/// A workflow whose job `gate` needs job `a`, with `a`'s lines `job_a` and `extra` after it.
fn workflow_with(job_a: &str, extra: &str) -> String {
    let gate = "  gate:\n    needs: [a]\n    env:\n      A: ${{ needs.a.result }}\n    \
                run: for part in ${A}; do\n";
    format!("name: ci\njobs:\n  a:\n{job_a}{extra}{gate}")
}

// Goal: the readers fail closed, each for the reason it names. Method: a recipe run from a
// script, with an argument or with a comment, a job that runs a recipe outside `gate`'s
// needs, a needed job that `gate`'s loop or variables leave out, and a misindented header fail
// the workflow reader; a header without a colon and a recipe with both dependencies and a body
// fail the justfile reader. A well-formed workflow and justfile read as expected.
#[test]
fn unexpected_shapes_fail() {
    let workflow = |job_a: &str, extra: &str| {
        let text = workflow_with(job_a, extra);
        panic_message(move || workflow_recipes(&text))
    };
    let only_line = "`just` runs only on a line of its own";
    assert!(workflow("    run: |\n      just test\n", "").contains(only_line), "a script");
    let plain = "plain recipe names only";
    assert!(workflow("    run: just test --flag\n", "").contains(plain), "an argument");
    assert!(workflow("    run: just test # why\n", "").contains(plain), "a comment");
    let outside = workflow("    run: just a\n", "  b:\n    run: just b\n");
    assert!(outside.contains("job `b` runs recipes, but `gate` does not need it"), "{outside}");
    let unread = panic_message(|| workflow_recipes(&workflow_with("", "").replace("${A};", ";")));
    assert!(unread.contains("the loop of `gate` names `${A}`"), "{unread}");
    let two_needs = workflow_with("", "").replace("[a]", "[a, b]") + "  b:\n    run: true\n";
    let unneeded = panic_message(move || workflow_recipes(&two_needs));
    assert!(unneeded.contains("reads the result of each job it needs"), "{unneeded}");
    let header = panic_message(|| workflow_recipes("name: ci\njobs:\n   a:\n"));
    assert!(header.contains("a job's header"), "{header}");
    let good_workflow = workflow_with("    - name: just a\n    # just c\n    run: just a b\n", "");
    assert_eq!(workflow_recipes(&good_workflow), ["a", "b"], "a well-formed workflow");
    let justfile =
        |text: &'static str| panic_message(move || leaf_recipes(&recipes(text), "check-full"));
    assert!(justfile("check-full a\n").contains("a header"), "a header without a colon");
    let mixed = justfile("check-full: a\na: b\n    x\nb:\n    y\n");
    assert!(mixed.contains("either dependencies or a body"), "{mixed}");
    let good = recipes("check-full: a b\na: c\nb:\n    y\nc:\n    z\n");
    assert_eq!(leaf_recipes(&good, "check-full"), ["b", "c"], "a well-formed justfile");
}
