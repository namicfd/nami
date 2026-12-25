"""`cargo_package`: a workspace package's Bazel targets, derived from what cargo derives them from.

Cargo finds a package's targets by its layout and takes its dependencies from Cargo.toml. So
does this macro, so that the two builds cannot drift apart:

- targets, by cargo's discovery: `src/lib.rs` is the library, `src/main.rs` the binary named
  after the package, each `tests/<name>.rs` an integration test, each `examples/<name>.rs` an
  example binary (ADR-20261206-1902), and `build.rs` the build script. A layout that cargo
  reads and this macro does not model (`src/bin/`, `benches/`, `examples/<dir>/main.rs` and
  `tests/<dir>/main.rs`) fails the build, so a new kind of target cannot go unbuilt by Bazel;
- the build script, as rules_rust's `cargo_build_script`: its output (`cargo:rustc-env`,
  `OUT_DIR`, ...) reaches the library, the binary and the integration tests, as cargo's does.
  It runs in Bazel's sandbox, which holds only its declared inputs and none of the checkout's
  git state, so it is given the lockfile's path in `NAMI_CARGO_LOCK` and
  `NAMI_BUILD_SYSTEM=bazel`, and the library is given the commit and whether the tree differs
  from it in `NAMI_BUILD_COMMIT` and `NAMI_BUILD_DIRTY` (a checkpoint's index, ADR-0041). Those two
  come from `bazel/workspace_status.sh` under `--stamp`, and are the literal `unstamped`
  otherwise, so that ordinary builds and tests stay cached;
- crates.io and git dependencies, through crate_universe's `all_crate_deps`, which reads
  Cargo.toml; only path dependencies on other workspace packages are listed by hand, the
  normal ones in `workspace_deps` and the dev-dependencies, which only the tests get, in
  `workspace_dev_deps`; one that is missing fails the compile of the first target that uses
  it;
- the edition, through `crate_edition`, from Cargo.toml.

Explicit target tables in Cargo.toml (`[lib]`, `[[bin]]`, `[[test]]`, ...) and the `[package]`
keys `build` and `auto*` are not read: tidy's `cargo-target-table` refuses them, and a package
that needs one needs this macro extended.

Target names: the target named after the package directory is what `bazel run` or a dependent
wants: the binary when there is one, else the library. With a binary, the library is
`<name>_lib`. Tests: `<name>_unit_test` (the library's unit tests), `<name>_bin_unit_test` (the
binary's), `<name>_doc_test`, and `<test>_test` for `tests/<test>.rs`. In a package with a
binary, an integration test gets the binary among its data and its runfiles path in
`NEXTEST_BIN_EXE_<name>`, with each `-` of the name as `_`, as nextest sets it. Cargo's own
`CARGO_BIN_EXE_<name>` keeps a `-`, and a shell may drop a variable with a `-` in its name
(dash does), on the way through `crate_test.sh`.

Every test runs through `bazel/crate_test.sh` (`wrapped_test`), which gives it the PATH of
bazel/hermetic.sh in place of Bazel's: none for a unit or integration test, the base for a doc
test. The test of each name is that wrapper; the compiled test it runs is `<test name>_bin`,
tagged `run_by_wrapper` (.bazelrc keeps `bazel test` from running it on its own, while `//...`
still builds it for the linting aspects), and a doc test's is tagged `manual`, since no aspect
reads it. Examples: `<example>_example` for `examples/<example>.rs`, built with the
dev-dependencies, as cargo builds it, and not run. Build script:
`<name>_build_script`, and `<name>_build_script_binary` for the linting aspects. Documentation:
`<name>_rustdoc` for the library and `<name>_bin_rustdoc` for the binary (`_rustdoc`). Files:
`all_files` (see `all_files`), `sources` for `src/`, and the manifest and the `.txt` files beside
it by their names.

A package's BUILD file is only this macro's `load` and one call of it, without `run_tests`,
`test_env` or `test_tags` (tidy's `build-file-form`, ADR-20261204-1031): those arguments are
for the custom BUILD files, such as xtask's.
"""

load("@crates//:crates.bzl", "all_crate_deps", "crate_edition")
load("@rules_rust//cargo:defs.bzl", "cargo_build_script", "extract_cargo_lints")
load("@rules_rust//rust:defs.bzl", "rust_binary", "rust_doc", "rust_doc_test", "rust_library", "rust_test")
load("@rules_shell//shell:sh_test.bzl", "sh_test")

