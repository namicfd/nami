"""Checks of the checkout as tests: tidy's parts and cargo deny."""

load("@rules_shell//shell:sh_test.bzl", "sh_test")
load(":xtask.bzl", "RUSTUP_ENV")

def checkout_test(name, data, args, size = "small", rustup = False):
    """Runs `xtask <args>` in a copied tree that holds only `data`.

    Args:
        name: the test's name.
        data: the files of the checkout the command reads, the root markers included.
        args: the xtask command and its arguments.
        size: Bazel's test size.
        rustup: whether the command runs rustup's tools from PATH: not hermetic, since the
            toolchains rustup has installed are no declared input.
    """
    sh_test(
        name = name,
        size = size,
        srcs = ["//bazel:checkout_test.sh"],
        args = ["$(rootpath //xtask:xtask)"] + args,
        data = ["//xtask:xtask"] + data,
        env_inherit = RUSTUP_ENV if rustup else [],
        tags = ["rustup", "no-remote"] if rustup else [],
    )

def tidy_test(name, part, data):
    """Runs `cargo xtask tidy --part <part>` over `data`, the files that part reads.

    Args:
        name: the test's name.
        part: the tidy part: sources, documents or references.
        data: the files the part reads (traced; bazel/README.md says how).
    """
    checkout_test(name = name, data = data, args = ["tidy", "--part", part])

def fmt_test(name, data):
    """Runs `cargo xtask fmt --check` over `data`, as `just fmt-check`: the workspace, `lints/`
    and its UI cases, with the rustfmt of the nightly that `lints/rust-toolchain.toml` pins.

    Args:
        name: the test's name.
        data: the files the formatter reads: every Rust source and manifest, and the pins.
    """
    checkout_test(name = name, data = data, args = ["fmt", "--check"], rustup = True)

def deny_test(name, metadata, manifest, config):
    """Runs `cargo deny --offline check bans licenses sources` on a graph of crate_sources.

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
        # The release binary for the platform: Linux's, or the macOS jobs'.
        args = select({
            "@platforms//os:macos": ["$(rootpath @cargo_deny_macos//:cargo-deny)"],
            "//conditions:default": ["$(rootpath @cargo_deny//:cargo-deny)"],
        }) + [
            "$(rootpath {})".format(metadata),
            "$(rootpath {})".format(config),
            manifest,
        ],
        data = select({
            "@platforms//os:macos": ["@cargo_deny_macos//:cargo-deny"],
            "//conditions:default": ["@cargo_deny//:cargo-deny"],
        }) + [
            config,
            metadata,
            "@crate_sources//:top_level_files",
            "@crate_sources//:workspace",
        ],
    )
