"""`deb_tree`: pinned Ubuntu packages, unpacked into one tree, for tests that run or load them.

Each package is a `.deb` from a snapshot of the Ubuntu archive, checked by its sha256. Bazel
unpacks the `.deb` (an `ar` archive) and then its `data.tar.*` into `root/`, as dpkg would install
it below `/`, without running any of its scripts. Every library a program loads beyond glibc is a
package of its own in the list: nothing is resolved from the host.

The repository exposes `:tree`, the files of `root/` that `include` and `exclude` select, each
of which is also a target of its own, such as `:root/usr/share/fonts/...`, and `:MARKER`, a marker
file beside `root/`, whose runfiles path the test wrappers take to find the tree
(bazel/hermetic.sh). The globs leave out what a test never reads, such as documentation, and the
absolute links a package ships into `/etc`, which would point into the host.

`files` writes configuration files of the rule's own below `root/`, beside the packages' files,
such as a `fonts.conf` whose font directory is relative to it: a path into the tree that no
file outside the repository has to name.

`conda_tree`: the same tree, `:tree` and `:MARKER`, from conda packages, for the macOS jobs,
where no Ubuntu package runs. Each is a `.conda` file of a channel, checked by its sha256: a zip
archive, whose `pkg-*.tar.zst` Bazel unpacks into `root/`, as conda would install it below the
environment's prefix, without the prefix's rewriting or any script. The programs are left as
built: conda-forge's find their libraries through an `@rpath` relative to themselves, such as
`@loader_path/../lib`, so every library that the tree's programs load beyond the system's must be
a package of the list; `include` keeps out programs that load any other.

`deb_c_toolchain`: the C toolchain of the build and of a test that links, from such packages.
gcc and binutils, with every library they load beyond glibc, go into `root/`; the C library
that a link reads, glibc's own shared objects included, and any other library that a crate links,
into `sysroot/`, apart, so that the programs' LD_LIBRARY_PATH (bazel/c_tool.sh) never holds a glibc
that differs from the host's loader. `bin/<tool>` are copies of bazel/c_tool.sh, the tool paths of
`:cc_toolchain`.
"""

