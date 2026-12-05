"""Zed's repository layout for gpui_apple's build script (MODULE.bazel, its annotation).

gpui_apple's build script reads five of gpui's sources at `../gpui/src/` from its
CARGO_MANIFEST_DIR, as in Zed's repository, where both crates sit side by side. Bazel fetches
each crate into a repository of its own, so that path does not exist. This rule copies the files
the script reads into one directory, in that layout: `gpui/src/` and `gpui_apple/src/`. The
annotation points the script's CARGO_MANIFEST_DIR at `gpui_apple/` in it. No source changes:
the files are the fetched crates' own.
"""

def _zed_layout_impl(ctx):
    tree = ctx.actions.declare_directory(ctx.label.name)
    gpui = ctx.files.gpui
    gpui_apple = ctx.files.gpui_apple
    if not gpui or not gpui_apple:
        fail("zed_layout needs gpui's and gpui_apple's files")
    args = ctx.actions.args()
    args.add(tree.path)
    args.add(len(gpui))
    args.add_all(gpui)
    args.add_all(gpui_apple)
    ctx.actions.run_shell(
        outputs = [tree],
        inputs = gpui + gpui_apple,
        arguments = [args],
        # $1 the directory, $2 the number of gpui's files, then gpui's and gpui_apple's files.
        command = """
set -eu
tree="$1"
count="$2"
shift 2
mkdir -p "$tree/gpui/src" "$tree/gpui_apple/src"
index=0
for file in "$@"; do
  if [ "$index" -lt "$count" ]; then
    cp "$file" "$tree/gpui/src/"
  else
    cp "$file" "$tree/gpui_apple/src/"
  fi
  index=$((index + 1))
done
""",
        mnemonic = "ZedLayout",
        progress_message = "Laying out gpui's sources for gpui_apple's build script",
    )
    return [DefaultInfo(files = depset([tree]))]

zed_layout = rule(
    implementation = _zed_layout_impl,
    attrs = {
        "gpui": attr.label_list(
            allow_files = True,
            doc = "The files of gpui's `src/` that the build script reads.",
        ),
        "gpui_apple": attr.label_list(
            allow_files = True,
            doc = "The files of gpui_apple's `src/` that the build script reads.",
        ),
    },
)
