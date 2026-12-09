"""`crate_sources`: what cargo deny reads, fetched and computed once per Cargo.lock and manifests.

cargo deny reads the workspace's `cargo metadata` and the top-level files of each package's
source, where it looks for licenses. This rule fetches every package of `Cargo.lock` and runs
`cargo metadata` over a copy of the workspace's manifests, once per `metadata` entry, with no
network: cargo reads the packages from what this rule fetched.

- A crates.io package is downloaded by the checksum that `Cargo.lock` records, so Bazel's
  repository cache keeps it and its integrity is the lockfile's. The packages form a cargo
  directory source that replaces crates.io.
- A git package's repository is fetched by host `git` at the commit `Cargo.lock` pins, depth 1,
  into a local bare repository that replaces the original. git checks every object against the
  commit's hash, so integrity is again the lockfile's. Not cached across fetches: a fetch of
  this repository refetches it (a few seconds).

The JSON's absolute paths into this repository become `@@CRATE_SOURCES@@`; the test puts its
runfiles path back. The copy of the workspace holds the manifests and an empty `src/lib.rs` per
member: cargo needs a target to load a package, and no target changes the package graph that
cargo deny checks. So an edit to a source file reruns no deny test; an edit to a manifest or
the lockfile refetches this repository and reruns them.
"""

REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"

PLACEHOLDER = "@@CRATE_SOURCES@@"

def _lock_packages(lockfile):
    """The fields of each package of a Cargo.lock's text that has a source, as dicts."""
    packages = []
    for block in lockfile.split("[[package]]")[1:]:
        fields = {}
        for line in block.strip().split("\n"):
            if " = \"" in line:
                key, value = line.split(" = \"", 1)
                fields[key.strip()] = value.rstrip("\"")
        if "source" in fields:
            packages.append(fields)
    if not packages:
        fail("Cargo.lock lists no package from a registry or git: is it a Cargo.lock?")
    return packages

def _fetch_registry(rctx, packages):
    """Downloads each crates.io package, all at once, and unpacks it into vendor/."""
    pending = []
    for package in packages:
        directory = "{}-{}".format(package["name"], package["version"])
        if "checksum" not in package:
            fail("{} has no checksum in Cargo.lock".format(directory))
        pending.append(rctx.download(
            url = "https://static.crates.io/crates/{}/{}.crate".format(package["name"], directory),
            output = "crates/{}.tar.gz".format(directory),
            sha256 = package["checksum"],
            block = False,
        ))
    for download in pending:
        download.wait()
    for package in packages:
        directory = "{}-{}".format(package["name"], package["version"])
        archive = "crates/{}.tar.gz".format(directory)
        rctx.extract(archive, output = "vendor/" + directory, strip_prefix = directory)
        rctx.delete(archive)

        # A directory source names each package's checksum; with no file listed, cargo checks
        # none of the files.
        rctx.file(
            "vendor/{}/.cargo-checksum.json".format(directory),
            json.encode({"files": {}, "package": package["checksum"]}),
        )

def _git(rctx, arguments):
    result = rctx.execute(["git"] + arguments)
    if result.return_code != 0:
        fail("git {} failed:\n{}".format(" ".join(arguments), result.stderr))

# The name of the local bare repository of the git source <n>, under git/. No real URL's last
# segment is likely to be it, so cargo's clones of these repositories are told apart by name.
_LOCAL_REPOSITORY = "nami-vendored-{}"

def _fetch_git(rctx, sources):
    """Fetches each git source's pinned commit into git/nami-vendored-<n>.git; returns the cargo
    config."""
    config = []
    for index, source in enumerate(sorted(sources)):
        # git+<url>?rev=<rev>#<commit>
        location, commit = source.removeprefix("git+").split("#")
        url, query = location.split("?")
        if not query.startswith("rev="):
            fail("{}: only git dependencies pinned with `rev` are supported".format(source))
        repository = "git/{}.git".format(_LOCAL_REPOSITORY.format(index))
        _git(rctx, ["init", "--quiet", "--bare", repository])
        _git(rctx, ["-C", repository, "fetch", "--quiet", "--depth", "1", url, commit])
        _git(rctx, ["-C", repository, "update-ref", "refs/heads/pinned", commit])
        # From a URL that is not GitHub's, cargo fetches every branch and HEAD, not the commit
        # by its id, so HEAD must name a branch that exists: the pinned one.
        _git(rctx, ["-C", repository, "symbolic-ref", "HEAD", "refs/heads/pinned"])
        config += [
            "[source.\"{}\"]".format(location),
            "git = \"{}\"".format(url),
            query.replace("=", " = \"", 1) + "\"",
            "replace-with = \"git-{}\"".format(index),
            "[source.git-{}]".format(index),
            "git = \"file://{}\"".format(rctx.path(repository)),
            query.replace("=", " = \"", 1) + "\"",
        ]
    return config

