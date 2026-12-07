//! The crate graph keeps the layers apart where the compiler does not (ADR-0038).
//!
//! A `no_std` crate can depend on a `std` crate, so nothing but this test stops `kernels` or its
//! tests from depending on `mesh`, `solver` or any other `std` crate (cargo refuses only a
//! normal or build dependency of `kernels` on `solver`, which depends on it). `reference` checks
//! the solver, so it shares no code with it beyond `base`
//! (`docs/exec-plans/active/m0-advection/plan.md`, "m0-scaffold"). The test reads the graph from
//! `cargo metadata` and follows the dependencies that are built into a crate, normal and build
//! ones, through the workspace's packages; a dev-dependency is built only into the crate's tests,
//! so they are followed only from the checked crate itself. In cargo-gamma's copy of the
//! checkout, every package with mutants depends on gamma's runtime crate, so there the test reads
//! the graph of the checkout that gamma copied ([`xtask::unmutated_root`]). Known limit: a
//! `[patch]` entry, or a path dependency named `base` or `libm` that points outside the
//! workspace, passes by its name, since `--no-deps` lists only the workspace's packages.
//!
//! taskui reaches no `xtask`, and `task-model`, through which it reads the plans and claims, no
//! crate at all, so that an xtask edit does not rebuild the GUI app (ADR-20261207-0532). Each
//! package's `BUILD.bazel` lists exactly its path dependencies, so that Bazel does not keep a
//! dependency that Cargo.toml dropped.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;
use std::{fs, panic};

use xtask::json::{self, Value};

/// Where the rule that `reference` depends on nothing but `base` is recorded.
const M0_SCAFFOLD: &str = "docs/exec-plans/active/m0-advection/plan.md, m0-scaffold";

/// The dependencies of one package of the workspace, by name.
#[derive(Debug, Default)]
struct Dependencies {
    /// Normal and build dependencies: built whenever the package is built, so the walk follows
    /// them.
    built: BTreeSet<String>,
    /// Dev-dependencies: built only into the package's own tests, examples and benchmarks.
    development: BTreeSet<String>,
}

/// Every package of the workspace, with its dependencies.
type Graph = BTreeMap<String, Dependencies>;

/// The graph of the workspace that holds this test, as `cargo metadata` reports it: of the
/// unmutated checkout in a cargo-gamma run.
fn workspace_graph() -> Graph {
    let graph = graph(&workspace_metadata(&xtask::unmutated_root()));
    assert!(graph.contains_key("kernels"), "the workspace has a package `kernels`");
    assert!(graph.contains_key("reference"), "the workspace has a package `reference`");
    graph
}