def _unpack(rctx, packages, output):
    """Downloads `packages` from the rule's snapshot and unpacks each into `output`."""
    snapshot = rctx.attr.snapshot
    if not snapshot.startswith("https://") or not snapshot.endswith("/"):
        fail("{}: snapshot must be an https URL ending in /".format(rctx.attr.name))
    if not packages:
        fail("{}: no packages for {}/".format(rctx.attr.name, output))
    for package, pin in packages.items():
        if len(pin) != 2:
            fail("{}: {} needs [pool path, sha256], got {}".format(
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
            fail("{}: {} holds {} data archives, not one".format(
                rctx.attr.name,
                package,
                len(data),
            ))
        rctx.extract(archive = data[0], output = output)
        rctx.delete(unpacked)
    rctx.delete("debs")

def _deb_tree_impl(rctx):
    _unpack(rctx, rctx.attr.packages, "root")
    for path, content in rctx.attr.files.items():
        if path.startswith("/") or ".." in path.split("/"):
            fail("deb_tree {}: files writes below root/, not to {}".format(rctx.attr.name, path))
        if rctx.path("root/" + path).exists:
            fail("deb_tree {}: a package already ships {}".format(rctx.attr.name, path))
        rctx.file("root/" + path, content, executable = False)
    _write_tree(rctx)

def _write_tree(rctx):
    """Writes the MARKER file and the BUILD file of deb_tree's or conda_tree's root/."""

    # macOS's default file system ignores case: names that differ only by case are one path there.
    marker = "MARKER"
    for entry in rctx.path(".").readdir():
        if entry.basename.lower() == marker.lower():
            fail("{}: the marker {} and {} are one path where the file system ignores case".format(
                rctx.attr.name,
                marker,
                entry.basename,
            ))
    rctx.file(marker, "The pinned packages' files are in root/, beside this file.\n")
    rctx.file("BUILD.bazel", """\
TREE = glob({include}, exclude = {exclude})

exports_files(["MARKER"] + TREE)

filegroup(
    name = "tree",
    srcs = ["MARKER"] + TREE,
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

def _conda_tree_impl(rctx):
    name = rctx.attr.name
    channel = rctx.attr.channel
    if not channel.startswith("https://") or not channel.endswith("/"):
        fail("conda_tree {}: channel must be an https URL ending in /".format(name))
    if not rctx.attr.packages:
        fail("conda_tree {}: no packages".format(name))
    for package, pin in rctx.attr.packages.items():
        if len(pin) != 2 or not pin[0].endswith(".conda"):
            fail("conda_tree {}: {} needs [.conda path, sha256], got {}".format(name, package, pin))
        path, sha256 = pin
        unpacked = "conda/" + package
        rctx.download_and_extract(
            url = channel + path,
            sha256 = sha256,
            type = "zip",
            output = unpacked,
        )
        archives = [
            entry
            for entry in rctx.path(unpacked).readdir()
            if entry.basename.startswith("pkg-") and entry.basename.endswith(".tar.zst")
        ]
        if len(archives) != 1:
            fail("conda_tree {}: {} holds {} pkg archives, not one".format(
                name,
                package,
                len(archives),
            ))
        rctx.extract(archive = archives[0], output = "root")
    rctx.delete("conda")
    _write_tree(rctx)

conda_tree = repository_rule(
    implementation = _conda_tree_impl,
    attrs = {
        "channel": attr.string(
            doc = "The channel's URL, such as https://conda.anaconda.org/conda-forge/.",
            mandatory = True,
        ),
        "exclude": attr.string_list(doc = "Glob patterns below root/ to leave out."),
        "include": attr.string_list(
            doc = "Glob patterns below root/ that the tree holds.",
            mandatory = True,
        ),
        "packages": attr.string_list_dict(
            doc = "Each package's path below the channel, such as osx-arm64/<file>.conda, " +
                  "and its sha256.",
            mandatory = True,
        ),
    },
    doc = "Pinned conda packages, unpacked into one tree below root/.",
)

# The tools of deb_c_toolchain: each is a copy of bazel/c_tool.sh, as bin/<name>.
_C_TOOLS = ["ar", "cpp", "gcc", "ld", "nm", "objcopy", "objdump", "strip"]

# What a C toolchain's actions never read: documentation, and the packages' /etc.
_C_UNREAD = ["{}/etc/**", "{}/usr/share/**"]

_C_TOOLCHAIN_BUILD = """\
load("@rules_cc//cc/private/toolchain:unix_cc_toolchain_config.bzl", "cc_toolchain_config")
load("@rules_cc//cc/toolchains:cc_toolchain.bzl", "cc_toolchain")

package(default_visibility = ["//visibility:public"])

exports_files(["bin/gcc"])

# The tools and every file they read, headers included.
filegroup(
    name = "all_files",
    srcs = glob(["bin/**", "root/**", "sysroot/**"], exclude = {unread}),
)

# What a link reads: no headers.
filegroup(
    name = "linker_files",
    srcs = glob(
        ["bin/**", "root/**", "sysroot/**"],
        exclude = {unread} + ["root/usr/include/**", "sysroot/usr/include/**"],
    ),
)

filegroup(name = "empty")

cc_toolchain_config(
    name = "config",
    abi_libc_version = "glibc_2.39",
    abi_version = "gcc-13",
    compiler = "gcc",
    cpu = "k8",
    host_system_name = "x86_64-linux-gnu",
    target_libc = "glibc_2.39",
    target_system_name = "x86_64-linux-gnu",
    toolchain_identifier = "nami-gcc-13",
    cxx_builtin_include_directories = [
        "%package(//root/usr/lib/gcc/x86_64-linux-gnu/13/include)%",
        "%package(//sysroot/usr/include)%",
    ],
    tool_paths = {tool_paths},
    compile_flags = ["-fstack-protector", "-Wall", "-fno-omit-frame-pointer"],
    opt_compile_flags = ["-g0", "-O2", "-DNDEBUG", "-ffunction-sections", "-fdata-sections"],
    dbg_compile_flags = ["-g"],
    link_flags = ["-Wl,-no-as-needed", "-Wl,-z,relro,-z,now", "-pass-exit-codes"],
    link_libs = ["-Wl,--push-state,-as-needed", "-lm", "-Wl,--pop-state"],
    opt_link_flags = ["-Wl,--gc-sections"],
    unfiltered_compile_flags = [
        "-fno-canonical-system-headers",
        "-Wno-builtin-macro-redefined",
        "-D__DATE__=\\"redacted\\"",
        "-D__TIMESTAMP__=\\"redacted\\"",
        "-D__TIME__=\\"redacted\\"",
    ],
)

cc_toolchain(
    name = "cc_toolchain",
    all_files = ":all_files",
    ar_files = ":linker_files",
    as_files = ":all_files",
    compiler_files = ":all_files",
    dwp_files = ":empty",
    linker_files = ":linker_files",
    objcopy_files = ":linker_files",
    strip_files = ":linker_files",
    supports_param_files = 1,
    toolchain_config = ":config",
)
"""

def _deb_c_toolchain_impl(rctx):
    _unpack(rctx, rctx.attr.packages, "root")

    # The tools load root/'s libraries first (bazel/c_tool.sh): a glibc there would not match
    # the host's loader, which runs them.
    for glibc in ["root/usr/lib/x86_64-linux-gnu/libc.so.6", "root/usr/lib64/ld-linux-x86-64.so.2"]:
        if rctx.path(glibc).exists:
            fail("{}: a package of root/ ships glibc's {}; it belongs in sysroot_packages".format(
                rctx.attr.name,
                glibc,
            ))
    _unpack(rctx, rctx.attr.sysroot_packages, "sysroot")

    # Ubuntu 24.04's /lib and /lib64 are links into /usr, which libc6-dev's linker scripts
    # (libc.so, libm.so) name: below the sysroot, as on an installed system.
    for directory in ["lib", "lib64"]:
        if rctx.path("sysroot/" + directory).exists:
            fail("{}: a package ships sysroot/{}".format(rctx.attr.name, directory))
        rctx.symlink("sysroot/usr/" + directory, "sysroot/" + directory)
    tool = rctx.read(rctx.attr._tool)
    for name in _C_TOOLS:
        rctx.file("bin/" + name, tool, executable = True)
    unread = [
        pattern.format(directory)
        for directory in ["root", "sysroot"]
        for pattern in _C_UNREAD
    ]
    rctx.file("BUILD.bazel", _C_TOOLCHAIN_BUILD.format(
        unread = repr(unread),
        tool_paths = repr({name: "bin/" + name for name in _C_TOOLS}),
    ))

deb_c_toolchain = repository_rule(
    implementation = _deb_c_toolchain_impl,
    attrs = {
        "packages": attr.string_list_dict(
            doc = "The compiler's and the linker's packages and the libraries they load " +
                  "beyond glibc, unpacked into root/: each package's pool path and sha256.",
            mandatory = True,
        ),
        "snapshot": attr.string(
            doc = "The snapshot's URL, such as https://snapshot.ubuntu.com/ubuntu/<time>/.",
            mandatory = True,
        ),
        "sysroot_packages": attr.string_list_dict(
            doc = "The packages that a link reads, unpacked into sysroot/: the C library's, " +
                  "glibc's own included, and those of the other libraries that crates link: " +
                  "each package's pool path and sha256.",
            mandatory = True,
        ),
        "_tool": attr.label(default = Label("//bazel:c_tool.sh")),
    },
    doc = "A C toolchain of pinned Ubuntu packages for x86_64 Linux: bin/<tool>, root/ and " +
          "sysroot/, and `:cc_toolchain`, which //bazel:c_toolchain makes a toolchain.",
)
