//! The crate graph keeps the layers apart where the compiler does not (ADR-0038).
//!
//! A `no_std` crate can depend on a `std` crate, so nothing but this test stops `kernels` or its
//! tests from depending on `mesh`, `solver` or any other `std` crate (cargo refuses only a
//! normal or build dependency of `kernels` on `solver`, which depends on it). `reference` checks
//! the solver, so it shares no code with it beyond `base`
//! (`docs/exec-plans/active/m0-advection/plan.md`, "m0-scaffold"). The apps may depend on `ndf`,
//! and `solver` stays out of every app (ADR-20261217-0002, point 1), so `ndf` depends on nothing
//! but `base` (the `outputs` plan, "Rules for every task"). The test reads the graph from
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
//! dependency that Cargo.toml dropped. And `cargo xtask dylint` selects the packages of `crates/`
//! and `apps/` that its nightly can build, and no tool (ADR-20261223-0701).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;
use std::{fs, panic};

use xtask::json::{self, Value};

/// Where the rule that `reference` depends on nothing but `base` is recorded.
const M0_SCAFFOLD: &str = "docs/exec-plans/active/m0-advection/plan.md, m0-scaffold";

/// Where the rule that `ndf` depends on nothing but `base` is recorded.
const OUTPUTS_RULES: &str = "docs/exec-plans/active/outputs/plan.md, Rules for every task";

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

// Goal: `ndf` reaches no crate but `base`, as the outputs plan's rules say, so that an app that
// depends on it never reaches `solver` through it. Method: walk the workspace graph from `ndf`.
#[test]
fn ndf_depends_only_on_base() {
    let graph = workspace_graph();
    assert!(graph.contains_key("ndf"), "the workspace has a package `ndf`");
    assert_depends_only_on(&graph, "ndf", &["base"], OUTPUTS_RULES);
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
// dev-dependencies included, after checking that the directory of every `apps/*/Cargo.toml`
// on disk is that of a workspace package, so that none is left out of the workspace's members.
#[test]
fn taskui_does_not_depend_on_xtask() {
    let root = xtask::unmutated_root();
    let metadata = workspace_metadata(&root);
    let graph = graph(&metadata);
    let direct = &graph["taskui"];
    assert!(direct.built.contains("task-model"), "`taskui` depends on `task-model` directly");
    assert!(!direct.development.contains("xtask"), "no dev-dependency of `taskui` is `xtask`");
    let apps = app_names(&metadata);
    assert!(apps.iter().any(|app| app == "taskui"), "taskui is an app: {apps:?}");
    let members = path_dependencies(&metadata);
    let entries = fs::read_dir(root.join("apps")).expect("the directory `apps` is readable");
    for entry in entries {
        let name = entry.expect("an entry of `apps` is readable").file_name();
        let directory = format!("apps/{}", name.to_str().expect("an app's directory is UTF-8"));
        let is_package = root.join(&directory).join("Cargo.toml").is_file();
        assert!(
            !is_package || members.contains_key(&directory),
            "{directory}/Cargo.toml is a workspace package, so that this test walks it: add it \
             to the workspace's `members`"
        );
    }
    let reaching = apps_reaching(&graph, &apps, "xtask");
    assert!(
        reaching.is_empty(),
        "{reaching:?} depend on `xtask`, of some kind or through another package: depend on \
         `task-model` instead (ADR-20261207-0532)"
    );
}

/// The names of the workspace's packages under `apps/`, from the `cargo metadata` output
/// `text`.
fn app_names(text: &str) -> Vec<String> {
    names_under(text, "apps")
}

/// The names of the workspace's packages under `directory`, a directory of the workspace's root,
/// from the `cargo metadata` output `text`.
fn names_under(text: &str, directory: &str) -> Vec<String> {
    let metadata = json::parse(text).expect("`cargo metadata` writes JSON");
    let root = metadata.get("workspace_root").and_then(Value::as_str).expect("a workspace root");
    let parent = Path::new(root).join(directory);
    let packages = metadata.get("packages").and_then(Value::as_array).expect("a package list");
    assert!(!packages.is_empty(), "a workspace has at least one package");
    packages
        .iter()
        .filter(|package| {
            let manifest = package.get("manifest_path").and_then(Value::as_str);
            Path::new(manifest.expect("a manifest")).starts_with(&parent)
        })
        .map(|package| {
            let name = package.get("name").and_then(Value::as_str);
            name.expect("a package has a name").to_owned()
        })
        .collect()
}

// Goal: `cargo xtask dylint` lints every package of the product, `crates/` and `apps/`, but
// `taskui` and `viewer`, and no other package (ADR-20261223-0701). Method: of the workspace's
// packages, those that its arguments do not exclude are the ones that cargo selects, and with
// `--no-deps` only a selected package is linted, whatever depends on it. They are compared with
// the packages whose manifest lies in the two directories.
#[test]
fn dylint_lints_the_product_and_nothing_else() {
    let text = workspace_metadata(&xtask::unmutated_root());
    let command = xtask::dylint::arguments();
    let excluded: Vec<&String> =
        command.windows(2).filter(|pair| pair[0] == "--exclude").map(|pair| &pair[1]).collect();
    let selected: BTreeSet<String> =
        graph(&text).into_keys().filter(|name| !excluded.contains(&name)).collect();
    let mut product: BTreeSet<String> = names_under(&text, "crates").into_iter().collect();
    product.extend(names_under(&text, "apps"));
    for gui in ["taskui", "viewer"] {
        assert!(product.remove(gui), "`{gui}` is an app, which the lints' nightly cannot build");
    }
    assert!(product.contains("kernels"), "a crate of the product: {product:?}");
    assert!(product.contains("viewer-core"), "an app that is linted: {product:?}");
    assert_eq!(selected, product, "the linted packages are the product's");
    assert!(command.iter().any(|word| word == "--no-deps"), "only these: {command:?}");
}

/// Those of `apps` that reach `crate_name` ([`reachable`]), in order.
fn apps_reaching(graph: &Graph, apps: &[String], crate_name: &str) -> Vec<String> {
    assert!(!apps.iter().any(|app| app == crate_name), "`{crate_name}` is no app");
    let reaching: Vec<String> =
        apps.iter().filter(|app| reachable(graph, app).contains(crate_name)).cloned().collect();
    assert!(reaching.len() <= apps.len(), "only apps reach `{crate_name}`");
    reaching
}

/// Metadata in the shape `cargo metadata` writes, for the workspace `/w`: the apps `taskui`,
/// which uses `task-model`, and `viewer`, which reaches `xtask` through `helper`; and `x`, in
/// `apps-tools`, which is no app, though its directory starts with `apps`.
const PLANTED_APPS: &str = r#"{"workspace_root": "/w", "packages": [
    {"name": "taskui", "manifest_path": "/w/apps/taskui/Cargo.toml",
        "dependencies": [{"name": "task-model", "kind": null}]},
    {"name": "viewer", "manifest_path": "/w/apps/viewer/Cargo.toml",
        "dependencies": [{"name": "helper", "kind": null}]},
    {"name": "helper", "manifest_path": "/w/crates/helper/Cargo.toml",
        "dependencies": [{"name": "xtask", "kind": null}]},
    {"name": "task-model", "manifest_path": "/w/task-model/Cargo.toml", "dependencies": []},
    {"name": "xtask", "manifest_path": "/w/xtask/Cargo.toml", "dependencies": []},
    {"name": "x", "manifest_path": "/w/apps-tools/x/Cargo.toml",
        "dependencies": [{"name": "xtask", "kind": null}]}
]}"#;

