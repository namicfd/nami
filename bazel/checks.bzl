"""Checks of the checkout that run an xtask command over declared data: tidy's parts."""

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
