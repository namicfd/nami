//! `ci`'s gate runs every recipe of `just check-full`, each once (ADR-0009), on either of its
//! two paths (ADR-20261204-1907). The cargo path's jobs name their recipes on `run: just ...`
//! lines of `.github/workflows/ci.yml` instead of running `just check-full`, so a recipe added
//! to `check-full` runs in CI only once a job names it. The Bazel path runs the parts of
//! `bazel/check-full.sh`, and [`BAZEL_PARTS`] names the part that covers each recipe, so a
//! recipe added to `check-full` fails until it names one. These tests, which `just check`
//! runs, fail until then.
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
    word.bytes().next().is_some_and(|byte| byte.is_ascii_lowercase())
        && word
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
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
        assert!(
            dependencies.iter().all(|dependency| is_recipe_name(dependency)),
            "plain dependencies: {line}"
        );
        found.push(Recipe { name: name.to_owned(), dependencies, has_body: false });
    }
    assert!(!found.is_empty(), "the justfile has recipes");
    found
}

/// The recipes that `just <recipe>` runs, sorted: its dependencies, where a dependency that
/// only groups others (dependencies and no body) stands for those others in turn.
fn leaf_recipes(all: &[Recipe], recipe: &str) -> Vec<String> {
    let find = |name: &str| {
        all.iter()
            .find(|candidate| candidate.name == name)
            .unwrap_or_else(|| panic!("a recipe `{name}`"))
    };
    let top = find(recipe);
    assert!(!top.has_body, "`{recipe}` only groups recipes");
    assert!(!top.dependencies.is_empty(), "`{recipe}` only groups recipes");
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
    line.match_indices("just").any(|(position, _)| {
        let before = line[..position].chars().next_back();
        let after = line[position + "just".len()..].chars().next();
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
        assert!(found.iter().all(|job| job.key != key), "each job key once: {line}");
        found.push(Job { key: key.to_owned(), body: String::new() });
    }
    assert!(!found.is_empty(), "the workflow has jobs");
    (preamble.to_owned(), found)
}

/// The lines of `gate`'s job, with placeholders for what varies with its needs: the jobs on
/// its `needs:` line, its `<NAME>: ${{ needs.<job>.result }}` lines (one placeholder for each
/// run of them), and its loop's list of parts. Any other change to `gate` fails the test, so
/// that an edit cannot make `gate` pass while a part fails: it runs whatever its parts
/// concluded ([`GATE_IF`]), and its script fails unless one path ran, each part of it
/// concluded `success` and each part of the other path `skipped` (ADR-20261204-1907). The part
/// labelled `gate (bazel)` is the Bazel path, the others the cargo path ([`check_paths`]).
const GATE_SHAPE: &str = r#"    name: gate
    needs: [<jobs>]
    if: ${{ always() && (vars.NAMI_BAZEL_RUNNER == '' || github.event_name != 'push') }}
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - name: One path of the gate ran, and every part of it passed
        env:
          <NAME>: ${{ needs.<job>.result }}
        run: |
          cargo=()
          bazel=()
          for part in <parts>; do
            echo "${part%=*}: ${part##*=}"
            if [[ "${part%=*}" == "gate (bazel)" ]]; then
              bazel+=("${part##*=}")
            else
              cargo+=("${part##*=}")
            fi
          done
          every() {
            local wanted="$1"
            shift
            for result in "$@"; do
              [[ "${result}" == "${wanted}" ]] || return 1
            done
          }
          if every success "${cargo[@]}" && every skipped "${bazel[@]}"; then
            echo "The cargo path ran and passed."
          elif every skipped "${cargo[@]}" && every success "${bazel[@]}"; then
            echo "The Bazel path ran and passed."
          else
            echo "error: not exactly one path of the gate ran and passed; read the log of" \
              "each part above that is not \`success\` or \`skipped\`" >&2
            exit 1
          fi
"#;

/// `gate`'s `if:` line in [`GATE_SHAPE`]: it runs whatever its parts concluded, on every run
/// but a push while `NAMI_BAZEL_RUNNER` is set, where neither path runs and a push has no
/// required check (ADR-20261205-0356).
const GATE_IF: &str =
    "    if: ${{ always() && (vars.NAMI_BAZEL_RUNNER == '' || github.event_name != 'push') }}\n";

/// The label of `gate`'s part that is the Bazel path; every other part is the cargo path.
const BAZEL_LABEL: &str = "gate (bazel)";

/// The job-level `if:` of each job of the cargo path: it runs unless `NAMI_BAZEL_RUNNER` is
/// set and the run is a pull request from this repository or a merge group, which take the
/// Bazel path, or a push, which takes neither (ADR-20261205-0356). A fork's pull request and
/// any other event always take the cargo path. A merge group and a push have no pull request,
/// so their `fork` is null, never `true`.
const CARGO_PATH_IF: &str = "${{ vars.NAMI_BAZEL_RUNNER == '' \
                             || (github.event_name != 'pull_request' \
                             && github.event_name != 'merge_group' \
                             && github.event_name != 'push') \
                             || github.event.pull_request.head.repo.fork == true }}";

/// The job-level `if:` of the job of the Bazel path: the negation of [`CARGO_PATH_IF`] on every
/// event but a push, where neither holds while `NAMI_BAZEL_RUNNER` is set, and [`GATE_IF`]
/// skips `gate` too.
const BAZEL_PATH_IF: &str = "${{ vars.NAMI_BAZEL_RUNNER != '' \
                             && (github.event_name == 'pull_request' \
                             || github.event_name == 'merge_group') \
                             && github.event.pull_request.head.repo.fork != true }}";

/// Which path of the gate a job that `gate` needs belongs to, by its job-level `if:`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Path {
    /// No `if:`: the job runs on every run.
    Always,
    /// [`CARGO_PATH_IF`].
    Cargo,
    /// [`BAZEL_PATH_IF`].
    Bazel,
}

/// `gate`'s job as [`read_gate`] reads it.
struct Gate {
    /// The job's lines with the placeholders of [`GATE_SHAPE`].
    shape: String,
    /// The `<NAME>: ${{ needs.<job>.result }}` lines, as pairs of `NAME` and `job`.
    results: Vec<(String, String)>,
    /// The loop's list of parts, from `for part in ` to `; do`, its lines joined by a space.
    parts: String,
}