// Goal: the app check is not vacuous: it finds every package under `apps/`, not only the
// first or taskui, and no package whose directory merely starts with `apps`, and it finds an
// app that reaches `xtask` through another package. Method: plant such metadata, and read the
// apps and those that reach `xtask`.
#[test]
fn an_app_that_reaches_xtask_is_found() {
    let apps = app_names(PLANTED_APPS);
    assert_eq!(apps, ["taskui", "viewer"], "both apps, and not `apps-tools/x`");
    let reaching = apps_reaching(&graph(PLANTED_APPS), &apps, "xtask");
    assert_eq!(reaching, ["viewer"], "`viewer` reaches `xtask` through `helper`");
}

// Goal: no app reaches `solver`, of any kind, directly or through another package, so that the
// viewer and every later app read outputs through `ndf` and take their numerics from `base`,
// `kernels` and `reference` alone (ADR-20261217-0002, point 1). Method: walk the workspace
// graph from each package under `apps/`, as `taskui_does_not_depend_on_xtask` does.
#[test]
fn no_app_depends_on_solver() {
    let metadata = workspace_metadata(&xtask::unmutated_root());
    let graph = graph(&metadata);
    let apps = app_names(&metadata);
    assert!(graph.contains_key("solver"), "the workspace has `solver`");
    assert!(apps.iter().any(|app| app == "viewer-core"), "viewer-core is an app: {apps:?}");
    let reaching = apps_reaching(&graph, &apps, "solver");
    assert!(
        reaching.is_empty(),
        "{reaching:?} depend on `solver`, of some kind or through another package: read outputs \
         through `ndf` and take math from `kernels` instead (ADR-20261217-0002, point 1)"
    );
}

