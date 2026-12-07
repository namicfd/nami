//! The style guide's kernel template is the row kernel, and the pencil kernel is gone (ADR-0043).
//!
//! `update_pencil`, the 1D kernel over a pencil, gave way to `update_row`, the row kernel of the
//! 3D data model, in `crates/kernels/src/update.rs`. The guide's template, which agents copy for
//! a new kernel, must show the row kernel, and neither the guide nor the kernels may name the
//! pencil kernel. `style_guide_examples` checks that the excerpt equals its source; this test
//! checks which function the template shows.

use std::fs;
use std::path::{Path, PathBuf};

/// The style guide, relative to the root.
const STYLE_GUIDE: &str = "docs/TIGER_STYLE.md";
/// The sources of the kernels, relative to the root.
const KERNELS_SOURCE: &str = "crates/kernels/src";
/// The opening fence of the guide's kernel template.
const TEMPLATE_FENCE: &str = "```rust excerpt=crates/kernels/src/update.rs";
/// The kernel that the row kernel replaced.
const PENCIL_KERNEL: &str = "update_pencil";
/// The start of the row kernel's signature.
const ROW_KERNEL: &str = "pub fn update_row<";
/// The most files and directories the walk of the kernels' sources visits.
const WALK_ENTRIES_MAX: u32 = 10_000;

/// The text of the file at `path`.
fn read(path: &Path) -> String {
    let text = fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    assert!(!text.is_empty(), "{} is empty", path.display());
    text
}

/// The `.rs` files under `directory`, at any depth, sorted, from a walk of at most
/// [`WALK_ENTRIES_MAX`] entries.
fn rust_files(directory: &Path) -> Vec<PathBuf> {
    assert!(directory.is_dir(), "{} is a directory", directory.display());
    let mut pending = vec![directory.to_path_buf()];
    let mut files = Vec::new();
    for _ in 0..WALK_ENTRIES_MAX {
        let Some(next) = pending.pop() else {
            break;
        };
        let is_rust = next.extension().is_some_and(|extension| extension == "rs");
        match (next.is_dir(), is_rust) {
            (true, _) => {
                let entries = fs::read_dir(&next)
                    .unwrap_or_else(|error| panic!("cannot list {}: {error}", next.display()));
                for entry in entries {
                    let found = entry.unwrap_or_else(|error| panic!("cannot list: {error}"));
                    pending.push(found.path());
                }
            }
            (false, true) => files.push(next),
            (false, false) => {}
        }
    }
    assert!(pending.is_empty(), "{} holds too many entries", directory.display());
    files.sort();
    assert!(!files.is_empty(), "{} holds Rust files", directory.display());
    files
}

/// The lines of the guide's kernel template, without its fences: the block that opens with
/// [`TEMPLATE_FENCE`], which must open exactly one block.
fn template(guide: &str) -> Vec<&str> {
    let openers = guide.lines().filter(|line| line.trim_start() == TEMPLATE_FENCE).count();
    assert_eq!(openers, 1, "{STYLE_GUIDE} has one kernel template, `{TEMPLATE_FENCE}`");
    let mut lines = guide.lines().skip_while(|line| line.trim_start() != TEMPLATE_FENCE).skip(1);
    let body: Vec<&str> = lines.by_ref().take_while(|line| line.trim_start() != "```").collect();
    assert!(!body.is_empty(), "the kernel template of {STYLE_GUIDE} holds code");
    body
}

// Goal: the guide's kernel template shows the row kernel, and the pencil kernel is gone from the
// kernels and the guide, so a no-op fails: with `update_pencil` still defined, or a template that
// still shows it, the test fails. Method: the template's lines are searched for the row kernel's
// signature, and every Rust file under the kernels' sources and the guide for the old name.
#[test]
fn update_pencil_is_gone_and_the_template_calls_the_row_kernel() {
    let root = xtask::workspace_root();
    let guide = read(&root.join(STYLE_GUIDE));
    let shown = template(&guide);
    let shows_row_kernel = shown.iter().any(|line| line.trim_start().starts_with(ROW_KERNEL));
    assert!(shows_row_kernel, "the kernel template of {STYLE_GUIDE} shows `{ROW_KERNEL}`");
    assert!(!guide.contains(PENCIL_KERNEL), "{STYLE_GUIDE} still names `{PENCIL_KERNEL}`");
    for file in rust_files(&root.join(KERNELS_SOURCE)) {
        let names = read(&file).contains(PENCIL_KERNEL);
        assert!(!names, "{} still names `{PENCIL_KERNEL}`", file.display());
    }
}

// Goal: the template reader returns the lines of the kernel template's block, indented as in a
// list item, and nothing past its closing fence, not the next block's code.
#[test]
fn template_is_the_block_of_the_excerpt_of_update_rs() {
    let guide =
        format!("text\n\n  {TEMPLATE_FENCE}\n  {ROW_KERNEL}C>()\n  ```\n\n```rust\nb\n```\n");
    assert_eq!(template(&guide), [format!("  {ROW_KERNEL}C>()")]);
}

// Goal: a guide without a kernel template is refused, not read as one that shows nothing.
#[test]
#[should_panic(expected = "has one kernel template")]
fn a_guide_without_a_template_is_refused() {
    let shown = template("```rust\na\n```\n");
    unreachable!("template must panic, not return {shown:?}");
}

// Goal: a guide with two kernel templates is refused, so the check cannot pass on one while
// agents copy the other.
#[test]
#[should_panic(expected = "has one kernel template")]
fn a_guide_with_two_templates_is_refused() {
    let guide = format!("{TEMPLATE_FENCE}\na\n```\n{TEMPLATE_FENCE}\nb\n```\n");
    let shown = template(&guide);
    unreachable!("template must panic, not return {shown:?}");
}