/// True if `word` is a shell variable as `gate` names one: uppercase letters, digits and
/// underscores, starting with a letter.
fn is_variable_name(word: &str) -> bool {
    word.bytes().next().is_some_and(|byte| byte.is_ascii_uppercase())
        && word
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

/// The variable and the job of `gate`'s line `<NAME>: ${{ needs.<job>.result }}`.
fn result_line(line: &str) -> (String, String) {
    let parts = line.strip_suffix(".result }}").and_then(|text| text.split_once(": ${{ needs."));
    let (name, job) =
        parts.unwrap_or_else(|| panic!("`<NAME>: ${{{{ needs.<job>.result }}}}`: {line}"));
    assert!(is_variable_name(name), "an uppercase variable name: {line}");
    assert!(is_recipe_name(job), "a job key: {line}");
    (name.to_owned(), job.to_owned())
}

/// Reads `gate`'s job into its shape, its results and its list of parts. The list starts at
/// the line `for part in ` and runs to the line that ends with `; do`, each line before that
/// ending in a `\`.
fn read_gate(gate: &Job) -> Gate {
    let mut gate_read = Gate { shape: String::new(), results: Vec::new(), parts: String::new() };
    let mut in_list = false;
    for line in gate.body.lines() {
        let text = line.trim();
        let indent = &line[..line.len() - line.trim_start().len()];
        if in_list || text.starts_with("for part in ") {
            if !in_list {
                gate_read.shape.push_str(indent);
                gate_read.shape.push_str("for part in <parts>; do\n");
            }
            let listed = text.strip_prefix("for part in ").unwrap_or(text);
            in_list = !listed.ends_with("; do");
            let ended = listed.strip_suffix("; do").or_else(|| listed.strip_suffix(" \\"));
            let item =
                ended.unwrap_or_else(|| panic!("a line of the list ends ` \\` or `; do`: {line}"));
            gate_read.parts.push_str(item.trim());
            gate_read.parts.push(' ');
            continue;
        }
        let shown = if text.starts_with("needs:") {
            format!("{indent}needs: [<jobs>]\n")
        } else if text.contains("needs.") {
            gate_read.results.push(result_line(text));
            format!("{indent}<NAME>: ${{{{ needs.<job>.result }}}}\n")
        } else {
            format!("{line}\n")
        };
        if !(text.contains("needs.") && gate_read.shape.ends_with(&shown)) {
            gate_read.shape.push_str(&shown);
        }
    }
    assert!(!in_list, "the list of `gate`'s loop ends with `; do`: {}", gate_read.parts);
    gate_read.parts = gate_read.parts.trim_end().to_owned();
    gate_read
}

/// The labels and variables of `gate`'s list of parts `"<label>=${<NAME>}" ...`, in order, as
/// pairs. A label is letters, digits, spaces, dashes and parentheses; anything else in the
/// list fails.
fn loop_parts(parts: &str) -> Vec<(String, String)> {
    let quoted = parts.strip_prefix('"').and_then(|text| text.strip_suffix('"'));
    let inner = quoted.unwrap_or_else(|| panic!("`\"<label>=${{<NAME>}}\" ...`: {parts}"));
    let mut found: Vec<(String, String)> = Vec::new();
    for part in inner.split("\" \"") {
        let split = part
            .split_once("=${")
            .and_then(|(label, rest)| rest.strip_suffix('}').map(|name| (label, name)));
        let (label, name) =
            split.unwrap_or_else(|| panic!("a part `\"<label>=${{<NAME>}}\"`: {part}"));
        let label_byte = |byte: u8| byte.is_ascii_alphanumeric() || b" -()".contains(&byte);
        assert!(label.bytes().all(label_byte), "a plain label: {part}");
        assert!(is_variable_name(name), "an uppercase variable name: {part}");
        found.push((label.to_owned(), name.to_owned()));
    }
    found
}

/// A line of a job that `gate` needs, outside a script, or of the workflow's preamble, as
/// [`plain_entry`] reads it.
struct Entry<'line> {
    /// Its key.
    key: &'line str,
    /// Its value: the text after `: `, or "" when the line ends at the colon.
    value: &'line str,
    /// How many spaces deep the key starts, past a `- `.
    column: usize,
}

/// Reads `line`, a line of `place` (a job outside a script, or the preamble), after checking
/// that it is plain block YAML: spaces, an optional `- `, a key of letters, digits, `_` and `-`,
/// a colon, and either nothing or one space and a value that starts with no space, tab, quote,
/// flow collection, tag, anchor or alias. Anything else fails, so that no key can hide from
/// [`check_needed_job`] or [`check_preamble`]: a tab, a second space after the dash, a quoted or
/// escaped key, an explicit key, a merge key or an alias.
fn plain_entry<'line>(place: &str, line: &'line str) -> Entry<'line> {
    let text = line.trim_start_matches(' ');
    let item = text.strip_prefix("- ").unwrap_or(text);
    let plain = format!("{place} is plain block YAML");
    let (key, rest) =
        item.split_once(':').unwrap_or_else(|| panic!("{plain}, `[- ]<key>: <value>`: {line}"));
    let key_byte = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-';
    let is_plain_key = !key.is_empty() && key.bytes().all(key_byte);
    assert!(is_plain_key, "{plain}, keys of letters, digits, `_` and `-`: {line}");
    let value = rest.strip_prefix(' ').unwrap_or(rest);
    assert!(rest.is_empty() || rest.starts_with(' '), "{plain}, a space after the colon: {line}");
    assert!(!value.starts_with([' ', '\t']), "{plain}, one space after the colon: {line}");
    let opens = value.starts_with(['{', '[', '!', '&', '*', '"', '\'']);
    assert!(!opens, "{plain}, no quote, flow collection, tag, anchor or alias: {line}");
    let column = line.len() - item.len();
    Entry { key, value, column }
}

/// The column of a job-level key, such as `steps:` or `if:`: four spaces deep, below the job's
/// header at two.
const JOB_KEY_COLUMN: usize = 4;

/// The only keys that a job `gate` needs may have, the ones `ci.yml`'s needed jobs use. A
/// job-level `env:` (`JUST_DRY_RUN: true` makes `just` print a recipe and exit 0 without
/// running it), `defaults:` (`run: shell:` replaces every step's shell), `container:` or any
/// other key fails, as each could keep the recipes from running while the job passes.
const JOB_KEYS: [&str; 5] = ["name", "runs-on", "timeout-minutes", "permissions", "steps"];

/// The only top-level keys that the workflow may have before `jobs:`, the ones `ci.yml` uses.
/// A top-level `defaults:` fails, as it would in a job ([`JOB_KEYS`]).
const PREAMBLE_KEYS: [&str; 5] = ["name", "on", "permissions", "concurrency", "env"];

/// The only variables that the workflow's top-level `env:` may set, the ones `ci.yml` sets. Any
/// other, such as `JUST_DRY_RUN`, fails, as it would in a job ([`JOB_KEYS`]).
const WORKFLOW_ENV: [&str; 1] = ["CARGO_TERM_COLOR"];

/// The column of a variable under the workflow's top-level `env:`: two spaces deep, below
/// `env:` at the margin.
const ENV_KEY_COLUMN: usize = 2;