# `[workspace.lints]` of Cargo.toml, as rustc and clippy flags (//:workspace_lints), for the
# packages below these directories. Any other package is a tool, whose own `[lints]` table is
# the baseline of ADR-20261223-0701.
WORKSPACE_LINTS = "//:workspace_lints"
PRODUCT_DIRECTORIES = ["crates", "apps"]

def _package_lints():
    """The `lint_config` of the package in this directory: the table that its manifest names."""
    if native.package_name().split("/")[0] in PRODUCT_DIRECTORIES:
        return WORKSPACE_LINTS
    extract_cargo_lints(
        name = "cargo_lints",
        manifest = "Cargo.toml",
        visibility = ["//visibility:public"],
    )
    return ":cargo_lints"

# The hermetic environment that every test wrapper sources.
HERMETIC = "//bazel:hermetic.sh"

# The tag of a compiled test that runs only through its wrapper (.bazelrc filters it).
RUN_BY_WRAPPER = "run_by_wrapper"

# The tag of the rustdoc check, which .bazelrc leaves out of the nightly and release builds.
RUSTDOC = "rustdoc"

# The long tests of the references, which keep several threads busy: libtest's, one per test up to
# the number of cores, and those that some of the tests spawn. Bazel books one core for a test, so
# on the three cores of the hosted macOS runner it would run three of these at once, each on a share
# of the cores, against a limit of 300 s. Booking three cores (wrapped_test) runs each alone there.
THREADED_TESTS = [
    "//crates/reference:reference_unit_test",
    "//crates/solver:advection_reference_test",
    "//crates/solver:burgers_reference_test",
    "//crates/solver:euler_reference_test",
    "//crates/solver:shallow_water_reference_test",
]

# Layouts that cargo turns into targets and cargo_package does not model.
UNMODELLED = [
    "src/bin/**",
    "benches/**",
    "examples/*/main.rs",
    "tests/*/main.rs",
]

# The wrappers run on these two systems only; on any other, the build fails here.
_HOSTS = "the hermetic test wrappers run on Linux and macOS only (ADR-20261206-1406)"

def by_host(linux, macos):
    """A select between the Linux and the macOS value, failing on any other system.

    Args:
        linux: the value on Linux.
        macos: the value on macOS.

    Returns:
        the select.
    """
    return select(
        {"@platforms//os:linux": linux, "@platforms//os:macos": macos},
        no_match_error = _HOSTS,
    )

# taskui's and viewer's tests render with wgpu, which on Linux needs a Vulkan driver and
# fonts: Mesa's software driver, lavapipe, with the Vulkan loader, and the DejaVu fonts, all from
# the pinned packages of @taskui_tools (MODULE.bazel), so that the test process loads nothing of
# the host's but glibc. Each path is a runfiles path, relative to the directory the test runs in,
# or one that does not exist. On macOS the tests get none of it: the tests that render are
# compiled only off macOS. The values are literal, for xtask's test of them (bazel_hermetic.rs);
# Bazel fails the analysis when a label of $(rootpath) is not among the tests' data.
TASKUI_TREE = "@taskui_tools//:tree"
TASKUI_LVP_ICD = "@taskui_tools//:root/lvp_icd.json"
TASKUI_FONTS_CONF = "@taskui_tools//:root/fonts.conf"
TASKUI_LIBRARY = "@taskui_tools//:root/usr/lib/x86_64-linux-gnu/libvulkan.so.1"
TASKUI_TEST_ENV = {
    # The tree's libraries, found before the host's: the loader, lavapipe and what they load.
    # TASKUI_LIBRARY_DIR is the directory of TASKUI_LIBRARY (_pinned_test_tools).
    "LD_LIBRARY_PATH": "$(TASKUI_LIBRARY_DIR)",
    # The one driver the loader loads, under its current name and its old one.
    "VK_DRIVER_FILES": "$(rootpath @taskui_tools//:root/lvp_icd.json)",
    "VK_ICD_FILENAMES": "$(rootpath @taskui_tools//:root/lvp_icd.json)",
    # No implicit layer of the host's loads. The loader still reads their manifests in
    # /etc/vulkan/implicit_layer.d, which its version, 1.3.275, has no variable to move.
    "VK_LOADER_LAYERS_DISABLE": "~implicit~",
    # Explicit layers, such as the validation layer that wgpu asks for in a debug build, come
    # only from here: none.
    "VK_LAYER_PATH": "/nonexistent",
    # Neither the loader nor libglvnd reads the host's manifests in /usr/share or /etc/xdg.
    "XDG_DATA_DIRS": "/nonexistent",
    "XDG_CONFIG_DIRS": "/nonexistent",
    "__EGL_VENDOR_LIBRARY_FILENAMES": "/nonexistent",
    # Mesa writes no shader cache to HOME.
    "MESA_SHADER_CACHE_DISABLE": "true",
    # The fonts: a fonts.conf of the tree's, whose font directory is relative to it.
    "FONTCONFIG_FILE": "$(rootpath @taskui_tools//:root/fonts.conf)",
}

