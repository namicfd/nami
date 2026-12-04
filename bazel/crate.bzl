"""One macro per workspace crate: its library, unit tests and doctests, as cargo builds them."""

load("@rules_rust//rust:defs.bzl", "rust_doc_test", "rust_library", "rust_test")

LINTS = "//:workspace_lints"

def nami_crate(name, crate_name = None, deps = [], data = [], test_data = [], test_env = {}, test_tags = [], doc_test = True, **kwargs):
    """A workspace library crate: `name`, `name_unit_test` and `name_doc_test`.

    Args:
        name: the cargo package name.
        crate_name: the Rust crate name; `name` with `-` as `_` by default.
        deps: the library's dependencies.
        data: runtime data of the library and its tests.
        test_data: runtime data of the unit tests only.
        test_env: environment of the unit tests.
        test_tags: tags of the unit tests.
        doc_test: whether the crate has doctests to run.
        **kwargs: passed to the library.
    """
    crate_name = crate_name or name.replace("-", "_")
    rust_library(
        name = name,
        crate_name = crate_name,
        srcs = native.glob(["src/**/*.rs"]),
        crate_root = "src/lib.rs",
        edition = "2024",
        deps = deps,
        data = data,
        lint_config = LINTS,
        visibility = ["//visibility:public"],
        **kwargs
    )
    rust_test(
        name = name + "_unit_test",
        crate = ":" + name,
        data = test_data,
        env = test_env,
        lint_config = LINTS,
        tags = test_tags,
    )
    if doc_test:
        rust_doc_test(
            name = name + "_doc_test",
            crate = ":" + name,
        )