/// What `cargo metadata` reports on the workspace at `root`, without its dependencies: JSON.
fn workspace_metadata(root: &Path) -> String {
    let output = Command::new("cargo")
        .args(["metadata", "--no-deps", "--locked", "--offline", "--format-version", "1"])
        .current_dir(root)
        .output()
        .expect("cargo runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "`cargo metadata` fails in {}: {stderr}", root.display());
    let text = String::from_utf8(output.stdout).expect("cargo writes UTF-8 JSON");
    assert!(!text.trim().is_empty(), "`cargo metadata` writes its JSON to stdout");
    text
}

/// The graph that the `cargo metadata` output `text` describes.
fn graph(text: &str) -> Graph {
    let metadata = json::parse(text).expect("`cargo metadata` writes JSON");
    let packages = metadata.get("packages").and_then(Value::as_array).expect("a package list");
    assert!(!packages.is_empty(), "a workspace has at least one package");
    let mut graph = Graph::new();
    for package in packages {
        let name = package.get("name").and_then(Value::as_str).expect("a package has a name");
        let list = package.get("dependencies").and_then(Value::as_array);
        let mut dependencies = Dependencies::default();
        for dependency in list.expect("a package has a dependency list") {
            let named = dependency.get("name").and_then(Value::as_str);
            let dependency_name = named.expect("a dependency has a name").to_owned();
            let kind = dependency.get("kind").and_then(Value::as_str);
            let _new = if kind == Some("dev") {
                dependencies.development.insert(dependency_name)
            } else {
                dependencies.built.insert(dependency_name)
            };
        }
        let previous = graph.insert(name.to_owned(), dependencies);
        assert!(previous.is_none(), "package `{name}` is listed once");
    }
    graph
}

/// Every crate that `package` or its tests use: its own normal, build and dev-dependencies, and
/// what those built into them, through the other packages of the workspace. Another package's
/// dev-dependencies are not built for `package`, so they are not followed. A crate from outside
/// the workspace is in the set, but its own dependencies are not: `deny.toml` and the lockfile
/// govern those (ADR-0001).
fn reachable(graph: &Graph, package: &str) -> BTreeSet<String> {
    let listed = graph.get(package);
    let root = listed.unwrap_or_else(|| panic!("`{package}` is a package of the workspace"));
    let mut found: BTreeSet<String> = root.development.iter().cloned().collect();
    let mut pending: Vec<String> =
        found.iter().filter(|name| graph.contains_key(name.as_str())).cloned().collect();
    pending.push(package.to_owned());
    // Each workspace package is pushed once when first found, and `package` once more at the
    // start, so the walk pops at most every package plus one.
    for _ in 0..=graph.len() {
        let Some(next) = pending.pop() else { break };
        let built = graph.get(&next).map(|dependencies| &dependencies.built);
        for dependency in built.into_iter().flatten() {
            if found.insert(dependency.clone()) && graph.contains_key(dependency) {
                pending.push(dependency.clone());
            }
        }
    }
    assert!(pending.is_empty(), "the walk from `{package}` expands each package once");
    // A dev-dependency can lead back to `package` itself, which is no dependency of its own.
    let _itself = found.remove(package);
    found
}

/// Fails unless every crate that `package` or its tests use ([`reachable`]) is in `allowed`.
/// `source` names the record of the rule, for the failure message.
fn assert_depends_only_on(graph: &Graph, package: &str, allowed: &[&str], source: &str) {
    assert!(!allowed.contains(&package), "`{package}` is not among its own dependencies");
    assert!(!source.is_empty(), "the rule for `{package}` names its record");
    let extra: Vec<String> = reachable(graph, package)
        .into_iter()
        .filter(|dependency| !allowed.contains(&dependency.as_str()))
        .collect();
    assert!(
        extra.is_empty(),
        "`{package}` depends on {extra:?}, but it may depend on nothing but {allowed:?} \
         ({source}): remove the dependency from its Cargo.toml, or from the package through \
         which it reaches `{package}`",
    );
}

// Goal: `kernels` reaches no crate but `base` and `libm`, so it can stay `no_std` and never
// depends on the mesh or another `std` crate. Method: walk the workspace graph from `kernels`.
#[test]
fn kernels_depends_only_on_base_and_libm() {
    let graph = workspace_graph();
    assert!(graph["kernels"].built.contains("libm"), "`kernels` depends on `libm` directly");
    assert_depends_only_on(&graph, "kernels", &["base", "libm"], "ADR-0038");
}

// Goal: `reference` reaches no crate but `base`, so it shares no code with what it checks.
// Method: walk the workspace graph from `reference`.
#[test]
fn reference_depends_only_on_base() {
    let graph = workspace_graph();
    let depends_on_base = graph["reference"].built.contains("base");
    assert!(depends_on_base, "`reference` depends on `base` directly");
    assert_depends_only_on(&graph, "reference", &["base"], M0_SCAFFOLD);
}

/// Metadata in the shape `cargo metadata` writes: `kernels` depends on `base`, which has picked
/// up `mesh` and a dev-dependency on `alloc-guard`; `kernels` has a dev-dependency on `solver`,
/// which depends on `kernels`, and a build dependency on `libm`.
const PLANTED: &str = r#"{"packages": [
    {"name": "kernels", "dependencies": [
        {"name": "base", "kind": null},
        {"name": "solver", "kind": "dev"},
        {"name": "libm", "kind": "build"}
    ]},
    {"name": "base", "dependencies": [
        {"name": "mesh", "kind": null},
        {"name": "alloc-guard", "kind": "dev"}
    ]},
    {"name": "alloc-guard", "dependencies": []},
    {"name": "mesh", "dependencies": [{"name": "base", "kind": null}]},
    {"name": "solver", "dependencies": [{"name": "kernels", "kind": null}]}
]}"#;