/// Checks `preamble`, the workflow's text before `jobs:`: each line at the margin is a
/// [`plain_entry`] whose key is one of [`PREAMBLE_KEYS`], each once; an indented line follows
/// one; and `env:` is a block mapping whose lines are entries [`ENV_KEY_COLUMN`] spaces deep
/// that each set one of [`WORKFLOW_ENV`], once. The lines below the other keys are not read:
/// they can make a job fail or be cancelled, as `concurrency:` and `permissions:` can, but none
/// of them can let `gate` pass while a needed job's recipes do not run, as `gate` fails unless
/// each needed job's result is `success`.
fn check_preamble(preamble: &str) {
    let place = "the workflow's preamble";
    let mut keys: Vec<&str> = Vec::new();
    let mut variables: Vec<&str> = Vec::new();
    for line in preamble.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if line.starts_with(' ') {
            let parent = keys.last().unwrap_or_else(|| panic!("a top-level key above: {line}"));
            if *parent == "env" {
                let entry = plain_entry(place, line);
                assert_eq!(
                    entry.column, ENV_KEY_COLUMN,
                    "the workflow's `env:` sets only WORKFLOW_ENV of \
                     xtask/tests/ci_gate_recipes.rs, two spaces deep: {line}"
                );
                assert!(
                    WORKFLOW_ENV.contains(&entry.key),
                    "the workflow's `env:` sets only WORKFLOW_ENV of \
                     xtask/tests/ci_gate_recipes.rs, two spaces deep: {line}"
                );
                assert!(
                    !variables.contains(&entry.key),
                    "the workflow's `env:` sets each variable once: {line}"
                );
                variables.push(entry.key);
            }
            continue;
        }
        let entry = plain_entry(place, line);
        assert!(
            PREAMBLE_KEYS.contains(&entry.key),
            "the workflow's top-level keys are only PREAMBLE_KEYS of \
             xtask/tests/ci_gate_recipes.rs, no `defaults:`: {line}"
        );
        assert!(!keys.contains(&entry.key), "the workflow has each top-level key once: {line}");
        let is_block = entry.key != "env" || entry.value.is_empty();
        assert!(is_block, "the workflow's `env:` is a block mapping: {line}");
        keys.push(entry.key);
    }
}

/// The path of the gate that job `key`'s `if:` line `line`, read as `entry`, puts it on. The
/// line is a job-level key whose value is exactly [`CARGO_PATH_IF`] or [`BAZEL_PATH_IF`];
/// anything else fails, as an `if:` could skip the job's recipes while `gate` passes.
fn job_path(key: &str, entry: &Entry, line: &str) -> Path {
    assert_eq!(entry.key, "if", "job `{key}`: an `if:` line: {line}");
    assert_eq!(
        entry.column, JOB_KEY_COLUMN,
        "job `{key}`, which `gate` needs, has an `if:` only at the job level: {line}"
    );
    match entry.value {
        CARGO_PATH_IF => Path::Cargo,
        BAZEL_PATH_IF => Path::Bazel,
        _ => panic!(
            "job `{key}`, which `gate` needs, runs whatever happens, or has exactly the `if:` \
             CARGO_PATH_IF or BAZEL_PATH_IF of xtask/tests/ci_gate_recipes.rs: {line}"
        ),
    }
}

/// A step of a job that `gate` needs, as [`check_needed_job`] reads it.
struct Step {
    /// The keys of its lines outside a script, in order.
    keys: Vec<String>,
    /// Whether one of its lines is `run: just ...`.
    runs_just: bool,
}

