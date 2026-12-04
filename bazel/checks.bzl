"""Checks of the checkout as tests: tidy's parts and cargo deny."""

load("@rules_shell//shell:sh_test.bzl", "sh_test")

def checkout_test(name, data, args, size = "small"):
    """Runs `xtask <args>` in a copied tree that holds only `data`.

    Args:
        name: the test's name.
        data: the files of the checkout the command reads, the root markers included.
        args: the xtask command and its arguments.
        size: Bazel's test size.
    """
    sh_test(
        name = name,
        size = size,
        srcs = ["//bazel:checkout_test.sh"],
        args = ["$(rootpath //xtask:xtask)"] + args,
        data = ["//xtask:xtask"] + data,
    )

def tidy_test(name, part, data):
    """Runs `cargo xtask tidy --part <part>` over `data`, the files that part reads.

    Args:
        name: the test's name.
        part: the tidy part: sources, documents or references.
        data: the files the part reads (traced; bazel/README.md says how).
    """
    checkout_test(name = name, data = data, args = ["tidy", "--part", part])

def deny_test(name, metadata, manifest, config):
    """Runs `cargo deny --offline check` on a graph of crate_sources, with `config`.

    Args:
        name: the test's name.
        metadata: the graph: a metadata file of @crate_sources.
        manifest: the graph's root manifest, below the workspace.
        config: the deny.toml to check against.
    """
    sh_test(
        name = name,
        size = "small",
        srcs = ["//bazel/deny:deny_test.sh"],
        args = [
            "$(rootpath @cargo_deny//:cargo-deny)",
            "$(rootpath {})".format(metadata),
            "$(rootpath {})".format(config),
            "$(rootpath @advisory_db//:README.md)",
            manifest,
        ],
        data = [
            config,
            metadata,
            "@advisory_db",
            "@advisory_db//:README.md",
            "@cargo_deny//:cargo-deny",
            "@crate_sources//:top_level_files",
            "@crate_sources//:workspace",
        ],
    )