// Goal: the check is not vacuous: it finds a crate reached through another package and a
// dev-dependency of the checked crate, and skips another package's dev-dependencies. Method:
// plant such a graph, run the walk and the check on it, and read the check's failure message.
#[test]
fn a_dependency_through_another_package_is_found() {
    let graph = graph(PLANTED);
    let reached = reachable(&graph, "kernels");
    let expected = BTreeSet::from(["base", "libm", "mesh", "solver"].map(str::to_owned));
    assert_eq!(reached, expected, "the walk follows `base` to `mesh`, and not base's tests");
    let failure = panic::catch_unwind(|| {
        assert_depends_only_on(&graph, "kernels", &["base", "libm"], "ADR-0038");
    });
    let payload = failure.expect_err("`mesh` and `solver` fail the check");
    let message = payload.downcast_ref::<String>().expect("the check panics with a message");
    assert!(message.contains(r#"["mesh", "solver"]"#), "the message names both: {message}");
}

// Goal: taskui, and every other app, links no xtask, so an xtask edit does not rebuild a GUI
// app and its tests (ADR-20261207-0532, point 2): an app reads the plans and claims through
// `task-model`. Method: walk the workspace graph from each package under `apps/`, its
// dev-dependencies included.
#[test]
fn taskui_does_not_depend_on_xtask() {
    let root = xtask::unmutated_root();
    let graph = workspace_graph();
    let direct = &graph["taskui"];
    assert!(direct.built.contains("task-model"), "`taskui` depends on `task-model` directly");
    assert!(!direct.development.contains("xtask"), "no dev-dependency of `taskui` is `xtask`");
    let apps = app_names(&workspace_metadata(&root));
    assert!(apps.iter().any(|app| app == "taskui"), "taskui is an app: {apps:?}");
    for app in &apps {
        let reached = reachable(&graph, app);
        assert!(
            !reached.contains("xtask"),
            "`{app}` depends on `xtask`, of some kind or through another package: depend on \
             `task-model` instead (ADR-20261207-0532): {reached:?}"
        );
    }
}

/// The names of the workspace's packages under `apps/`, from the `cargo metadata` output
/// `text`.
fn app_names(text: &str) -> Vec<String> {
    let metadata = json::parse(text).expect("`cargo metadata` writes JSON");
    let root = metadata.get("workspace_root").and_then(Value::as_str).expect("a workspace root");
    let apps = Path::new(root).join("apps");
    let packages = metadata.get("packages").and_then(Value::as_array).expect("a package list");
    let names: Vec<String> = packages
        .iter()
        .filter(|package| {
            let manifest = package.get("manifest_path").and_then(Value::as_str);
            Path::new(manifest.expect("a manifest")).starts_with(&apps)
        })
        .map(|package| {
            let name = package.get("name").and_then(Value::as_str);
            name.expect("a package has a name").to_owned()
        })
        .collect();
    assert!(names.len() <= packages.len(), "apps are packages of the workspace");
    names
}

// Goal: `task-model` depends on nothing, so that what links it, taskui, links nothing else of
// the tooling. Method: read its dependencies, of every kind, from the workspace graph.
#[test]
fn task_model_has_no_dependencies() {
    let graph = workspace_graph();
    let dependencies = &graph["task-model"];
    assert!(dependencies.built.is_empty(), "`task-model` depends on {:?}", dependencies.built);
    assert!(
        dependencies.development.is_empty(),
        "`task-model` has the dev-dependencies {:?}",
        dependencies.development
    );
}

/// A workspace package's path dependencies, as directories relative to the workspace root.
#[derive(Debug, Default, PartialEq, Eq)]
struct PathDependencies {
    /// Normal and build dependencies, which `workspace_deps` lists.
    built: BTreeSet<String>,
    /// Dev-dependencies, which `workspace_dev_deps` lists.
    development: BTreeSet<String>,
}

/// Every package's path dependencies, by the package's directory relative to the workspace
/// root, from the `cargo metadata` output `text`.
fn path_dependencies(text: &str) -> BTreeMap<String, PathDependencies> {
    let metadata = json::parse(text).expect("`cargo metadata` writes JSON");
    let root = metadata.get("workspace_root").and_then(Value::as_str).expect("a workspace root");
    let relative = |path: &Path| -> String {
        let inside =
            path.strip_prefix(root).unwrap_or_else(|_| panic!("{} is in {root}", path.display()));
        inside.to_str().expect("a path of the workspace is UTF-8").to_owned()
    };
    let packages = metadata.get("packages").and_then(Value::as_array).expect("a package list");
    let mut found = BTreeMap::new();
    for package in packages {
        let manifest = package.get("manifest_path").and_then(Value::as_str).expect("a manifest");
        let directory = relative(Path::new(manifest).parent().expect("a manifest's directory"));
        let list = package.get("dependencies").and_then(Value::as_array);
        let mut dependencies = PathDependencies::default();
        for dependency in list.expect("a package has a dependency list") {
            let Some(path) = dependency.get("path").and_then(Value::as_str) else {
                continue;
            };
            let kind = dependency.get("kind").and_then(Value::as_str);
            let set = if kind == Some("dev") {
                &mut dependencies.development
            } else {
                &mut dependencies.built
            };
            let _new: bool = set.insert(relative(Path::new(path)));
        }
        let previous = found.insert(directory, dependencies);
        assert!(previous.is_none(), "each package has a directory of its own");
    }
    found
}

/// The packages that the `cargo_package` call in `build`, a BUILD.bazel, lists in `attribute`
/// (`workspace_deps` or `workspace_dev_deps`), as directories: `//crates/base` and
/// `//xtask:xtask_lib` name `crates/base` and `xtask`. Comments are not read. The attribute may
/// have any spacing around its `=`, and its labels either quote, as Starlark allows; a list item
/// that is no string literal, and a value that is more than one list literal, such as a
/// concatenation, fail rather than being skipped.
fn bazel_dependencies(build: &str, attribute: &str) -> BTreeSet<String> {
    let lines: Vec<&str> =
        build.lines().map(|line| line.split('#').next().unwrap_or_default()).collect();
    let code = lines.join("\n");
    let is_word = |character: char| character.is_alphanumeric() || character == '_';
    let lists: Vec<&str> = code
        .match_indices(attribute)
        .filter(|&(start, _)| {
            let before = code.get(..start).and_then(|text| text.chars().next_back());
            before.is_none_or(|character| !is_word(character))
        })
        .filter_map(|(start, _)| {
            let rest = code.get(start + attribute.len()..)?.trim_start();
            let value = rest.strip_prefix('=')?;
            (!value.starts_with('=')).then(|| value.trim_start())
        })
        .collect();
    assert!(lists.len() <= 1, "`{attribute}` is given at most once: {build}");
    let Some(&value) = lists.first() else {
        return BTreeSet::new();
    };
    let list = value.strip_prefix('[').expect("the attribute is a list literal");
    let (items, after_list) = list.split_once(']').expect("the list is closed");
    let after = after_list.trim_start();
    assert!(
        after.is_empty() || after.starts_with(',') || after.starts_with(')'),
        "the list is the attribute's whole value, with no concatenation after it: {build}"
    );
    string_items(items)
        .into_iter()
        .map(|label| {
            let in_repository = label.strip_prefix("//");
            let package =
                in_repository.unwrap_or_else(|| panic!("{label} is no label of this repository"));
            package.split_once(':').map_or(package, |(directory, _)| directory).to_owned()
        })
        .collect()
}

/// The string literals of `items`, the inside of a Starlark list, in either quote. Fails on an
/// item that is no plain string literal, such as a variable or a concatenation.
fn string_items(items: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = items.trim_start_matches(|character: char| character.is_whitespace());
    for _ in 0..=items.len() {
        rest = rest
            .trim_start_matches(|character: char| character.is_whitespace() || character == ',');
        let Some(quote) = rest.chars().next() else {
            break;
        };
        assert!(quote == '"' || quote == '\'', "a list item is a string literal: {items}");
        let (item, after) = rest
            .get(1..)
            .and_then(|inner| inner.split_once(quote))
            .unwrap_or_else(|| panic!("a string literal is closed: {items}"));
        found.push(item);
        rest = after;
    }
    assert!(rest.trim().is_empty(), "the list's items are read to its end: {items}");
    found
}

/// One line per package and attribute where the package's BUILD.bazel, as `build_of` reads it
/// from the package's directory, does not list exactly the package's path dependencies of that
/// kind in `packages`: normal ones in `workspace_deps`, dev-dependencies in
/// `workspace_dev_deps`.
fn bazel_mismatches(
    packages: &BTreeMap<String, PathDependencies>,
    build_of: &dyn Fn(&str) -> String,
) -> Vec<String> {
    let mut mismatches = Vec::new();
    for (directory, cargo) in packages {
        let build = build_of(directory);
        for (attribute, wanted) in
            [("workspace_deps", &cargo.built), ("workspace_dev_deps", &cargo.development)]
        {
            let listed = bazel_dependencies(&build, attribute);
            if listed != *wanted {
                mismatches.push(format!(
                    "{directory}/BUILD.bazel: `{attribute}` names {listed:?}, but Cargo.toml's \
                     path dependencies of that kind are {wanted:?}"
                ));
            }
        }
    }
    assert!(mismatches.len() <= 2 * packages.len(), "at most one line per package and kind");
    mismatches
}

// Goal: every package's BUILD.bazel lists exactly its path dependencies, normal and dev. A
// missing one fails the build already; an extra one, such as `//xtask:xtask_lib` left in
// taskui's, builds fine and keeps the relink. Method: compare the BUILD files with
// `cargo metadata`, reading the files rather than running `bazel query`: acceptance tests run
// under cargo, where Bazel is not an input.
#[test]
fn bazel_workspace_deps_match_the_path_dependencies() {
    let root = xtask::unmutated_root();
    let packages = path_dependencies(&workspace_metadata(&root));
    assert!(packages.contains_key("task-model"), "the workspace has the package `task-model`");
    assert!(packages["apps/taskui"].built.contains("task-model"), "taskui uses `task-model`");
    let build_of = |directory: &str| {
        let file = root.join(directory).join("BUILD.bazel");
        fs::read_to_string(&file).unwrap_or_else(|error| panic!("{}: {error}", file.display()))
    };
    let mismatches = bazel_mismatches(&packages, &build_of);
    assert!(
        mismatches.is_empty(),
        "a BUILD.bazel lists other workspace dependencies than its Cargo.toml: make each \
         `workspace_deps` and `workspace_dev_deps` name exactly the package's path dependencies \
         of that kind (bazel/cargo_package.bzl): {mismatches:#?}"
    );
}

/// A planted BUILD.bazel of taskui: its one path dependency, and a comment that names another.
const TASKUI_GOOD: &str = r#"cargo_package(
    name = "taskui",
    # workspace_deps = ["//xtask"]
    workspace_deps = ["//task-model:task-model"],
)"#;

/// A planted BUILD.bazel of taskui with an extra dependency on xtask's library, in single
/// quotes, with no space before the `=`.
const TASKUI_EXTRA: &str = r#"cargo_package(
    name = "taskui",
    workspace_deps= ["//task-model", '//xtask:xtask_lib'],
)"#;