/// Checks that job `job`, which `gate` needs, runs its recipes whenever its path of the gate
/// runs, and returns that path: no line of it names `continue-on-error`, each line outside a
/// script is a [`plain_entry`], its first line is four spaces deep, so that the job-level keys
/// are the entries at that column, each job-level key is one of [`JOB_KEYS`] or `if` and appears
/// once, its `if:`, if any, is exactly [`CARGO_PATH_IF`] or [`BAZEL_PATH_IF`] ([`job_path`]), and
/// a step that runs `just` has exactly the keys `name:` and `run:`, so no `if:`, `shell:` or
/// `env:` can skip or replace its recipes. A script is the lines below a key whose value starts
/// with `|` or `>`, indented deeper than that key. A step starts at a line `      - `, six spaces
/// deep, and holds the lines below it that are indented deeper; a `run: just` line outside a
/// step, or an `if:` line deeper than the job level outside one, fails.
fn check_needed_job(job: &Job) -> Path {
    let key = &job.key;
    let place = format!("job `{key}`");
    let first_line = job.body.lines().next();
    let first = first_line.unwrap_or_else(|| panic!("job `{key}` has keys under its header"));
    let first_indent = first.len() - first.trim_start_matches(' ').len();
    assert_eq!(first_indent, JOB_KEY_COLUMN, "job `{key}`'s keys are four spaces deep: {first}");
    let mut steps: Vec<Step> = Vec::new();
    let mut job_keys: Vec<&str> = Vec::new();
    let mut in_step = false;
    let mut path = Path::Always;
    // The column of the key whose script the lines below it, indented deeper, belong to.
    let mut script: Option<usize> = None;
    for line in job.body.lines() {
        assert!(
            !line.contains("continue-on-error"),
            "job `{key}` fails when a step fails: no `continue-on-error:`: {line}"
        );
        let indent = line.len() - line.trim_start_matches(' ').len();
        if script.is_some_and(|column| indent > column) {
            continue;
        }
        let entry = plain_entry(&place, line);
        script = entry.value.starts_with(['|', '>']).then_some(entry.column);
        let starts_step = line.starts_with("      - ");
        if starts_step {
            steps.push(Step { keys: Vec::new(), runs_just: false });
        }
        in_step = starts_step || (in_step && line.starts_with("        "));
        let runs_just = entry.key == "run" && entry.value.starts_with("just ");
        if in_step {
            let step = steps.last_mut().expect("a line `      - ` started the step");
            step.keys.push(entry.key.to_owned());
            step.runs_just |= runs_just;
            continue;
        }
        if entry.key == "if" {
            assert_eq!(path, Path::Always, "job `{key}` has at most one `if:`: {line}");
            path = job_path(key, &entry, line);
            continue;
        }
        assert!(!runs_just, "job `{key}` runs `just` only in a step: {line}");
        if entry.column == JOB_KEY_COLUMN {
            assert!(
                JOB_KEYS.contains(&entry.key),
                "job `{key}`, which `gate` needs, has only the keys JOB_KEYS of \
                 xtask/tests/ci_gate_recipes.rs, no `env:` or `defaults:`: {line}"
            );
            assert!(!job_keys.contains(&entry.key), "job `{key}` has each key once: {line}");
            job_keys.push(entry.key);
        }
    }
    for step in steps.iter().filter(|step| step.runs_just) {
        let mut step_keys = step.keys.clone();
        step_keys.sort();
        assert_eq!(
            step_keys,
            ["name", "run"],
            "job `{key}`: a step that runs `just` has only `name:` and `run:`, each once"
        );
    }
    path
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

/// Checks that `gate` has the shape [`GATE_SHAPE`], reads the result of each job in `needs`
/// once, into a variable `<NAME>: ${{ needs.<job>.result }}`, and names each such variable
/// once in its loop's list of parts, and nothing else there, and returns each part's label and
/// job. A part left out of the loop would let `gate` pass while that part fails.
fn check_gate(gate: &Job, needs: &[String]) -> Vec<(String, String)> {
    let gate_read = read_gate(gate);
    assert_eq!(
        gate_read.shape, GATE_SHAPE,
        "`gate` in .github/workflows/ci.yml has the shape GATE_SHAPE of \
         xtask/tests/ci_gate_recipes.rs: it runs whatever its parts concluded and fails \
         unless one path ran and each of its parts' result is `success`; change both together"
    );
    let parts = loop_parts(&gate_read.parts);
    let variables: Vec<String> = parts.iter().map(|(_, name)| name.clone()).collect();
    for (name, job) in &gate_read.results {
        let uses = variables.iter().filter(|variable| *variable == name).count();
        assert_eq!(uses, 1, "the loop of `gate` names `${{{name}}}`, the result of `{job}`, once");
    }
    let mut names: Vec<String> = gate_read.results.iter().map(|(name, _)| name.clone()).collect();
    names.sort();
    let mut distinct = names.clone();
    distinct.dedup();
    assert_eq!(distinct, names, "each result of `gate` has a variable of its own");
    let mut listed = variables;
    listed.sort();
    assert_eq!(listed, names, "the loop of `gate` names only results");
    let mut jobs: Vec<String> = gate_read.results.iter().map(|(_, job)| job.clone()).collect();
    jobs.sort();
    let mut expected = needs.to_vec();
    expected.sort();
    assert_eq!(jobs, expected, "`gate` reads the result of each job it needs, once");
    let job_of = |name: &str| {
        let found = gate_read.results.iter().find(|(variable, _)| variable == name);
        found.map(|(_, job)| job.clone()).expect("each listed variable is a result")
    };
    parts.into_iter().map(|(label, name)| (label, job_of(&name))).collect()
}

/// The command of the Bazel path's job, the last line of [`BAZEL_STEP`]'s script.
const BAZEL_COMMAND: &str = "bazel/check-full.sh --config=ci";

/// The step of the Bazel path's job that runs it, to the letter, comments left out: its name,
/// and a script that runs [`BAZEL_COMMAND`] under `env -i` with the cache builder's environment
/// (ADR-20261204-1907, point 6) and does nothing else. So no `exit 0`, `if` wrapper, skip,
/// `if:`, `shell:` or `continue-on-error:` can keep the command from running while the job
/// passes, and the environment that the job passes to Bazel cannot drift.
const BAZEL_STEP: &str = concat!(
    "      - name: bazel/check-full.sh --config=ci\n",
    "        run: |\n",
    "          env -i \\\n",
    "            PATH=/home/runner/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:",
    "/sbin:/bin \\\n",
    "            HOME=\"${HOME}\" LANG=C.UTF-8 \\\n",
    "            NAMI_BAZEL_CACHE=\"${NAMI_BAZEL_CACHE:-}\" ",
    "NAMI_BAZEL_JOBS=\"${NAMI_BAZEL_JOBS:-}\" \\\n",
    "            ${CARGO_TARGET_DIR:+CARGO_TARGET_DIR=\"${CARGO_TARGET_DIR}\"} \\\n",
    "            bazel/check-full.sh --config=ci\n",
);

/// The lines of the step in `body`, a job's lines, that starts with [`BAZEL_STEP`]'s first
/// line: that line and those below it that are indented deeper, each with its `\n`. Fails
/// unless exactly one step starts so.
fn bazel_step(key: &str, body: &str) -> String {
    let head = BAZEL_STEP.lines().next().expect("BAZEL_STEP has a first line");
    let starts = body.lines().filter(|line| *line == head).count();
    assert_eq!(starts, 1, "job `{key}`, the Bazel path, has one step `{head}`");
    let mut step = String::new();
    let mut in_step = false;
    for line in body.lines() {
        let indent = line.len() - line.trim_start_matches(' ').len();
        in_step = line == head || (in_step && indent > JOB_KEY_COLUMN + 2);
        if in_step {
            step.push_str(line);
            step.push('\n');
        }
    }
    step
}

/// Checks the two paths of the gate (ADR-20261204-1907), from `gate`'s parts as label and job
/// ([`check_gate`]) and each job's path ([`check_needed_job`]): exactly one part is labelled
/// [`BAZEL_LABEL`], its job is on the Bazel path, has the step [`BAZEL_STEP`] to the letter and
/// runs no `just`, and every other part's job is on the cargo path. As [`CARGO_PATH_IF`] and
/// [`BAZEL_PATH_IF`] are each other's negation on every event but a push, exactly one path
/// runs there, and [`GATE_SHAPE`] fails unless it passed; on a push while `NAMI_BAZEL_RUNNER`
/// is set neither runs, and [`GATE_IF`] skips `gate`. A gate with no Bazel part fails too: with
/// all the cargo jobs skipped, it would pass.
fn check_paths(parts: &[(String, String)], all: &[Job], paths: &[(String, Path)]) {
    let path_of = |job: &str| {
        let found = paths.iter().find(|(key, _)| key == job);
        found.map_or_else(|| panic!("`gate` needs job `{job}`"), |(_, path)| *path)
    };
    let bazel: Vec<&String> =
        parts.iter().filter(|(label, _)| label == BAZEL_LABEL).map(|(_, job)| job).collect();
    let [bazel_job] = bazel.as_slice() else {
        panic!("`gate` has one part `{BAZEL_LABEL}`, the Bazel path: {bazel:?}")
    };
    assert_eq!(path_of(bazel_job), Path::Bazel, "job `{bazel_job}` has `if:` BAZEL_PATH_IF");
    let body = &all.iter().find(|job| &job.key == *bazel_job).expect("a needed job").body;
    assert!(run_recipes(body).is_empty(), "job `{bazel_job}`, the Bazel path, runs no `just`");
    assert_eq!(
        bazel_step(bazel_job, body),
        BAZEL_STEP,
        "job `{bazel_job}`, the Bazel path, has the step BAZEL_STEP of \
         xtask/tests/ci_gate_recipes.rs to the letter: it runs `{BAZEL_COMMAND}` and nothing \
         else; change both together"
    );
    let cargo = parts.iter().filter(|(label, _)| label != BAZEL_LABEL);
    assert!(cargo.clone().count() > 0, "`gate` has parts on the cargo path");
    for (label, job) in cargo {
        assert_eq!(path_of(job), Path::Cargo, "`{label}`, job `{job}`, has `if:` CARGO_PATH_IF");
    }
}

/// The recipes that the jobs `gate` needs run on their `run: just ...` lines, sorted, after
/// checking the preamble ([`check_preamble`]), `gate` ([`check_gate`]), each job it needs
/// ([`check_needed_job`]) and its two paths ([`check_paths`]). Any other job that runs a recipe
/// fails: `gate` would pass without it. A workflow with any `\r`, U+0085, U+2028 or U+2029 fails
/// first. A lone `\r` breaks a line in YAML, and the other three do in YAML 1.1, but none of them
/// does in [`str::lines`], so a parser could find a key that this reader does not see. A `\r\n`
/// would be safe, but it is rejected too, for simplicity: the repository's workflows are committed
/// with `\n`. So a checkout that turns them into `\r\n` fails this test, a known limit: the
/// workflows are committed with `\n`, and agent sessions run only on Linux (ADR-0032, point 6).
fn workflow_recipes(workflow: &str) -> Vec<String> {
    let breaks = ['\r', '\u{85}', '\u{2028}', '\u{2029}'];
    assert!(
        !workflow.contains(breaks),
        "the workflow breaks lines only with \\n: a lone \\r breaks a line in YAML, and U+0085, \
         U+2028 or U+2029 in YAML 1.1, where this reader would not; \\r\\n is rejected too, for \
         simplicity, as the workflows are committed with \\n"
    );
    let (preamble, all) = jobs(workflow);
    assert!(run_recipes(&preamble).is_empty(), "recipes run only in jobs");
    check_preamble(&preamble);
    let gate = all.iter().find(|job| job.key == "gate").expect("a job `gate`");
    let needs = gate_needs(gate);
    assert!(
        needs.iter().all(|key| all.iter().any(|job| &job.key == key)),
        "`gate` needs only jobs of the workflow: {needs:?}"
    );
    let parts = check_gate(gate, &needs);
    let mut recipes: Vec<String> = Vec::new();
    let mut paths: Vec<(String, Path)> = Vec::new();
    for job in &all {
        let run = run_recipes(&job.body);
        let needed = needs.contains(&job.key);
        assert!(
            run.is_empty() || needed,
            "job `{}` runs recipes, but `gate` does not need it",
            job.key
        );
        if needed {
            paths.push((job.key.clone(), check_needed_job(job)));
        }
        recipes.extend(run);
    }
    check_paths(&parts, &all, &paths);
    recipes.sort();
    recipes
}

// Goal: the jobs of `ci.yml`'s cargo path run every recipe of `just check-full`, each once,
// and nothing else, the Bazel path's job runs `bazel/check-full.sh`, exactly one path runs,
// and `gate` fails when any job of it fails (ADR-20261204-1907). Method: expand `check-full`
// through the recipes that only group others, read the recipes on the `run: just` lines of
// `gate`'s needed jobs, and compare the two sorted lists. A recipe that `check-full` gains, or
// a job loses, makes them differ; so does a recipe run twice. A recipe run by a job that
// `gate` does not need, a needed job that `gate`'s loop leaves out, a `gate` of any other
// shape than GATE_SHAPE, an `if:` other than the two paths' or a `continue-on-error:` that
// could skip a needed job's recipes or hide their failure, a Bazel path that runs `just` or
// not `bazel/check-full.sh`, and a top-level or needed job's key or `env:` variable that the
// test does not list fail the reader.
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

/// The part of `bazel/check-full.sh` that covers each recipe of `just check-full`, sorted by
/// recipe: `check` (`--config=check`) runs the formatting, tidy, clippy, rustdoc, deny and the
/// tests, `dylint` the dylint lints, `test-checked` the tests of `crates/` and `apps/` in the
/// `release-checked` profile, and `test-release` the same tests in the `release` profile.
const BAZEL_PARTS: [(&str, &str); 9] = [
    ("clippy", "check"),
    ("deny", "check"),
    ("doc", "check"),
    ("dylint", "dylint"),
    ("fmt-check", "check"),
    ("test", "check"),
    ("test-checked", "test-checked"),
    ("test-release", "test-release"),
    ("tidy", "check"),
];

/// The parts of `bazel/check-full.sh`, sorted: the first word of each line that starts with
/// `run `, the script's calls of its function `run <part> <name> <bazel arguments>`.
fn script_parts(script: &str) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    for rest in script.lines().filter_map(|line| line.strip_prefix("run ")) {
        let part = rest.split_whitespace().next().unwrap_or_else(|| panic!("a part: {rest}"));
        assert!(is_recipe_name(part), "a plain part name: {rest}");
        parts.push(part.to_owned());
    }
    assert!(!parts.is_empty(), "bazel/check-full.sh runs parts");
    parts.sort();
    parts
}