# The files of TASKUI_TEST_ENV that crate_test.sh checks before it starts a GUI test. Without
# its fonts.conf, fontdb would read the host's fonts. With VK_DRIVER_FILES unset, the loader
# would read VK_ICD_FILENAMES, which names the same manifest, and with both unset, any host
# driver whose manifest lies in /etc/vulkan/icd.d; with the manifest missing, it finds no driver
# at all. The check fails the test early instead, naming the variable.
TASKUI_NEEDS = ["--needs", "FONTCONFIG_FILE", "--needs", "VK_DRIVER_FILES"]

# The pinned git, with which taskui's tests refresh from a real remote: the same trees as xtask's
# tests get (bazel/xtask.bzl). The variable names the MARKER file beside the tree, and the test
# runs git by its path: its PATH stays empty.
TEST_GIT = "NAMI_TEST_GIT"
TEST_GIT_LINUX = "@test_tools"
TEST_GIT_MACOS = "@test_tools_macos"

def _runfiles_dir_impl(ctx):
    if not ctx.file.file:
        return [platform_common.TemplateVariableInfo({})]
    path = ctx.file.file.short_path
    if "/" not in path:
        fail("{}: {} lies in no directory".format(ctx.label, path))
    return [platform_common.TemplateVariableInfo({ctx.attr.variable: path.rpartition("/")[0]})]

# The make variable `variable`: the runfiles path of the directory that holds `file`, for an
# `env` value that names a directory of a tree, which `$(rootpath)` cannot.
_runfiles_dir = rule(
    implementation = _runfiles_dir_impl,
    attrs = {
        "file": attr.label(allow_single_file = True),
        "variable": attr.string(mandatory = True),
    },
)

# The commit and dirty flag of a build, for the library of a package with a build script:
# Bazel's workspace status under --stamp, the literal `unstamped` otherwise.
BUILD_INFO = select({
    "//bazel:stamped": ["//bazel:build_info_stamped.env"],
    "//conditions:default": ["//bazel:build_info_unstamped.env"],
})