/// A planted BUILD.bazel of solver: a normal and a dev path dependency, on one line.
const SOLVER_GOOD: &str = r#"cargo_package(name = "solver", workspace_deps = ["//crates/base"],
    workspace_dev_deps = ["//crates/reference"])"#;

/// A planted BUILD.bazel of solver that lists its dev-dependency as a normal one.
const SOLVER_DEV_AS_NORMAL: &str = r#"cargo_package(
    name = "solver",
    workspace_deps = ["//crates/base", "//crates/reference"],
)"#;

// Goal: the BUILD check is not vacuous: an extra label, also in single quotes after an `=` with
// no space before it, a missing one and a dev-dependency listed as a normal one are each found,
// comments are not read, a target name after `:` names its package, and a value that the check
// cannot read (a variable, a non-string item, a concatenation inside or after the list) fails
// it rather than reading as empty or partial. Method: plant BUILD files for two packages and
// compare them.
#[test]
fn an_extra_bazel_dependency_is_found() {
    let packages = BTreeMap::from([
        (
            "apps/taskui".to_owned(),
            PathDependencies {
                built: BTreeSet::from(["task-model".to_owned()]),
                development: BTreeSet::new(),
            },
        ),
        (
            "crates/solver".to_owned(),
            PathDependencies {
                built: BTreeSet::from(["crates/base".to_owned()]),
                development: BTreeSet::from(["crates/reference".to_owned()]),
            },
        ),
    ]);
    let good = |directory: &str| {
        (if directory == "apps/taskui" { TASKUI_GOOD } else { SOLVER_GOOD }).to_owned()
    };
    assert_eq!(bazel_mismatches(&packages, &good), Vec::<String>::new(), "the planted files match");
    let bad = |directory: &str| {
        (if directory == "apps/taskui" { TASKUI_EXTRA } else { SOLVER_DEV_AS_NORMAL }).to_owned()
    };
    let found = bazel_mismatches(&packages, &bad);
    assert_eq!(found.len(), 3, "{found:#?}");
    assert!(found[0].starts_with("apps/taskui/BUILD.bazel"), "taskui first: {}", found[0]);
    assert!(found[0].contains("\"xtask\""), "the extra label is named: {}", found[0]);
    assert!(found[1].contains("`workspace_deps`"), "solver's normal list: {}", found[1]);
    assert!(found[1].contains("crates/reference"), "the extra one is named: {}", found[1]);
    assert!(found[2].contains("`workspace_dev_deps`"), "the dev-dependency is missing");
    for unread in [
        "workspace_deps = DEPS",
        "workspace_deps = [DEPS]",
        "workspace_deps = ['//a' + X]",
        r#"workspace_deps = ["//task-model"] + ["//xtask:xtask_lib"]"#,
    ] {
        let read = panic::catch_unwind(|| bazel_dependencies(unread, "workspace_deps"));
        assert!(read.is_err(), "a list the check cannot read fails it: {unread}");
    }
}
