//! Bazel's test wrappers, `bazel/xtask_test.sh` and `bazel/checkout_test.sh`, run with only
//! programs of the base that `docs/exec-plans/active/hermetic-bazel/plan.md` defines: each copies
//! the declared data of a fake runfiles tree into `$TEST_TMPDIR/checkout`, dereferenced and with
//! the files' modes and modification times, leaves out its binaries (the test and xtask binaries
//! for `xtask_test.sh`, the tool for `checkout_test.sh`), and runs the test or the tool there.
//!
//! The wrappers also run on macOS, whose bash 3.2 and BSD tools they keep to, but this test links
//! the base from Ubuntu's `/usr/bin`, so it runs only on Linux; the macOS Bazel gate runs the
//! wrappers there.
#![cfg(target_os = "linux")]

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};
use std::{env, fs, process};

/// Programs of the base (coreutils, findutils, grep, sed and bash) that a shell script commonly
/// runs. `cpio` is not one of them.
const BASE: &[&str] = &[
    "basename", "bash", "cat", "chmod", "cp", "cut", "date", "dirname", "env", "false", "find",
    "grep", "head", "id", "ln", "ls", "mkdir", "mktemp", "mv", "readlink", "realpath", "rm",
    "rmdir", "sed", "sleep", "sort", "tail", "tee", "touch", "tr", "true", "uname", "uniq", "wc",
    "xargs",
];

/// Where the base programs are linked from: Ubuntu's merged `/usr`.
const BASE_DIRECTORY: &str = "/usr/bin";

/// The fake test binary that `xtask_test.sh` runs: it lists one test, and the test records where
/// it ran.
const FAKE_TEST: &str = r#"#!/usr/bin/env bash
if [[ "$1" == --list ]]; then
  echo "copies: test"
else
  printf '%s\n' "$PWD" > "$TEST_TMPDIR/ran-in"
  echo "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
fi
"#;

/// The fake xtask binary: it records where it ran and its arguments.
const FAKE_XTASK: &str = r#"#!/usr/bin/env bash
printf '%s %s\n' "$PWD" "$*" > "$TEST_TMPDIR/ran-in"
"#;

/// The fake test and xtask binaries, relative to the runfiles.
const TEST_BINARY: &str = "xtask/fake_test";
const XTASK_BINARY: &str = "xtask/xtask";

/// The declared data of the fake runfiles tree. Bazel's runfiles are symlinks: `linked/data.txt`
/// links to a file and `tree` to a directory outside the tree, whose `tree/deep` is read-only.
const DECLARED: &[&str] = &[
    "Cargo.toml",
    "bazel/run.sh",
    "docs/a file.md",
    "docs/read-only.md",
    "linked/data.txt",
    "tree/deep/file.txt",
    "tree/deep/other.txt",
    "xtask/Cargo.toml",
];

/// Every file of the fake tree has this modification time, long past.
const MODIFIED_SECONDS: u64 = 1_000_000_000;

/// The most directories a walk of a scratch tree visits.
const WALK_DIRECTORIES_MAX: u32 = 64;

// Goal: both wrappers copy every declared file, dereferenced and with its mode and time, and run
// the fake test in the copy, with no program on `PATH` but links to the base programs.
#[test]
fn the_wrappers_copy_with_only_the_base_programs() {
    let scratch = env::temp_dir().join(format!("nami-bazel-hermetic-{}", process::id()));
    remove(&scratch);
    let fake = Fake {
        runfiles: fake_runfiles(&scratch),
        path: base_programs(&scratch.join("base")),
        scratch: scratch.clone(),
    };

    let (output, test_tmpdir) = fake.run("xtask_test.sh", &[TEST_BINARY, XTASK_BINARY]);
    assert!(output.contains("test result: ok. 1 passed; 0 failed"), "the fake test ran: {output}");
    let test_copy = test_tmpdir.join("checkout");
    assert_copied(&fake.runfiles, &test_copy, DECLARED);
    let test_ran_in = fs::read_to_string(test_tmpdir.join("ran-in")).expect("the fake test ran");
    assert_eq!(test_ran_in.trim_end(), test_copy.to_string_lossy(), "the test runs in the copy");

    let tool_arguments = [XTASK_BINARY, "tidy", "--part", "sources"];
    let (_output, tool_tmpdir) = fake.run("checkout_test.sh", &tool_arguments);
    // `checkout_test.sh` leaves out only the tool it runs.
    let mut declared = DECLARED.to_vec();
    declared.push(TEST_BINARY);
    let tool_copy = tool_tmpdir.join("checkout");
    assert_copied(&fake.runfiles, &tool_copy, &declared);
    let tool_ran_in = fs::read_to_string(tool_tmpdir.join("ran-in")).expect("the fake tool ran");
    let expected = format!("{} tidy --part sources", tool_copy.display());
    assert_eq!(tool_ran_in.trim_end(), expected, "the tool runs in the copy, with its arguments");
    remove(&scratch);
}