def cargo_package(
        name,
        workspace_deps = [],
        workspace_dev_deps = [],
        run_tests = True,
        data = [],
        test_data = [],
        test_env = {},
        test_tags = []):
    """The targets of the workspace package in this directory, as cargo builds and tests them.

    Args:
        name: the package's name in Cargo.toml.
        workspace_deps: path dependencies on other workspace packages, as Bazel labels.
        workspace_dev_deps: path dev-dependencies on other workspace packages, as Bazel
            labels: given to the unit tests, the doctests and the integration tests, never to
            the library or the binary.
        run_tests: False when the BUILD file runs the unit and integration tests itself
            (xtask's wrappers); it then calls check_integration_tests. Doctests run here.
        data: runtime data of the library, the binary and their tests.
        test_data: runtime data of the unit tests only.
        test_env: environment of the unit tests.
        test_tags: tags of the unit tests.
    """
    unmodelled = native.glob(UNMODELLED, allow_empty = True)
    if unmodelled:
        fail(("{}: cargo builds targets from {}, which cargo_package does not model; extend " +
              "it (bazel/cargo_package.bzl)").format(name, unmodelled))
    has_lib = bool(native.glob(["src/lib.rs"], allow_empty = True))
    has_bin = bool(native.glob(["src/main.rs"], allow_empty = True))
    if not has_lib and not has_bin:
        fail("{}: neither src/lib.rs nor src/main.rs: cargo finds no target".format(name))
    lints = _package_lints()
    crate_name = name.replace("-", "_")
    edition = crate_edition()
    pinned = _pinned_test_tools(name)
    if pinned.env and test_env:
        fail("{}: its tests get the pinned tools' environment, and no test_env".format(name))
    test_env = pinned.env or test_env
    deps = all_crate_deps(normal = True) + workspace_deps
    dev_deps = all_crate_deps(normal_dev = True) + workspace_dev_deps
    proc_macro_deps = all_crate_deps(proc_macro = True)
    has_build_script = bool(native.glob(["build.rs"], allow_empty = True))
    if has_build_script:
        cargo_build_script(
            name = name + "_build_script",
            srcs = ["build.rs"],
            crate_name = "build_script_build",
            pkg_name = name,
            edition = edition,
            deps = all_crate_deps(build = True),
            proc_macro_deps = all_crate_deps(build_proc_macro = True),
            data = ["//:Cargo.lock"],
            build_script_env = {
                "NAMI_BUILD_SYSTEM": "bazel",
                "NAMI_CARGO_LOCK": "$(execpath //:Cargo.lock)",
            },
            lint_config = lints,
        )
        deps = deps + [":" + name + "_build_script"]

        # rules_rust tags the script's binary `manual`, so `//...` would leave it out, and with it
        # the clippy, rustfmt and dylint aspects that cargo's `--all-targets` runs on build.rs.
        native.alias(
            name = name + "_build_script_binary",
            actual = ":" + name + "_build_script_",
        )
    lib = (name + "_lib") if has_bin else name
    if has_lib:
        rust_library(
            name = lib,
            crate_name = crate_name,
            srcs = native.glob(["src/**/*.rs"], exclude = ["src/main.rs"]),
            crate_root = "src/lib.rs",
            edition = edition,
            deps = deps,
            proc_macro_deps = proc_macro_deps,
            data = data,
            rustc_env_files = BUILD_INFO if has_build_script else [],
            stamp = -1 if has_build_script else 0,
            lint_config = lints,
            visibility = ["//visibility:public"],
        )
        if run_tests:
            rust_test(
                name = name + "_unit_test_bin",
                crate = ":" + lib,
                deps = dev_deps,
                data = test_data,
                # It compiles the library's sources again, with the library's rustc_env_files.
                stamp = -1 if has_build_script else 0,
                lint_config = lints,
                tags = [RUN_BY_WRAPPER],
            )
            wrapped_test(
                name + "_unit_test",
                "empty",
                env = test_env,
                needs = pinned.needs,
                data = pinned.data,
                toolchains = pinned.toolchains,
                tags = test_tags,
            )
        _rustdoc(name + "_rustdoc", ":" + lib)
        rust_doc_test(
            name = name + "_doc_test_bin",
            crate = ":" + lib,
            deps = dev_deps,
            tags = ["manual"],
        )

        # No pinned tools: the doc test's runner clears the environment for rustdoc
        # (ADR-20261206-1406), so an env here would reach no doc example (bazel/README.md).
        # taskui and viewer have none that renders; one that did would use the host's driver and
        # fonts, a known limit (bazel/README.md, Known limits).
        wrapped_test(name + "_doc_test", "base")
    if has_bin:
        rust_binary(
            name = name,
            srcs = ["src/main.rs"],
            crate_name = crate_name,
            edition = edition,
            deps = deps + ([":" + lib] if has_lib else []),
            proc_macro_deps = proc_macro_deps,
            data = data,
            lint_config = lints,
            visibility = ["//visibility:public"],
        )
        _rustdoc(name + "_bin_rustdoc", ":" + name)
    if has_bin and run_tests:
        rust_test(
            name = name + "_bin_unit_test_bin",
            crate = ":" + name,
            deps = dev_deps,
            data = test_data,
            lint_config = lints,
            tags = [RUN_BY_WRAPPER],
        )
        wrapped_test(
            name + "_bin_unit_test",
            "empty",
            env = test_env,
            needs = pinned.needs,
            data = pinned.data,
            toolchains = pinned.toolchains,
            tags = test_tags,
        )
    if run_tests:
        # As under nextest, an integration test finds the package's binary in
        # `NEXTEST_BIN_EXE_<name>`, `-` as `_`: here a runfiles path, relative to the directory
        # it runs in.
        variable = "NEXTEST_BIN_EXE_" + name.replace("-", "_")
        binary = {variable: "$(rootpath :{})".format(name)} if has_bin else {}
        for test in integration_test_names():
            rust_test(
                name = test + "_test_bin",
                srcs = ["tests/{}.rs".format(test)],
                crate_name = test,
                edition = edition,
                deps = deps + dev_deps + ([":" + lib] if has_lib else []),
                proc_macro_deps = proc_macro_deps,
                data = data,
                lint_config = lints,
                tags = [RUN_BY_WRAPPER],
            )
            wrapped_test(
                test + "_test",
                "empty",
                env = (pinned.env or {}) | binary,
                needs = pinned.needs,
                data = pinned.data + ([":" + name] if has_bin else []),
                toolchains = pinned.toolchains,
            )
    for example in example_names():
        rust_binary(
            name = example + "_example",
            srcs = ["examples/{}.rs".format(example)],
            crate_name = example.replace("-", "_"),
            edition = edition,
            deps = deps + dev_deps + ([":" + lib] if has_lib else []),
            proc_macro_deps = proc_macro_deps,
            data = data,
            lint_config = lints,
            # `//:determinism` runs the solver's (bazel/checks.bzl).
            visibility = ["//visibility:public"],
        )

    # The manifest, and the text files beside it, such as the solver's determinism.txt, for the
    # targets elsewhere that read them.
    native.exports_files(
        ["Cargo.toml"] + native.glob(["*.txt"], allow_empty = True),
        visibility = ["//visibility:public"],
    )
    all_files()

    # The package's sources, for tests that read them (the style guide quotes the kernels).
    native.filegroup(
        name = "sources",
        srcs = native.glob(["src/**"]),
        visibility = ["//visibility:public"],
    )
    # A renamed test would book one core again without a word. An entry is not caught if no package
    # that calls this macro has its package path, or if it names a target that is no test.
    for label in THREADED_TESTS:
        package, _, test = label.removeprefix("//").partition(":")
        if package == native.package_name() and not native.existing_rule(test):
            fail("THREADED_TESTS names {}, which does not exist".format(label))