// Goal: the Bazel path covers every recipe of `just check-full`: each recipe has a part in
// BAZEL_PARTS, and bazel/check-full.sh runs each part that the table names, once, and no
// other. A recipe that `check-full` gains fails until the table names the part that covers
// it; a part that the script loses, gains or runs twice fails too. Method: compare the
// recipes of BAZEL_PARTS with `check-full`'s leaf recipes, and its parts with the script's.
#[test]
fn bazel_check_full_covers_every_check_full_recipe() {
    let expected = leaf_recipes(&recipes(&read("justfile")), "check-full");
    let mapped: Vec<String> = BAZEL_PARTS.iter().map(|(recipe, _)| (*recipe).to_owned()).collect();
    assert_eq!(
        mapped, expected,
        "BAZEL_PARTS names a part of bazel/check-full.sh for every recipe of `just check-full`: \
         run a new recipe in a part (its --config in .bazelrc) and add the pair"
    );
    let mut named: Vec<String> = BAZEL_PARTS.iter().map(|(_, part)| (*part).to_owned()).collect();
    named.sort();
    named.dedup();
    let parts = script_parts(&read("bazel/check-full.sh"));
    assert_eq!(parts, named, "bazel/check-full.sh runs each part of BAZEL_PARTS once");
}

// Goal: both release parts of the gate test all of `crates/` and `apps/`, on both of its paths
// (ADR-20261222-1807). The recipes leave out the packages `agent-token`, `task-model` and
// `xtask`, and no other. The Bazel parts leave out every target outside the two directories:
// the tools' tests, tidy, the format check, cargo deny and the bare-metal build, which the part
// `check` runs in the dev profile. Method: read the two `run` lines of bazel/check-full.sh and
// the bodies of the two recipes to the letter, so that a directory dropped, or a package
// excluded, in one of them fails.
#[test]
fn the_release_parts_test_the_crates_and_the_apps() {
    let script = read("bazel/check-full.sh");
    let justfile = read("justfile");
    for (part, profile) in [("test-checked", "release-checked"), ("test-release", "release")] {
        let line = format!(
            "\nrun {part} \"{part}\" test //crates/... //apps/... --config={profile} \"$@\"\n"
        );
        assert!(script.contains(&line), "bazel/check-full.sh has the line {line}");
        let recipe = format!(
            "\n{part}:\n    cargo nextest run --workspace --exclude agent-token --exclude \
             task-model --exclude xtask \\\n      --locked --no-tests=pass --cargo-profile \
             {profile}\n\n"
        );
        assert!(justfile.contains(&recipe), "the justfile has the recipe {recipe}");
    }
}