/// The fake runfiles tree and the base programs, below a scratch directory.
struct Fake {
    /// The scratch directory that holds everything.
    scratch: PathBuf,
    /// The runfiles tree, where a wrapper starts.
    runfiles: PathBuf,
    /// The directory of links to the base programs: the wrapper's whole `PATH`.
    path: PathBuf,
}

impl Fake {
    /// Runs `bazel/<wrapper>` in the runfiles with `arguments`, the base programs as the only
    /// `PATH`, a fresh `TEST_TMPDIR` and nothing else in its environment. Returns its output and
    /// its `TEST_TMPDIR`.
    fn run(&self, wrapper: &str, arguments: &[&str]) -> (String, PathBuf) {
        let test_tmpdir = self.scratch.join(wrapper);
        assert!(!test_tmpdir.exists(), "each wrapper runs once, in a fresh TEST_TMPDIR");
        fs::create_dir_all(&test_tmpdir).expect("the scratch directory is writable");
        let script = xtask::workspace_root().join("bazel").join(wrapper);
        let output = Command::new(&script)
            .args(arguments)
            .current_dir(&self.runfiles)
            .env_clear()
            .env("PATH", &self.path)
            .env("TEST_TMPDIR", &test_tmpdir)
            .output()
            .expect("the wrapper starts");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{} failed: {stdout}{stderr}", script.display());
        (format!("{stdout}{stderr}"), test_tmpdir)
    }
}

/// A fake runfiles tree below `scratch`: the declared data, partly behind symlinks, and the two
/// binaries.
fn fake_runfiles(scratch: &Path) -> PathBuf {
    let runfiles = scratch.join("runfiles");
    let outside = scratch.join("outside");
    for relative in ["Cargo.toml", "xtask/Cargo.toml"] {
        write(&runfiles.join(relative), relative, 0o644);
    }
    // A mode that the usual umask, 022 or 002, would change: only a copy that keeps it passes.
    write(&runfiles.join("docs/a file.md"), "docs/a file.md", 0o666);
    write(&runfiles.join("bazel/run.sh"), "bazel/run.sh", 0o755);
    write(&runfiles.join("docs/read-only.md"), "docs/read-only.md", 0o444);
    write(&runfiles.join(TEST_BINARY), FAKE_TEST, 0o755);
    write(&runfiles.join(XTASK_BINARY), FAKE_XTASK, 0o755);
    write(&outside.join("data.txt"), "linked/data.txt", 0o644);
    // Two files: a copy that gave a directory its read-only mode would refuse the second.
    for relative in ["tree/deep/file.txt", "tree/deep/other.txt"] {
        write(&outside.join(relative), relative, 0o644);
    }
    fs::set_permissions(outside.join("tree/deep"), fs::Permissions::from_mode(0o555))
        .expect("the directory's mode can be set");
    fs::create_dir_all(runfiles.join("linked")).expect("the scratch directory is writable");
    symlink(outside.join("data.txt"), runfiles.join("linked/data.txt")).expect("a file link");
    symlink(outside.join("tree"), runfiles.join("tree")).expect("a directory link");
    assert!(fs::symlink_metadata(runfiles.join("tree")).expect("tree").is_symlink(), "a link");
    assert_eq!(files_below(&runfiles).len(), DECLARED.len() + 2, "the data and the two binaries");
    runfiles
}