def _rustdoc(name, crate):
    """The rustdoc check: the documentation of `crate`, private items included, without a warning.

    `bazel test //...` builds it, so a broken intra-doc link fails the gate (the strict-rust plan,
    task `rustdoc-gate`). The rustdoc lints of the table that the crate's
    manifest names (`_package_lints`) reach rustdoc through its `lint_config`.

    Args:
        name: the target's name.
        crate: the label of the library or binary to document.
    """
    rust_doc(
        name = name,
        crate = crate,
        rustdoc_flags = ["--document-private-items", "-Dwarnings"],
        tags = [RUSTDOC],
    )

def _pinned_test_tools(name):
    """What the unit and integration tests of package `name` load beyond their own files.

    Only the GUI apps' tests, taskui's and viewer's, load something: on Linux, the pinned
    driver and fonts of their env. taskui's get the pinned git too, on both systems.

    Args:
        name: the package's name.

    Returns:
        a struct: the tests' `env` (None for none); `needs`, crate_test.sh's arguments that
        make the test fail before it starts unless the variables of `env` that name a file of
        the tree name a readable one; their `data`; and the `toolchains` that define the make
        variables of `env`.
    """
    if name not in ["taskui", "viewer"]:
        return struct(env = None, needs = [], data = [], toolchains = [])
    _runfiles_dir(
        name = name + "_library_dir",
        file = by_host(TASKUI_LIBRARY, None),
        variable = "TASKUI_LIBRARY_DIR",
    )
    tools = struct(
        env = by_host(TASKUI_TEST_ENV, {}),
        needs = by_host(TASKUI_NEEDS, []),
        # The files that env names, as $(rootpath) needs them, beside the whole tree.
        data = by_host([TASKUI_TREE, TASKUI_LVP_ICD, TASKUI_FONTS_CONF], []),
        toolchains = [":" + name + "_library_dir"],
    )
    return _with_git(tools) if name == "taskui" else tools

def _with_git(tools):
    """`tools`, as `_pinned_test_tools` returns them, and the pinned git.

    Args:
        tools: the struct.

    Returns:
        the struct with `TEST_GIT` in its `env` and git's tree in its `data`.
    """
    marker = "$(rootpath {}//:MARKER)"
    return struct(
        env = tools.env | by_host(
            {TEST_GIT: marker.format(TEST_GIT_LINUX)},
            {TEST_GIT: marker.format(TEST_GIT_MACOS)},
        ),
        needs = tools.needs,
        data = tools.data + by_host(
            [TEST_GIT_LINUX + "//:MARKER", TEST_GIT_LINUX + "//:tree"],
            [TEST_GIT_MACOS + "//:MARKER", TEST_GIT_MACOS + "//:tree"],
        ),
        toolchains = tools.toolchains,
    )