def _workspace_copy(rctx, git_config):
    """Copies the manifests and the lockfile into ws/, with a stub target per member."""
    rctx.file("ws/Cargo.lock", rctx.read(rctx.attr.lockfile))
    for manifest in rctx.attr.manifests:
        relative = manifest.package + "/" + manifest.name if manifest.package else manifest.name
        rctx.file("ws/" + relative, rctx.read(manifest))
        if manifest.package:
            rctx.file("ws/{}/src/lib.rs".format(manifest.package), "")
    rctx.file("ws/.cargo/config.toml", "\n".join([
        "[source.crates-io]",
        "replace-with = \"vendored\"",
        "[source.vendored]",
        "directory = \"{}\"".format(rctx.path("vendor")),
    ] + git_config + [
        # Fetch the local git repositories with git, which reads shallow repositories.
        "[net]",
        "git-fetch-with-cli = true",
        "",
    ]))

def _top_level_files(rctx, metadata, root):
    """The files directly in each package's directory, relative to `root`."""
    files = []
    for package in json.decode(metadata)["packages"]:
        directory = rctx.path(package["manifest_path"]).dirname
        for entry in directory.readdir():
            if not entry.is_dir:
                files.append(str(entry).removeprefix(root + "/"))
    return files

def _check_offline(rctx, git_count, name):
    """Fails unless cargo used only this repository's sources, judged by what it left behind.

    A crates.io index in cargo_home/registry means cargo read crates.io. Each clone in
    cargo_home/git/db, and each checkout in cargo_home/git/checkouts, is named after its URL's
    last segment and a hash: `nami-vendored-<n>-<hash>` for this rule's
    git/nami-vendored-<n>.git, `zed-<hash>` and the like for a remote. The whole name before the
    last `-` must be a local repository's. Cargo clones a dependency's submodules into its
    checkout, from their own URLs, so a checkout that holds a `.gitmodules` fails too. Cargo's
    output is not read: its colours, quiet mode and wording vary with the user's configuration.
    """
    if rctx.path("cargo_home/registry/index").exists:
        fail("cargo metadata for {} read crates.io's index, not ws/'s sources".format(name))
    local = [_LOCAL_REPOSITORY.format(index) for index in range(git_count)]
    remote = []
    submodules = []
    for kind in ["db", "checkouts"]:
        directory = rctx.path("cargo_home/git/" + kind)
        entries = directory.readdir() if directory.exists else []
        for entry in entries:
            if entry.basename.rpartition("-")[0] not in local:
                remote.append("{}/{}".format(kind, entry.basename))
            for revision in entry.readdir() if kind == "checkouts" else []:
                if revision.get_child(".gitmodules").exists:
                    submodules.append("checkouts/{}/{}".format(entry.basename, revision.basename))
    if remote:
        message = "cargo metadata for {} cloned {} from the network, not from ws/'s sources"
        fail(message.format(name, ", ".join(remote)))
    if submodules:
        message = "cargo metadata for {} checked out {}, which hold submodules from the network"
        fail(message.format(name, ", ".join(submodules)))

def _crate_sources_impl(rctx):
    packages = _lock_packages(rctx.read(rctx.attr.lockfile))
    _fetch_registry(rctx, [package for package in packages if package["source"] == REGISTRY])
    git_sources = {p["source"]: True for p in packages if p["source"].startswith("git+")}
    _workspace_copy(rctx, _fetch_git(rctx, git_sources.keys()))
    root = str(rctx.path("."))
    names = []
    files = {}
    for name, arguments in rctx.attr.metadata.items():
        # Not --offline, which forbids fetching from the local git repositories as well. The
        # sources are all local, so cargo uses no network. Cargo reads its configuration from
        # the directory it runs in and that directory's parents, not from the manifest's, so
        # it runs in ws/ to read ws/.cargo/config.toml, which replaces the sources.
        result = rctx.execute(
            [rctx.path(rctx.attr.cargo), "metadata", "--format-version", "1", "--locked",
             "--manifest-path", arguments[0]] + arguments[1:],
            environment = {"CARGO_HOME": root + "/cargo_home", "RUSTC": str(rctx.path(rctx.attr.rustc))},
            working_directory = "ws",
        )
        if result.return_code != 0:
            fail("cargo metadata for {} failed:\n{}".format(name, result.stderr))
        _check_offline(rctx, len(git_sources), name)
        rctx.file(name + ".json", result.stdout.replace(root, PLACEHOLDER))
        names.append(name + ".json")
        files.update({file: True for file in _top_level_files(rctx, result.stdout, root)})
    rctx.file("BUILD.bazel", "\n".join([
        "package(default_visibility = [\"//visibility:public\"])",
        "",
        "exports_files({})".format(json.encode(names)),
        "",
        "# The files directly in each package's directory, where cargo deny looks for licenses.",
        "filegroup(name = \"top_level_files\", srcs = {})".format(json.encode(sorted(files))),
        "",
        "# The copy of the workspace: cargo deny takes a manifest beside the metadata.",
        "filegroup(name = \"workspace\", srcs = glob([\"ws/**\"]))",
        "",
    ]))

crate_sources = repository_rule(
    implementation = _crate_sources_impl,
    attrs = {
        "cargo": attr.label(allow_single_file = True, mandatory = True),
        "lockfile": attr.label(allow_single_file = True, mandatory = True),
        "manifests": attr.label_list(allow_files = True, mandatory = True),
        "metadata": attr.string_list_dict(
            mandatory = True,
            doc = "Name of each metadata file: the manifest below the root, then cargo flags.",
        ),
        "rustc": attr.label(allow_single_file = True, mandatory = True),
    },
    doc = "Every package of a Cargo.lock, and the workspace's cargo metadata.",
)