/// Writes `contents` to `path` with the fixed modification time, then gives it `mode`.
fn write(path: &Path, contents: &str, mode: u32) {
    let parent = path.parent().expect("a file below the scratch directory");
    fs::create_dir_all(parent).expect("the scratch directory is writable");
    fs::write(path, contents).expect("the scratch file is writable");
    let file = fs::File::options().write(true).open(path).expect("the scratch file opens");
    file.set_modified(modified()).expect("the modification time can be set");
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("the mode can be set");
    assert_eq!(fs::read_to_string(path).expect("written"), contents, "{}", path.display());
}

/// The fixed modification time of every file of the fake tree.
fn modified() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(MODIFIED_SECONDS)
}

/// A directory of links to the base programs, for `PATH`.
fn base_programs(directory: &Path) -> PathBuf {
    fs::create_dir_all(directory).expect("the scratch directory is writable");
    for program in BASE {
        let target = Path::new(BASE_DIRECTORY).join(program);
        assert!(target.is_file(), "{} is a base program; the host lacks it", target.display());
        symlink(&target, directory.join(program)).expect("a link to a base program");
    }
    assert!(!directory.join("cpio").exists(), "cpio is not in the base");
    directory.to_path_buf()
}

/// Asserts that `checkout` holds exactly the files `expected`, each a regular file with the
/// contents and mode of its runfile and the fixed modification time.
fn assert_copied(runfiles: &Path, checkout: &Path, expected: &[&str]) {
    let mut wanted: Vec<String> = expected.iter().map(|relative| (*relative).to_owned()).collect();
    wanted.sort();
    assert_eq!(files_below(checkout), wanted, "the copy holds the declared data only");
    for relative in expected {
        let copy = checkout.join(relative);
        // No part of the path is a link, a directory link such as `tree` included.
        for part in Path::new(relative).ancestors().filter(|part| !part.as_os_str().is_empty()) {
            let entry = fs::symlink_metadata(checkout.join(part)).expect("the copied path exists");
            assert!(!entry.is_symlink(), "{} is copied, not linked", part.display());
        }
        let metadata = fs::symlink_metadata(&copy).expect("the copied file exists");
        assert!(metadata.is_file(), "{relative} is copied as a regular file");
        let source = fs::metadata(runfiles.join(relative)).expect("the runfile exists");
        let mode = |file: &fs::Metadata| file.permissions().mode() & 0o7777;
        assert_eq!(mode(&metadata), mode(&source), "{relative} keeps its mode");
        let time = metadata.modified().expect("a modification time");
        assert_eq!(time, modified(), "{relative} keeps its modification time");
        let contents = fs::read(&copy).expect("the copy is readable");
        assert_eq!(contents, fs::read(runfiles.join(relative)).expect("readable"), "{relative}");
    }
}

/// The files below `root`, symlinks followed, as sorted relative paths.
fn files_below(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let mut directories = vec![root.to_path_buf()];
    for _ in 0..WALK_DIRECTORIES_MAX {
        let Some(directory) = directories.pop() else { break };
        for entry in fs::read_dir(&directory).expect("the directory is readable") {
            let path = entry.expect("the entry is readable").path();
            if path.is_dir() {
                directories.push(path);
            } else {
                let relative = path.strip_prefix(root).expect("below the root");
                files.push(relative.to_string_lossy().into_owned());
            }
        }
    }
    assert!(
        directories.is_empty(),
        "{} has more than {WALK_DIRECTORIES_MAX} directories",
        root.display()
    );
    files.sort();
    files
}

/// Removes `directory` and everything below it, read-only directories included.
fn remove(directory: &Path) {
    if !directory.exists() {
        return;
    }
    let status = Command::new("chmod").arg("-R").arg("u+w").arg(directory).status();
    assert!(status.expect("chmod starts").success(), "{} is made writable", directory.display());
    fs::remove_dir_all(directory).expect("the scratch directory is removable");
    assert!(!directory.exists(), "{} is removed", directory.display());
}