/// Metadata in the shape `cargo metadata` writes, for the workspace `/w`: the apps `taskui`,
/// which reaches no `solver`; `viewer`, which reaches it through the app `viewer-core`; and
/// `viewer-core`, which reaches it through `helper`; and `x`, in `apps-tools`, which is no
/// app, though it depends on `solver`.
const PLANTED_SOLVER: &str = r#"{"workspace_root": "/w", "packages": [
    {"name": "taskui", "manifest_path": "/w/apps/taskui/Cargo.toml",
        "dependencies": [{"name": "task-model", "kind": null}]},
    {"name": "viewer", "manifest_path": "/w/apps/viewer/Cargo.toml",
        "dependencies": [{"name": "viewer-core", "kind": null}]},
    {"name": "viewer-core", "manifest_path": "/w/apps/viewer-core/Cargo.toml",
        "dependencies": [{"name": "helper", "kind": null}]},
    {"name": "helper", "manifest_path": "/w/crates/helper/Cargo.toml",
        "dependencies": [{"name": "solver", "kind": null}]},
    {"name": "task-model", "manifest_path": "/w/task-model/Cargo.toml", "dependencies": []},
    {"name": "solver", "manifest_path": "/w/crates/solver/Cargo.toml", "dependencies": []},
    {"name": "x", "manifest_path": "/w/apps-tools/x/Cargo.toml",
        "dependencies": [{"name": "solver", "kind": null}]}
]}"#;

// Goal: the solver check is not vacuous: on planted metadata, the same walk finds an app that
// reaches `solver` through another app and one that reaches it through another package, and
// neither an app that does not nor a package outside `apps/` that does. Method: read the apps
// and those that reach `solver`.
#[test]
fn an_app_that_reaches_solver_is_found() {
    let apps = app_names(PLANTED_SOLVER);
    assert_eq!(apps, ["taskui", "viewer", "viewer-core"], "the three apps, and not `x`");
    let reaching = apps_reaching(&graph(PLANTED_SOLVER), &apps, "solver");
    assert_eq!(reaching, ["viewer", "viewer-core"], "both reach `solver` through `helper`");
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
/// have any spacing around its `=`, and its labels either quote, as Starlark allows; a value
/// that is not one list literal of string literals ([`string_items`]), such as a variable or a
/// concatenation, fails rather than being skipped.
fn bazel_dependencies(build: &str, attribute: &str) -> BTreeSet<String> {
    let lines: Vec<&str> =
        build.lines().map(|line| line.split('#').next().unwrap_or_default()).collect();
    let code = lines.join("\n");
    let is_word = |character: char| character.is_alphanumeric() || character == '_';
    let values: Vec<&str> = code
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
    assert!(values.len() <= 1, "`{attribute}` is given at most once: {build}");
    let Some(&value) = values.first() else {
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

/// The string literals of `items`, the inside of a Starlark list, in either quote, separated by
/// one comma each, with an optional comma after the last. Fails on an item that is no plain
/// string literal, such as a variable or a concatenation, and on adjacent literals or a doubled
/// comma.
fn string_items(items: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = items.trim_start();
    for _ in 0..=items.len() {
        let Some(quote) = rest.chars().next() else {
            break;
        };
        assert!(quote == '"' || quote == '\'', "a list item is a string literal: {items}");
        let (item, after) = rest
            .get(1..)
            .and_then(|inner| inner.split_once(quote))
            .unwrap_or_else(|| panic!("a string literal is closed: {items}"));
        found.push(item);
        let after_item = after.trim_start();
        let separated = after_item.strip_prefix(',');
        assert!(
            separated.is_some() || after_item.is_empty(),
            "list items are separated by one comma: {items}"
        );
        rest = separated.unwrap_or(after_item).trim_start();
    }
    assert!(rest.is_empty(), "the list's items are read to its end: {items}");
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
// `cargo metadata`, reading the files rather than running `bazel query`: the test runs in Bazel's
// sandbox, where Bazel itself is not an input.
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
// comments are not read, and a target name after `:` names its package. Method: plant BUILD
// files for two packages and compare them.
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
}

/// Values of `workspace_deps` that the BUILD check cannot read, each with the start of the
/// failure message that it must give.
const UNREADABLE: [(&str, &str); 6] = [
    ("workspace_deps = DEPS", "the attribute is a list literal"),
    ("workspace_deps = [DEPS]", "a list item is a string literal"),
    ("workspace_deps = ['//a' + X]", "list items are separated by one comma"),
    (r#"workspace_deps = ["//a" "//b"]"#, "list items are separated by one comma"),
    (r#"workspace_deps = ["//a",, "//b"]"#, "a list item is a string literal"),
    (
        r#"workspace_deps = ["//task-model"] + ["//xtask:xtask_lib"]"#,
        "the list is the attribute's whole value",
    ),
];

// Goal: a value that the BUILD check cannot read (a variable, a non-string item, a
// concatenation inside or after the list, adjacent literals, a doubled comma) fails it with
// the reason, rather than reading as empty or partial. Method: read each planted value, and
// compare the failure message.
#[test]
fn a_bazel_value_the_check_cannot_read_fails_it() {
    assert!(!UNREADABLE.is_empty(), "there are planted values");
    for (value, reason) in UNREADABLE {
        let failure = panic::catch_unwind(|| bazel_dependencies(value, "workspace_deps"));
        let payload = failure.expect_err(value);
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .expect("the check panics with a message");
        assert!(message.starts_with(reason), "{value} fails because {reason}: {message}");
    }
}