/// The message of the panic that `run` raises; fails if it returns instead.
fn panic_message<T>(run: impl FnOnce() -> T + UnwindSafe) -> String {
    let payload = catch_unwind(run).err().expect("the reader panics");
    let owned = payload.downcast_ref::<String>().cloned();
    let message = owned.or_else(|| payload.downcast_ref::<&str>().map(|text| (*text).to_owned()));
    message.expect("the panic carries a text message")
}

/// A workflow whose job `gate`, in the shape [`GATE_SHAPE`], needs job `a`, the cargo path,
/// and job `z`, the Bazel path: `a`'s lines are `job_a` and then its `if:` [`CARGO_PATH_IF`],
/// with `extra` after them.
fn workflow_with(job_a: &str, extra: &str) -> String {
    let gate = GATE_SHAPE
        .replace("[<jobs>]", "[a, z]")
        .replace(
            "<NAME>: ${{ needs.<job>.result }}",
            "A: ${{ needs.a.result }}\n          Z: ${{ needs.z.result }}",
        )
        .replace("<parts>", "\"part a=${A}\" \"gate (bazel)=${Z}\"");
    format!(
        "name: ci\njobs:\n  a:\n{job_a}    if: {CARGO_PATH_IF}\n{extra}  z:\n    \
         if: {BAZEL_PATH_IF}\n    steps:\n      - name: note\n        run: true\n{BAZEL_STEP}  \
         gate:\n{gate}"
    )
}

/// The message of the panic that [`workflow_recipes`] raises on `workflow`.
fn workflow_panic(workflow: String) -> String {
    panic_message(move || workflow_recipes(&workflow))
}

/// A step of job `a` that runs `just a`.
const STEP: &str = "    steps:\n      - name: just a\n        run: just a\n";

// Goal: the readers fail closed, each for the reason it names. Method: a recipe run from a
// script, with an argument or with a comment, a job that runs a recipe outside `gate`'s
// needs, a needed job that `gate`'s loop or variables leave out, a misindented header, a
// recipe run before `jobs:`, a missing `gate`, a `needs:` entry that names no job, and a
// `needs:` line that is not one line `needs: [<jobs>]` fail the workflow reader; a header
// without a colon and a recipe with both dependencies and a body fail the justfile reader. A
// well-formed workflow and justfile read as expected.
#[test]
fn unexpected_shapes_fail() {
    let workflow = |job_a: &str, extra: &str| workflow_panic(workflow_with(job_a, extra));
    let only_line = "`just` runs only on a line of its own";
    let script = "    steps:\n      - name: x\n        run: |\n          just test\n";
    assert!(workflow(script, "").contains(only_line), "a script");
    let plain = "plain recipe names only";
    let argument = STEP.replace("run: just a", "run: just test --flag");
    assert!(workflow(&argument, "").contains(plain), "an argument");
    let comment = STEP.replace("run: just a", "run: just test # why");
    assert!(workflow(&comment, "").contains(plain), "a comment");
    let outside =
        workflow(STEP, &STEP.replace("just a", "just b").replace("    steps", "  b:\n    steps"));
    assert!(outside.contains("job `b` runs recipes, but `gate` does not need it"), "{outside}");
    let unread = workflow_panic(workflow_with(STEP, "").replace("${A}", "${B}"));
    assert!(unread.contains("the loop of `gate` names `${A}`"), "{unread}");
    let two_needs =
        workflow_with(STEP, "").replace("[a, z]", "[a, z, b]") + "  b:\n    steps: []\n";
    let unneeded = workflow_panic(two_needs);
    assert!(unneeded.contains("reads the result of each job it needs"), "{unneeded}");
    let header = workflow_panic("name: ci\njobs:\n   a:\n".to_owned());
    assert!(header.contains("a job's header"), "{header}");
    let preamble = workflow_panic(format!("env:\n  run: just a\n{}", workflow_with(STEP, "")));
    assert!(preamble.contains("recipes run only in jobs"), "{preamble}");
    let no_gate = workflow_panic(format!("name: ci\njobs:\n  a:\n{STEP}"));
    assert!(no_gate.contains("a job `gate`"), "{no_gate}");
    let unknown = workflow_panic(workflow_with(STEP, "").replace("[a, z]", "[a, z, b]"));
    assert!(unknown.contains("`gate` needs only jobs of the workflow"), "{unknown}");
    let bare = workflow_panic(workflow_with(STEP, "").replace("needs: [a, z]", "needs: a, z"));
    assert!(bare.contains("`needs: [<jobs>]`"), "{bare}");
    let needs_twice = "    needs: [a, z]\n    needs: [a, z]\n";
    let twice = workflow_panic(workflow_with(STEP, "").replace("    needs: [a, z]\n", needs_twice));
    assert!(twice.contains("`gate` has one `needs:` line"), "{twice}");
    let good_job = "    steps:\n      - name: just a\n    # just c\n        run: just a b\n      \
                    - name: check\n        if: always()\n        run: true\n";
    assert_eq!(workflow_recipes(&workflow_with(good_job, "")), ["a", "b"], "a good workflow");
    let justfile =
        |text: &'static str| panic_message(move || leaf_recipes(&recipes(text), "check-full"));
    assert!(justfile("check-full a\n").contains("a header"), "a header without a colon");
    let mixed = justfile("check-full: a\na: b\n    x\nb:\n    y\n");
    assert!(mixed.contains("either dependencies or a body"), "{mixed}");
    let good = recipes("check-full: a b\na: c\nb:\n    y\nc:\n    z\n");
    assert_eq!(leaf_recipes(&good, "check-full"), ["b", "c"], "a well-formed justfile");
}