def wrapped_test(name, path, env = {}, needs = [], data = [], toolchains = [], tags = []):
    """The test `name`: bazel/crate_test.sh, running the compiled test `<name>_bin` with `path`.

    Args:
        name: the test's name.
        path: the test's PATH, as crate_test.sh names it: `empty`, or `base` for a doc test.
        env: the test's environment besides PATH.
        needs: crate_test.sh's `--needs` arguments: variables of `env` that name a file.
        data: the test's runtime data besides the compiled test and bazel/hermetic.sh.
        toolchains: targets that define make variables of `env`.
        tags: the test's tags, besides the cores that one of THREADED_TESTS books.
    """
    label = "//{}:{}".format(native.package_name(), name)
    sh_test(
        name = name,
        srcs = ["//bazel:crate_test.sh"],
        args = ["--path", path] + needs + ["--", "$(rootpath :{}_bin)".format(name)],
        data = [":" + name + "_bin", HERMETIC] + data,
        env = env,
        toolchains = toolchains,
        tags = tags + (["cpu:3"] if label in THREADED_TESTS else []),
    )

def all_files(exclude = []):
    """Defines `all_files`: every file of this package and of the packages below it.

    A glob stops at package boundaries, so each subpackage adds its own `all_files`, found with
    `subpackages`: a new package is included without a list to update, and one without an
    `all_files` fails the build. The root BUILD.bazel collects its subpackages the same way, so
    that the tests that read the checkout (tidy, fmt_check) see every file.

    Args:
        exclude: patterns of this package's files to leave out, such as cargo's `target/`.
    """
    package = native.package_name()
    if not package:
        fail("all_files is for a package below the root; the root lists its subpackages itself")

    # Another package's manifest in a subdirectory, which no BUILD.bazel builds. With the root's
    # check_workspace_members, every Cargo.toml is the root's or a package's own.
    nested = native.glob(["*/**/Cargo.toml"], exclude = exclude, allow_empty = True)
    if nested:
        fail("{}: Cargo.toml files in no package of their own: {}; give each a BUILD.bazel".format(
            package,
            nested,
        ))
    below = native.subpackages(include = ["**"], allow_empty = True)
    native.filegroup(
        name = "all_files",
        srcs = native.glob(["**"], exclude = exclude, allow_empty = True) + [
            "//{}/{}:all_files".format(package, subpackage)
            for subpackage in below
        ],
        visibility = ["//visibility:public"],
    )

def integration_test_names():
    """The names of this package's integration tests: the stems of tests/*.rs.

    Returns:
        a list of names.
    """
    return [path.removeprefix("tests/").removesuffix(".rs") for path in native.glob(
        ["tests/*.rs"],
        allow_empty = True,
    )]

def example_names():
    """The names of this package's examples: the stems of examples/*.rs.

    Returns:
        a list of names.
    """
    return [path.removeprefix("examples/").removesuffix(".rs") for path in native.glob(
        ["examples/*.rs"],
        allow_empty = True,
    )]

def check_integration_tests(names):
    """Fails unless `names` are exactly the package's integration tests, as cargo finds them.

    Args:
        names: the tests the BUILD file runs.
    """
    found = sorted(integration_test_names())
    if sorted(names) != found:
        fail("tests/ holds {}, the BUILD file runs {}: run each test cargo runs".format(
            found,
            sorted(names),
        ))

def check_workspace_members(exclude):
    """Fails if a Cargo.toml below the root lies in no Bazel package. Call it from the root.

    A glob stops at package boundaries, so a Cargo.toml that the root package's glob sees has no
    BUILD.bazel in its directory or above it below the root. Every package below the root calls
    `all_files`, which fails on a Cargo.toml below the package's own. Together, every workspace
    member, whatever `members` pattern adds it, has a BUILD.bazel of its own: found, not listed.

    Args:
        exclude: what a checkout holds that is not checked in, such as cargo's `target/`.
    """
    orphans = native.glob(["**/Cargo.toml"], exclude = ["Cargo.toml"] + exclude, allow_empty = True)
    if orphans:
        fail("Cargo.toml files in no Bazel package: {}; add a BUILD.bazel with cargo_package".format(
            orphans,
        ))
