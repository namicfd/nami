"""`deb_tree`: pinned Ubuntu packages, unpacked into one tree, for tests that run or load them.

Each package is a `.deb` from a snapshot of the Ubuntu archive, checked by its sha256. Bazel
unpacks the `.deb` (an `ar` archive) and then its `data.tar.*` into `root/`, as dpkg would install
it below `/`, without running any of its scripts. Every library a program loads beyond glibc is a
package of its own in the list: nothing is resolved from the host.

The repository exposes `:tree`, the files of `root/` that `include` and `exclude` select, each
of which is also a target of its own, such as `:root/usr/share/fonts/...`, and `:ROOT`, a marker
file beside `root/`, whose runfiles path the test wrappers take to find the tree
(bazel/hermetic.sh). The globs leave out what a test never reads, such as documentation, and the
absolute links a package ships into `/etc`, which would point into the host.

`files` writes configuration files of the rule's own below `root/`, beside the packages' files,
such as a `fonts.conf` whose font directory is relative to it: a path into the tree that no
file outside the repository has to name.
"""

def _deb_tree_impl(rctx):
    snapshot = rctx.attr.snapshot
    if not snapshot.startswith("https://") or not snapshot.endswith("/"):
        fail("deb_tree {}: snapshot must be an https URL ending in /".format(rctx.attr.name))
    if not rctx.attr.packages:
        fail("deb_tree {}: no packages".format(rctx.attr.name))
    for package, pin in rctx.attr.packages.items():
        if len(pin) != 2:
            fail("deb_tree {}: {} needs [pool path, sha256], got {}".format(
                rctx.attr.name,
                package,
                pin,
            ))
        pool, sha256 = pin
        unpacked = "debs/" + package
        rctx.download_and_extract(
            url = snapshot + pool,
            sha256 = sha256,
            type = "deb",
            output = unpacked,
        )
        data = [
            entry
            for entry in rctx.path(unpacked).readdir()
            if entry.basename.startswith("data.tar")
        ]
        if len(data) != 1:
            fail("deb_tree {}: {} holds {} data archives, not one".format(
                rctx.attr.name,
                package,
                len(data),
            ))
        rctx.extract(archive = data[0], output = "root")
        rctx.delete(unpacked)
    rctx.delete("debs")
    for path, content in rctx.attr.files.items():
        if path.startswith("/") or ".." in path.split("/"):
            fail("deb_tree {}: files writes below root/, not to {}".format(rctx.attr.name, path))
        if rctx.path("root/" + path).exists:
            fail("deb_tree {}: a package already ships {}".format(rctx.attr.name, path))
        rctx.file("root/" + path, content, executable = False)
    rctx.file("ROOT", "The pinned packages' files are in root/, beside this file.\n")
    rctx.file("BUILD.bazel", """\
TREE = glob({include}, exclude = {exclude})

exports_files(["ROOT"] + TREE)

filegroup(
    name = "tree",
    srcs = ["ROOT"] + TREE,
    visibility = ["//visibility:public"],
)
""".format(
        include = repr(["root/" + pattern for pattern in rctx.attr.include]),
        exclude = repr(["root/" + pattern for pattern in rctx.attr.exclude]),
    ))

deb_tree = repository_rule(
    implementation = _deb_tree_impl,
    attrs = {
        "exclude": attr.string_list(doc = "Glob patterns below root/ to leave out."),
        "files": attr.string_dict(
            doc = "Files of the rule's own to write below root/: each path and its content.",
        ),
        "include": attr.string_list(
            doc = "Glob patterns below root/ that the tree holds.",
            mandatory = True,
        ),
        "packages": attr.string_list_dict(
            doc = "Each package's pool path below the snapshot, and its sha256.",
            mandatory = True,
        ),
        "snapshot": attr.string(
            doc = "The snapshot's URL, such as https://snapshot.ubuntu.com/ubuntu/<time>/.",
            mandatory = True,
        ),
    },
    doc = "Pinned Ubuntu packages, unpacked into one tree below root/.",
)