// Goal: an edit that lets one path of the gate run unchecked, or both or neither run, fails
// the reader (ADR-20261204-1907). Method: give the cargo job an `if:` that drops a clause of
// CARGO_PATH_IF, or none, or BAZEL_PATH_IF; give the Bazel job CARGO_PATH_IF; relabel the
// Bazel part; in the Bazel step, run `true` in place of `bazel/check-full.sh`, add an `exit 0`
// before or after it, wrap it in an `if`, or give the step an `if:` or a `shell:`; drop the
// step or write it twice; add a step that runs `just` to the Bazel job; or put an `if:`
// deeper than the job level. Each fails for the reason it names.
#[test]
fn edits_to_the_two_paths_fail() {
    let fails = |workflow: String, reason: &str| {
        let message = workflow_panic(workflow);
        assert!(message.contains(reason), "expected `{reason}`: {message}");
    };
    let good = || workflow_with(STEP, "");
    let cargo_if = format!("    if: {CARGO_PATH_IF}\n");
    let bazel_if = format!("    if: {BAZEL_PATH_IF}\n");
    let no_fork_clause =
        CARGO_PATH_IF.replace(" || github.event.pull_request.head.repo.fork == true", "");
    fails(good().replace(CARGO_PATH_IF, &no_fork_clause), "runs whatever happens");
    fails(good().replace(&cargo_if, ""), "has `if:` CARGO_PATH_IF");
    fails(good().replace(&cargo_if, &bazel_if), "has `if:` CARGO_PATH_IF");
    fails(good().replace(&bazel_if, &cargo_if), "has `if:` BAZEL_PATH_IF");
    fails(good().replace("\"gate (bazel)=", "\"gate (other)="), "one part `gate (bazel)`");
    let step = "has the step BAZEL_STEP";
    let command = format!("            {BAZEL_COMMAND}\n");
    fails(good().replace(&command, "            true\n"), step);
    let script = "        run: |\n";
    fails(good().replacen(script, "        run: |\n          exit 0\n", 1), step);
    let wrapped = good()
        .replacen(script, "        run: |\n          if [[ -e /run/nami-cache-status ]]; then\n", 1)
        .replace(&command, &format!("{command}          fi\n"));
    fails(wrapped, step);
    fails(good().replacen(script, "        if: false\n        run: |\n", 1), step);
    fails(good().replace(&command, &format!("{command}        shell: sh\n")), step);
    fails(good().replace(&command, &format!("{command}          exit 0\n")), step);
    fails(good().replace(BAZEL_STEP, ""), "one step `      - name: bazel/");
    let twice = good().replace(BAZEL_STEP, &format!("{BAZEL_STEP}{BAZEL_STEP}"));
    fails(twice, "one step `      - name: bazel/");
    let just_step = "      - name: again\n        run: just a\n";
    fails(good().replace(&command, &format!("{command}{just_step}")), "runs no `just`");
    let deep_if = format!("{STEP}    permissions:\n      if: {CARGO_PATH_IF}\n");
    fails(workflow_with(&deep_if, ""), "only at the job level");
}

// Goal: an edit that lets `gate` pass while a part fails fails the reader. Method: drop `gate`'s
// `if:` (GATE_IF), replace it with `always()` or with a condition that skips every push, change its
// test of either path or its `exit 1`, add a `continue-on-error:` to it, default a result to
// `success`, or smuggle a command, an unquoted part, an odd label, a lowercase or extra variable
// into its loop's list or leave that list unterminated; give a needed job an `if: false` or a
// `continue-on-error:`, give its step that runs `just` an `if:`, a `shell:`, an `env:`, a second
// `run:` or a `continue-on-error:`, run `just` outside a step, give two results one variable, or
// add a second job of the same key. Each fails for the reason it names.
#[test]
fn edits_that_disable_gate_fail() {
    let fails = |workflow: String, reason: &str| {
        let message = workflow_panic(workflow);
        assert!(message.contains(reason), "expected `{reason}`: {message}");
    };
    let good = || workflow_with(STEP, "");
    let shape = "has the shape GATE_SHAPE";
    fails(good().replace(GATE_IF, ""), shape);
    fails(good().replace(GATE_IF, "    if: always()\n"), shape);
    let every_push = GATE_IF.replace("vars.NAMI_BAZEL_RUNNER == '' || ", "");
    fails(good().replace(GATE_IF, &every_push), shape);
    fails(good().replace("every success \"${cargo", "every failure \"${cargo"), shape);
    fails(good().replace("every skipped \"${bazel", "true || every \"${bazel"), shape);
    fails(good().replace("every success \"${bazel", "every failure \"${bazel"), shape);
    fails(good().replace("elif every skipped \"${cargo", "elif true || every \"${cargo"), shape);
    fails(good().replace("            exit 1\n", "            exit 0\n"), shape);
    let quiet = format!("{GATE_IF}    continue-on-error: true\n");
    fails(good().replace(GATE_IF, &quiet), shape);
    fails(
        good().replace("${Z}\"; do", "${Z}\"; do exit 0; done; for x in \"y\"; do"),
        "a part `\"<label>=${<NAME>}\"`: ",
    );
    fails(good().replace("${Z}\"; do", "${Z}\" \\"), "ends ` \\` or `; do`");
    let part = "\"part a=${A}\"";
    fails(good().replace(part, "part=${A}"), "`\"<label>=${<NAME>}\" ...`");
    fails(good().replace(part, "\"part `a`=${A}\""), "a plain label");
    fails(good().replace(part, "\"part a=${a}\""), "an uppercase variable name");
    fails(good().replace(part, "\"part a=${A}\" \"part b=${B}\""), "names only results");
    let default = good().replace("needs.a.result }}", "needs.a.result || 'success' }}");
    fails(default, "needs.<job>.result }}`");
    let job_if = "runs whatever happens";
    fails(workflow_with(&format!("    if: false\n{STEP}"), ""), job_if);
    let only_name_run = "has only `name:` and `run:`";
    let step_if = STEP.replace("        run:", "        if: false\n        run:");
    fails(workflow_with(&step_if, ""), only_name_run);
    let shell = format!("{STEP}        shell: true {{0}}\n");
    fails(workflow_with(&shell, ""), only_name_run);
    let dry_run = format!("{STEP}        env:\n          JUST_DRY_RUN: true\n");
    fails(workflow_with(&dry_run, ""), only_name_run);
    let job_quiet = format!("    continue-on-error: true\n{STEP}");
    fails(workflow_with(&job_quiet, ""), "no `continue-on-error:`");
    let step_quiet = format!("{STEP}        continue-on-error: true\n");
    fails(workflow_with(&step_quiet, ""), "no `continue-on-error:`");
    fails(workflow_with("    run: just a\n", ""), "only in a step");
    fails(workflow_with(&format!("{STEP}        run: true\n"), ""), "each once");
    let flow_quiet = format!("{STEP}      - {{ name: x, continue-on-error: true, run: true }}\n");
    fails(workflow_with(&flow_quiet, ""), "no `continue-on-error:`");
    let one_variable = good()
        .replace("[a, z]", "[a, z, b]")
        .replace("needs.a.result }}\n", "needs.a.result }}\n          A: ${{ needs.b.result }}\n")
        .replace(part, "\"part a=${A}\" \"part b=${B}\"")
        + "  b:\n    steps: []\n";
    fails(one_variable, "a variable of its own");
    fails(good() + "  a:\n    steps: []\n", "each job key once");
}

// Goal: no key or `run:` of a needed job hides from the check, however the YAML spells it.
// Method: a quoted key, a quoted `run:` value that decodes to `just b`, a flow mapping, an
// explicit key, an alias as a step or as a value, a merge key, an escaped double-quoted key, a
// tag, a second space or a tab after a step's dash (one of them bringing in another job's
// step that has `continue-on-error:`), a job-level key written twice, two spaces after a
// colon, a lone carriage return that YAML reads as a line break, in a step's line or in a
// script's, U+0085, U+2028 and U+2029, which YAML 1.1 reads as line breaks, and `\r\n` line
// ends, rejected for simplicity, each fail. A needed job with a script, a step's `env:` and a
// `with:` reads, and its script's lines may start with any text.
#[test]
fn needed_jobs_are_plain_yaml() {
    let fails = |job_a: &str, extra: &str, reason: &str| {
        let message = workflow_panic(workflow_with(job_a, extra));
        assert!(message.contains(reason), "expected `{reason}`: {message}");
    };
    let plain = "is plain block YAML";
    fails(&format!("    'if': false\n{STEP}"), "", plain);
    fails(&format!("{STEP}      - name: x\n        run: \"\\x6Aust b\"\n"), "", "no quote");
    fails(&format!("{STEP}      - {{ name: x, run: true }}\n"), "", plain);
    fails(&format!("{STEP}      - name: x\n        ? if\n"), "", plain);
    fails(&format!("{STEP}      - *quiet\n"), "", plain);
    fails(&format!("    <<: *quiet\n{STEP}"), "", plain);
    fails(
        &format!("{STEP}    env: *quiet\n"),
        "",
        "no quote, flow collection, tag, anchor or alias",
    );
    let escaped = "\"continue\\x2don\\x2derror\": true\n";
    fails(&format!("{STEP}      - name: x\n        {escaped}"), "", plain);
    fails(&format!("    {escaped}{STEP}"), "", plain);
    fails(&format!("    !!str if: false\n{STEP}"), "", plain);
    fails(&format!("{STEP}      -   !!str if: false\n"), "", plain);
    let quiet = "  b:\n    steps:\n      - &quiet\n        name: x\n        \
                 continue-on-error: true\n        run: cargo test\n";
    fails(&format!("{STEP}      -   *quiet\n"), quiet, plain);
    fails(&format!("{STEP}      -\t*quiet\n"), quiet, plain);
    fails(&format!("{STEP}      -\tname: x\n        run: true\n"), "", plain);
    let second_steps = format!("{STEP}    steps:\n      - name: x\n        run: echo\n");
    fails(&second_steps, "", "job `a` has each key once");
    let two_spaces = format!("{STEP}      - name: x\n        run:  true\n");
    fails(&two_spaces, "", "one space after the colon");
    let line_break = "breaks lines only with";
    fails(
        &STEP.replace("just a\n        run", "just a\r        if: false\n        run"),
        "",
        line_break,
    );
    fails(
        &format!("{STEP}      - name: x\n        run: |\n          true\r        if: false\n"),
        "",
        line_break,
    );
    for unicode_break in ['\u{85}', '\u{2028}', '\u{2029}'] {
        let hidden = format!("just a{unicode_break}        if: false\n        run");
        fails(&STEP.replace("just a\n        run", &hidden), "", line_break);
    }
    let good_job = format!(
        "{STEP}      - uses: ./setup\n        with:\n          cache: x\n      \
         - name: check\n        env:\n          X: a*\n        run: |\n          \
         [[ -n x ]] && echo *\n          - {{ ? & ! }}\n"
    );
    assert_eq!(workflow_recipes(&workflow_with(&good_job, "")), ["a"], "a plain needed job");
    let crlf_message = workflow_panic(workflow_with(&good_job, "").replace('\n', "\r\n"));
    assert!(crlf_message.contains(line_break), "`\\r\\n` line ends: {crlf_message}");
}

/// An abridged copy of `ci.yml`'s preamble, before the `name: ci` of [`workflow_with`].
const PREAMBLE: &str = "# A comment.\non:\n  # Another.\n  push:\n    branches: [main]\n\
                        permissions:\n  contents: read\nconcurrency:\n  group: ci\n\
                        env:\n  CARGO_TERM_COLOR: always\n";

// Goal: no key outside the test's lists can keep a needed job's recipes from running, at the
// top of the workflow or in the job. Method: give the preamble an `env:` variable it does not
// list (`JUST_DRY_RUN`), a `defaults:`, an `env:` as a flow mapping or an expression, a second
// `env:`, a variable four spaces deep or set twice, or an indented first line; give a needed
// job an `env:`, a `defaults:`, keys five spaces deep, or no lines at all. Each fails for the
// reason it names. A preamble of `ci.yml`'s shape and a needed job with every listed key read.
#[test]
fn unlisted_keys_fail() {
    let good = || workflow_with(STEP, "");
    let preamble_fails = |preamble: &str, reason: &str| {
        let message = workflow_panic(format!("{preamble}{}", good()));
        assert!(message.contains(reason), "expected `{reason}`: {message}");
    };
    let variables = "`env:` sets only WORKFLOW_ENV";
    preamble_fails(&format!("{PREAMBLE}  JUST_DRY_RUN: true\n"), variables);
    preamble_fails("env:\n  CARGO_TERM_COLOR: always\n    X: y\n", variables);
    let twice = "env:\n  CARGO_TERM_COLOR: a\n  CARGO_TERM_COLOR: b\n";
    preamble_fails(twice, "`env:` sets each variable once");
    preamble_fails("defaults:\n  run:\n    shell: true {0}\n", "top-level keys are only");
    preamble_fails("env: {JUST_DRY_RUN: true}\n", "no quote, flow collection");
    preamble_fails("env: ${{ fromJSON('{}') }}\n", "`env:` is a block mapping");
    preamble_fails("env:\nenv:\n", "each top-level key once");
    preamble_fails("  env:\n", "a top-level key above");
    let recipes = workflow_recipes(&format!("{PREAMBLE}{}", good()));
    assert_eq!(recipes, ["a"], "a preamble of ci.yml's shape");
    let job_fails = |job_a: &str, reason: &str| {
        let message = workflow_panic(workflow_with(job_a, ""));
        assert!(message.contains(reason), "expected `{reason}`: {message}");
    };
    let job_keys = "has only the keys JOB_KEYS";
    job_fails(&format!("    env:\n      JUST_DRY_RUN: true\n{STEP}"), job_keys);
    job_fails(&format!("    defaults:\n      run:\n        shell: true {{0}}\n{STEP}"), job_keys);
    let deep = "     env:\n       JUST_DRY_RUN: true\n     steps:\n      - name: just a\n        \
                run: just a\n";
    job_fails(deep, "keys are four spaces deep");
    let empty =
        workflow_panic(workflow_with("", "").replace(&format!("    if: {CARGO_PATH_IF}\n"), ""));
    assert!(empty.contains("has keys under its header"), "a job with no lines: {empty}");
    let every_key = format!(
        "    name: a\n    runs-on: x\n    timeout-minutes: 5\n    permissions:\n      \
         contents: read\n{STEP}"
    );
    assert_eq!(workflow_recipes(&workflow_with(&every_key, "")), ["a"], "every listed key");
}
