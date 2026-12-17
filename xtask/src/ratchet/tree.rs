//! The two trees the ratchet compares, and the scratch copy it plants violations in.
//!
//! A tree is a directory of files, compared by content. Version control is not consulted for
//! the files: the base is a `git worktree` in CI, the head a checkout, and the tests use plain
//! directories. The walk does not enter `.git`, the directories that `.gitignore` ignores at the
//! root (build output, Bazel's convenience links, Claude Code's worktrees) or nested
//! checkouts, so a file committed anywhere else is seen. Git is asked only about what sits at one
//! of those root names, other than a `.git` that is no link. A symbolic link that the tree's own
//! index holds, or that git cannot show to be untracked, is listed, and one that git reports
//! untracked is skipped. A directory or file there is refused when the index holds it or a path
//! below it, such as a force-added `target/x.rs`, since no step judges it: a refused directory is
//! not entered, and a refused file's bytes count only in the fingerprint. Otherwise it is skipped
//! as build output.
//!
//! **Refused names.** Every path is keyed by text, and a name that is not valid UTF-8 by its
//! bytes, escaped (`\xff`), so it has no lossy text two names could share. An escaped key is
//! printable ASCII with a `\`, so a valid name could still spell it. The ratchet refuses the
//! forms that can take part in such a clash wherever it vouches for the content, so that one key
//! always means one file in every tree it judges:
//! - a name that is not valid UTF-8, anywhere;
//! - a rule path ([`super::scope::is_rule_path`]) whose name holds a `\` or a character outside
//!   printable ASCII, in the base as in the head;
//! - a key that two names map to.

use std::collections::{BTreeMap, BTreeSet, btree_map};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::{env, fs, io};

use crate::dylint;
use crate::dylint::FNV_OFFSET;

/// Paths below the root that the walk never enters or lists as files: version control, build
/// output, Bazel's convenience links (`.bazel/`, `--symlink_prefix` in `.bazelrc`), and
/// Claude Code's worktrees (`.claude/worktrees/`: other checkouts). Git ignores them at the root:
/// `.git` by design, and the others
/// through `.gitignore`, as directories only. A
/// symbolic link at one is listed when git tracks it or cannot say ([`index_at`]), and
/// skipped otherwise; a directory or file at one other than `.git` is refused when git tracks
/// it or a path below it, and skipped otherwise. A scratch copy holds none of them but the
/// `.git` that [`Scratch::checkout_of`] makes.
const SKIPPED_AT_ROOT: [&str; 5] =
    [".git", ".bazel", ".claude/worktrees", "target", "lints/target"];

/// Upper bound on the directories one walk visits (`TIGER_STYLE.md`, Put a limit on
/// everything).
const DIRECTORIES_MAX: u32 = 100_000;

/// What sits at a path: a regular file with its bytes, a symbolic link with its target, or a
/// path the ratchet refuses to name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// A regular file.
    File(Vec<u8>),
    /// A symbolic link, which is never followed.
    Link(PathBuf),
    /// A path in one of the refused forms of the module docs, with why and the bytes of the
    /// file if it is one. A name that is not valid UTF-8 is keyed by its bytes, escaped, so
    /// that no lossy text stands for it. It is never read, copied or compared as a changed path;
    /// the judge refuses the head that holds it ([`refused`]).
    Refused {
        /// Why the path is refused, which [`refused`] reports with the path.
        why: String,
        /// The file's bytes; empty for a directory or a link, which is not entered. For a key
        /// that two names map to, the bytes of both, the smaller first, each after its length,
        /// so that the fingerprint counts every byte whatever order the directory lists them
        /// in, and no other pair gives the same content.
        content: Vec<u8>,
    },
}

/// Every file and link below `root`, by path relative to `root`, with `/` as separator.
///
/// A name in a refused form (module docs) is refused, keyed by its escaped bytes if it is not valid
/// UTF-8, and so is a key that two names map to, whatever order the directory lists them in. A
/// refused directory is not entered.
///
/// # Errors
///
/// Returns an error if a directory or file cannot be read.
pub fn entries(root: &Path) -> io::Result<BTreeMap<String, Entry>> {
    assert!(root.is_dir(), "a tree is a directory: {}", root.display());
    let mut walk = Walk { found: BTreeMap::new(), pending: vec![PathBuf::new()] };
    for _ in 0..DIRECTORIES_MAX {
        let Some(directory) = walk.pending.pop() else {
            return Ok(walk.found);
        };
        for entry in fs::read_dir(root.join(&directory))? {
            visit(root, &directory, &entry?, &mut walk)?;
        }
    }
    panic!("more than {DIRECTORIES_MAX} directories below {}", root.display());
}

/// What a walk of a tree found so far, and the directories it has still to walk.
struct Walk {
    /// Every entry found so far, by key.
    found: BTreeMap<String, Entry>,
    /// The directories to walk, relative to the root.
    pending: Vec<PathBuf>,
}

/// Records one directory entry below `root`, in `directory`, into `walk.found`, or queues it
/// in `walk.pending` if it is a directory to walk.
///
/// # Errors
///
/// Returns an error if the entry cannot be read.
fn visit(root: &Path, directory: &Path, entry: &fs::DirEntry, walk: &mut Walk) -> io::Result<()> {
    let Walk { found, pending } = walk;
    let relative = directory.join(entry.file_name());
    let kind = entry.file_type()?;
    let (key, named) = key_of(&relative);
    if SKIPPED_AT_ROOT.iter().any(|skipped| relative == Path::new(skipped)) {
        return visit_skipped(root, &relative, entry, found);
    }
    let refusal =
        if named { refused_rule_name(&key) } else { Some("is not valid UTF-8".to_owned()) };
    if let Some(why) = refusal {
        let content = if kind.is_file() { fs::read(entry.path())? } else { Vec::new() };
        insert(found, key, Entry::Refused { why, content });
    } else if kind.is_symlink() {
        insert(found, key, Entry::Link(fs::read_link(entry.path())?));
    } else if kind.is_dir() && !is_skipped(root, &relative) {
        pending.push(relative);
    } else if !kind.is_dir() {
        insert(found, key, Entry::File(fs::read(entry.path())?));
    } else {
        // A skipped directory, such as build output: nothing below it is read.
    }
    Ok(())
}

/// Records what sits at `relative`, a name of [`SKIPPED_AT_ROOT`], into `found`, if anything.
///
/// A worktree's `.git` is a file, and is skipped like the directory, with no git asked: git
/// never indexes a path in `.git`, so it has nothing to say there. A
/// symbolic link is listed like any other link if git tracks it or cannot say, so that a
/// committed one is refused with the head; one that git reports untracked, such as a local
/// `target` that points at a shared build directory, is skipped like the directory it stands
/// for. A directory or file is refused if git tracks it or a path below it, with a reason that
/// names the first such path, since no step judges what is committed there: a refused directory
/// is not entered, and a refused file's bytes count only in the fingerprint. One that git
/// reports untracked, or cannot answer for, is build output and skipped.
///
/// # Errors
///
/// Returns an error if the entry cannot be read or git cannot be started.
fn visit_skipped(
    root: &Path,
    relative: &Path,
    entry: &fs::DirEntry,
    found: &mut BTreeMap<String, Entry>,
) -> io::Result<()> {
    let kind = entry.file_type()?;
    let (key, _) = key_of(relative);
    assert!(
        SKIPPED_AT_ROOT.iter().any(|skipped| relative == Path::new(skipped)),
        "only a skipped name at the root is visited here: {}",
        relative.display()
    );
    if relative == Path::new(".git") && !kind.is_symlink() {
        return Ok(());
    }
    match (kind.is_symlink(), index_at(root, relative)?) {
        (true, Index::Untracked) | (false, Index::Untracked | Index::Unknown) => {}
        (true, Index::Unknown | Index::Tracked(_)) => {
            insert(found, key, Entry::Link(fs::read_link(entry.path())?));
        }
        (false, Index::Tracked(path)) => {
            assert!(
                Path::new(&path).starts_with(relative),
                "git lists `{path}`, a path at or below {}",
                relative.display()
            );
            let why = format!("is build output the ratchet never judges, yet git tracks `{path}`");
            let content = if kind.is_file() { fs::read(entry.path())? } else { Vec::new() };
            insert(found, key, Entry::Refused { why, content });
        }
    }
    Ok(())
}

/// What the judge asks the author to do about `path`, which the head refuses ([`refused`]).
///
/// A name of [`SKIPPED_AT_ROOT`] is refused only for what git tracks there, which leaves the
/// index; any other path is refused for its name, which changes.
#[must_use]
pub fn remedy(path: &str) -> String {
    assert!(!path.is_empty(), "a refused path has a name");
    let build_output = SKIPPED_AT_ROOT.contains(&path);
    let remedy = if build_output {
        format!(
            "the ratchet never judges build output; take it out of git's index with `git rm -r \
             --cached -- {path}`, and keep build output out of commits"
        )
    } else {
        "the ratchet cannot name it soundly; rename it to printable ASCII without `\\`".to_owned()
    };
    assert!(
        !build_output || remedy.contains(&format!("-- {path}`")),
        "the remedy for build output names its path: {remedy}"
    );
    remedy
}

/// Why the rule path `key`, a valid UTF-8 name, is refused, if it is: a `\` or a character
/// outside printable ASCII in it. An escaped key is printable ASCII with a `\`, so a valid name
/// without one never spells it, and the blunter rule leaves no other text to doubt. Names outside
/// the rule paths are left as they are: no reader opens them by their key, and a clash there is
/// refused in the head and dropped by [`changed_paths`].
fn refused_rule_name(key: &str) -> Option<String> {
    assert!(!key.is_empty(), "a key names a path below the root");
    assert!(!key.starts_with('/'), "a key is relative to the root: {key}");
    let plain = key.chars().all(|character| matches!(character, ' '..='~') && character != '\\');
    if plain || !super::scope::is_rule_path(key) {
        return None;
    }
    Some(
        "is a rule path whose name holds a `\\` or a character outside printable ASCII, as an \
         escaped name does"
            .to_owned(),
    )
}

/// Why a key that two names map to is refused, before the key.
const CLASH: &str = "is the key of two names";

/// Records `entry` at `key`; a key that is already taken is refused, whichever came first,
/// with the bytes of both entries, each after its length as 8 bytes, little-endian, so that no
/// other pair of contents gives the same bytes. At most two names share a key, one that is
/// valid UTF-8 and one that is not, since the escape is one to one and a valid name is its own
/// key.
fn insert(found: &mut BTreeMap<String, Entry>, key: String, entry: Entry) {
    match found.entry(key) {
        btree_map::Entry::Vacant(vacant) => {
            let _inserted = vacant.insert(entry);
        }
        btree_map::Entry::Occupied(mut taken) => {
            let third = matches!(taken.get(), Entry::Refused { why, .. } if why.starts_with(CLASH));
            assert!(!third, "at most two names share the key `{}`", taken.key());
            let why = format!("{CLASH}, `{}`", taken.key());
            let mut both = [bytes_of(taken.get()), bytes_of(&entry)];
            both.sort();
            let mut content = Vec::new();
            for part in both {
                let length = u64::try_from(part.len()).expect("a file's length fits in 64 bits");
                content.extend_from_slice(&length.to_le_bytes());
                content.extend_from_slice(&part);
            }
            let _replaced = taken.insert(Entry::Refused { why, content });
        }
    }
}

/// The bytes an entry holds: a file's content, a link's target, or a refused path's content.
fn bytes_of(entry: &Entry) -> Vec<u8> {
    match entry {
        Entry::File(bytes) | Entry::Refused { content: bytes, .. } => bytes.clone(),
        Entry::Link(target) => target.as_os_str().as_encoded_bytes().to_vec(),
    }
}

/// The paths below `root` that the ratchet refuses ([`Entry::Refused`]), with why. Sorted.
///
/// # Errors
///
/// Returns an error if the tree cannot be read.
pub fn refused(root: &Path) -> io::Result<Vec<(String, String)>> {
    let found = entries(root)?
        .into_iter()
        .filter_map(|(path, entry)| match entry {
            Entry::Refused { why, .. } => Some((path, why)),
            Entry::File(_) | Entry::Link(_) => None,
        })
        .collect();
    Ok(found)
}

/// The paths that `base` refuses ([`Entry::Refused`]) and `head` does not hold with the same
/// entry, with why the base refuses them. Sorted.
///
/// [`changed_paths`] drops every refused key, so a refused path that the head deletes or
/// changes is no changed path; this lists it instead, so that its removal is judged like its
/// addition was.
///
/// # Errors
///
/// Returns an error if either tree cannot be read.
pub fn refused_and_changed(base: &Path, head: &Path) -> io::Result<Vec<(String, String)>> {
    let before = entries(base)?;
    let after = entries(head)?;
    let found: Vec<(String, String)> = before
        .iter()
        .filter(|(path, entry)| after.get(*path) != Some(*entry))
        .filter_map(|(path, entry)| match entry {
            Entry::Refused { why, .. } => Some((path.clone(), why.clone())),
            Entry::File(_) | Entry::Link(_) => None,
        })
        .collect();
    for (path, _) in &found {
        let refused = matches!(before.get(path), Some(Entry::Refused { .. }));
        assert!(refused, "the base refuses `{path}`");
        assert_ne!(after.get(path), before.get(path), "the head removes or changes `{path}`");
    }
    Ok(found)
}

/// The paths whose entry differs between the two trees: changed, added or removed.
///
/// They are sorted. Refused paths are never among them: no reader can open them by their key. A key
/// that either tree refuses is dropped from both, so that a file the other tree holds under it is
/// not compared against nothing; the judge refuses the head instead.
///
/// # Errors
///
/// Returns an error if either tree cannot be read.
pub fn changed_paths(base: &Path, head: &Path) -> io::Result<Vec<String>> {
    let mut before = entries(base)?;
    let mut after = entries(head)?;
    let refused: BTreeSet<String> = before
        .iter()
        .chain(after.iter())
        .filter(|(_, entry)| matches!(entry, Entry::Refused { .. }))
        .map(|(key, _)| key.clone())
        .collect();
    before.retain(|key, _| !refused.contains(key));
    after.retain(|key, _| !refused.contains(key));
    let paths: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    let changed: Vec<String> =
        paths.into_iter().filter(|path| before.get(*path) != after.get(*path)).cloned().collect();
    assert!(
        changed.iter().all(|path| !path.is_empty() && !path.starts_with('/')),
        "every changed path is relative to the root"
    );
    assert!(
        changed.windows(2).all(|pair| matches!(pair, [first, second] if first < second)),
        "the changed paths are sorted and unique"
    );
    Ok(changed)
}

/// A fingerprint of the tree below `root`, and its symbolic links, sorted.
///
/// The fingerprint is FNV-1a over each entry in order: its path, a kind byte (0 for a file, 1 for
/// a link, 2 for a refused entry), what it stands for (the content, the link's target, or the
/// reason and the content), and a `0xFF` terminator. The observer records the fingerprint of the
/// head it ran on, and the judge compares it with that of the head it reads, so that both saw
/// the same files.
///
/// # Errors
///
/// Returns an error if the tree cannot be read.
pub fn fingerprint(root: &Path) -> io::Result<(String, Vec<String>)> {
    let mut hash = FNV_OFFSET;
    let mut links = Vec::new();
    for (path, entry) in entries(root)? {
        hash = dylint::fnv1a(hash, path.as_bytes());
        match entry {
            Entry::File(bytes) => {
                hash = dylint::fnv1a(hash, &[0]);
                hash = dylint::fnv1a(hash, &bytes);
            }
            Entry::Link(target) => {
                hash = dylint::fnv1a(hash, &[1]);
                hash = dylint::fnv1a(hash, target.as_os_str().as_encoded_bytes());
                links.push(path);
            }
            Entry::Refused { why, content } => {
                hash = dylint::fnv1a(hash, &[2]);
                hash = dylint::fnv1a(hash, why.as_bytes());
                hash = dylint::fnv1a(hash, &content);
            }
        }
        hash = dylint::fnv1a(hash, &[0xFF]);
    }
    Ok((format!("{hash:016x}"), links))
}

/// A path relative to the root, spelled with `/` whatever the platform, and whether every part
/// is valid UTF-8. A part that is not is spelled by its bytes, escaped (`\xff`), never by a
/// lossy replacement that two names could share.
fn key_of(relative: &Path) -> (String, bool) {
    let mut named = true;
    let parts: Vec<String> = relative
        .components()
        .map(|part| {
            if let Some(text) = part.as_os_str().to_str() {
                return text.to_owned();
            }
            named = false;
            part.as_os_str().as_encoded_bytes().escape_ascii().to_string()
        })
        .collect();
    assert!(!parts.is_empty(), "a path below the root has a part");
    (parts.join("/"), named)
}

/// Variables that would point git at another repository, work tree or index than `root`'s, or
/// change how a pathspec matches.
const GIT_VARIABLES: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_LITERAL_PATHSPECS",
    "GIT_GLOB_PATHSPECS",
    "GIT_NOGLOB_PATHSPECS",
    "GIT_ICASE_PATHSPECS",
];

/// The prefix of the variables that git reads. [`Scratch::checkout_of`] withholds every
/// variable that starts with it from git: besides [`GIT_VARIABLES`], those that pass on
/// configuration (`GIT_CONFIG_COUNT` with its keys and values, `GIT_CONFIG_PARAMETERS`) or a
/// template, and those that put objects or refs outside the copy (`GIT_OBJECT_DIRECTORY`,
/// `GIT_ALTERNATE_OBJECT_DIRECTORIES`, `GIT_COMMON_DIR`).
const GIT_PREFIX: &str = "GIT_";

/// What git runs with when it makes a scratch copy a checkout ([`Scratch::checkout_of`]), once
/// every variable of [`GIT_PREFIX`] is withheld: no configuration and no attributes file of
/// the user's or the system's, so no hook, signing, encoding or line-ending conversion of theirs
/// applies, only the tree's own `.gitattributes`; and a fixed author and committer at a fixed
/// date, so the commit is the same on every machine for the same tree, including a CI runner
/// that has no git identity.
const SCRATCH_GIT_ENVIRONMENT: [(&str, &str); 12] = [
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_ATTR_NOSYSTEM", "1"),
    ("GIT_CONFIG_COUNT", "1"),
    ("GIT_CONFIG_KEY_0", "core.attributesFile"),
    ("GIT_CONFIG_VALUE_0", "/dev/null"),
    ("GIT_AUTHOR_NAME", "nami ratchet"),
    ("GIT_AUTHOR_EMAIL", "ratchet@nami.invalid"),
    ("GIT_AUTHOR_DATE", "@946684800 +0000"),
    ("GIT_COMMITTER_NAME", "nami ratchet"),
    ("GIT_COMMITTER_EMAIL", "ratchet@nami.invalid"),
    ("GIT_COMMITTER_DATE", "@946684800 +0000"),
];

/// The git commands that make a scratch copy a checkout of what it holds: a repository at its
/// root, made from no template, so it holds no hook, with SHA-1 object names, whatever a git's
/// default, and one commit of every file, ignored ones too, since the copy holds only what the
/// tree it copies holds.
const SCRATCH_GIT_STEPS: [&[&str]; 3] = [
    &["init", "--quiet", "--template=", "--object-format=sha1"],
    &["add", "--all", "--force"],
    &["commit", "--quiet", "--no-verify", "--allow-empty", "--message", "The scratch copy"],
];

/// What git's index at a tree's root holds at a path ([`index_at`]).
#[derive(Debug, PartialEq, Eq)]
enum Index {
    /// Git cannot say: the tree holds no `.git`, or git fails on it.
    Unknown,
    /// The index holds neither the path nor a path below it.
    Untracked,
    /// The index holds the path or a path below it: the first that git lists, as text, with a
    /// path that is not valid UTF-8 spelled whole by its bytes, escaped (`\xff`).
    Tracked(String),
}

/// Whether git's index at `root` holds `relative` or a path below it, or git cannot say: a link
/// that cannot be shown to be untracked is listed, never skipped unseen. Git is asked only
/// when `root` holds a `.git`, and is given that `.git` and `root` as its repository and work
/// tree, so it never searches for a repository: it answers from the tree's own one, never from
/// one above it. For any other tree, or when git fails (a `.git` that is no repository), it
/// cannot say. Run only for what sits at a name of [`SKIPPED_AT_ROOT`], so a walk with none
/// runs no git. Every tree the ratchet judges in CI is a fresh git checkout, whose index is
/// its commit, so git can say, and only a committed path is tracked there.
///
/// # Errors
///
/// Returns an error if `root/.git` cannot be examined or git cannot be started.
fn index_at(root: &Path, relative: &Path) -> io::Result<Index> {
    assert!(is_plain_relative(relative), "git is asked about a path inside the tree");
    if !root.join(".git").try_exists()? {
        return Ok(Index::Unknown);
    }
    let mut command = super::command("git", root);
    for variable in GIT_VARIABLES {
        let _withheld = command.env_remove(variable);
    }
    let _command =
        command.args(["--git-dir=.git", "--work-tree=.", "ls-files", "-z", "--"]).arg(relative);
    let output = command.output()?;
    if !output.status.success() {
        return Ok(Index::Unknown);
    }
    let first = output.stdout.split(|byte| *byte == 0).next().unwrap_or_default();
    assert!(
        output.stdout.is_empty()
            || (output.stdout.ends_with(&[0])
                && first.starts_with(relative.as_os_str().as_encoded_bytes())),
        "git lists only the path it is asked about, or paths below it: {}",
        relative.display()
    );
    if output.stdout.is_empty() {
        return Ok(Index::Untracked);
    }
    let text =
        str::from_utf8(first).map_or_else(|_| first.escape_ascii().to_string(), str::to_owned);
    Ok(Index::Tracked(text))
}

/// True for a directory the walk does not enter besides [`SKIPPED_AT_ROOT`]: another checkout
/// nested inside the tree, such as a Claude Code worktree.
fn is_skipped(root: &Path, relative: &Path) -> bool {
    root.join(relative).join(".git").exists()
}

/// True for a relative path made of plain names only: no root, no `.` and no `..`, so that a
/// path read from a fixture cannot leave the tree it is planted in.
#[must_use]
pub fn is_plain_relative(path: &Path) -> bool {
    let mut components = path.components().peekable();
    components.peek().is_some() && components.all(|part| matches!(part, Component::Normal(_)))
}

/// A scratch copy of a tree, so that nothing the ratchet does to it reaches the original.
///
/// It is made of regular files only: no symbolic links, no build output and no `.git` but its
/// own, if [`Scratch::checkout_of`] made it.
#[derive(Debug)]
pub struct Scratch {
    /// The absolute path of the copy, which is never the source tree.
    root: PathBuf,
}

impl Scratch {
    /// Copies the regular files of `source` to `destination`, which is emptied first, with
    /// their permissions: a script that the head's tools run must stay executable in the copy.
    ///
    /// # Errors
    ///
    /// Returns an error if the source cannot be read or the destination cannot be written.
    pub fn copy_of(source: &Path, destination: &Path) -> io::Result<Self> {
        assert!(destination.is_absolute(), "the scratch tree has an absolute path");
        assert_ne!(destination, source, "the scratch tree is never the source itself");
        if destination.exists() {
            fs::remove_dir_all(destination)?;
        }
        fs::create_dir_all(destination)?;
        let mut copied: u32 = 0;
        for (relative, entry) in entries(source)? {
            if let Entry::File(bytes) = entry {
                let target = destination.join(&relative);
                fs::create_dir_all(target.parent().expect("a file below the root has a parent"))?;
                fs::write(&target, bytes)?;
                fs::set_permissions(&target, fs::metadata(source.join(&relative))?.permissions())?;
                copied += 1;
            }
        }
        assert!(copied > 0 || entries(destination)?.is_empty(), "the copy holds what was copied");
        Ok(Self { root: destination.to_path_buf() })
    }

    /// Copies `source` as [`Scratch::copy_of`] does, and makes the copy a git checkout of what
    /// it holds ([`SCRATCH_GIT_STEPS`], run with [`SCRATCH_GIT_ENVIRONMENT`] and without any
    /// variable of [`GIT_PREFIX`]): a build script that records the commit, as
    /// `crates/solver/build.rs` does (ADR-0041), fails outside a checkout, and the head's
    /// `xtask dylint` builds every crate of the copy. git writes nothing outside the copy.
    ///
    /// # Errors
    ///
    /// Returns an error if the copy cannot be made, or git cannot be started or fails.
    pub fn checkout_of(source: &Path, destination: &Path) -> io::Result<Self> {
        let scratch = Self::copy_of(source, destination)?;
        assert!(!scratch.root.join(".git").exists(), "a fresh copy holds no `.git`");
        let inherited: Vec<OsString> = env::vars_os().map(|(variable, _)| variable).collect();
        for arguments in SCRATCH_GIT_STEPS {
            let output = scratch_git(&scratch.root, &inherited, arguments).output()?;
            if !output.status.success() {
                return Err(io::Error::other(format!(
                    "`git {}` failed in the scratch copy: {}",
                    arguments.join(" "),
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
        }
        assert!(scratch.root.join(".git").is_dir(), "the copy is a checkout");
        Ok(scratch)
    }

    /// The absolute path of the copy, which the observer plants cases into and runs head code in.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Writes `text` at `relative`, keeping what was there, so that [`Planted::remove`] can put
    /// the tree back as it was.
    ///
    /// # Errors
    ///
    /// Returns an error if the file or its directories cannot be written.
    pub fn plant(&self, relative: &Path, text: &str) -> io::Result<Planted> {
        assert!(is_plain_relative(relative), "a planted path stays inside the scratch tree");
        let path = self.root.join(relative);
        let original = if path.is_file() { Some(fs::read(&path)?) } else { None };
        let mut created = Vec::new();
        for ancestor in relative.ancestors().skip(1) {
            let directory = self.root.join(ancestor);
            if ancestor.as_os_str().is_empty() || directory.exists() {
                break;
            }
            created.push(directory);
        }
        if let Some(outermost) = created.last() {
            assert!(outermost.starts_with(&self.root), "directories are created inside the tree");
        }
        fs::create_dir_all(path.parent().expect("a planted file has a parent"))?;
        fs::write(&path, text)?;
        Ok(Planted { path, original, created })
    }
}

/// The git command `arguments` in the scratch copy at `root`, as [`Scratch::checkout_of`] runs
/// it: every variable of `inherited`, the names of the caller's environment, that starts with
/// [`GIT_PREFIX`] is withheld, and then [`SCRATCH_GIT_ENVIRONMENT`] is set.
fn scratch_git(root: &Path, inherited: &[OsString], arguments: &[&str]) -> Command {
    assert!(!arguments.is_empty(), "a git command has arguments");
    let mut command = super::command("git", root);
    for variable in inherited {
        if variable.as_encoded_bytes().starts_with(GIT_PREFIX.as_bytes()) {
            let _withheld = command.env_remove(variable);
        }
    }
    let _command = command.envs(SCRATCH_GIT_ENVIRONMENT).args(arguments);
    let set = command.get_envs().filter(|(_, value)| value.is_some()).count();
    assert!(set >= SCRATCH_GIT_ENVIRONMENT.len(), "git runs with the fixed environment");
    command
}

/// A file planted in a [`Scratch`] tree, until it is removed.
#[derive(Debug)]
#[must_use = "a planted file stays in the tree until it is removed"]
pub struct Planted {
    /// Where the file was planted.
    path: PathBuf,
    /// The content of the file it replaced; `None` if there was none.
    original: Option<Vec<u8>>,
    /// The directories that planting created, innermost first.
    created: Vec<PathBuf>,
}

impl Planted {
    /// Puts back the file that was there, or deletes the planted file and the directories that
    /// planting created.
    ///
    /// # Errors
    ///
    /// Returns an error if the tree cannot be written.
    pub fn remove(self) -> io::Result<()> {
        assert!(self.path.is_file(), "the planted file is still there");
        match &self.original {
            Some(bytes) => fs::write(&self.path, bytes)?,
            None => fs::remove_file(&self.path)?,
        }
        for directory in &self.created {
            fs::remove_dir(directory)?;
        }
        assert!(self.original.is_some() || !self.path.exists(), "the planted file is gone");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::ffi::{OsStr, OsString};
    use std::fs;
    use std::fs::Permissions;
    use std::os::unix;
    use std::path::Path;
    use std::process::Command;

    use super::{Entry, Scratch, changed_paths, entries, is_plain_relative};
    use crate::tidy::scratch::Scratch as Temporary;

    // Goal: the walk lists files and links by slashed relative path, and skips version control,
    // build output at the root and nested checkouts, but not a `target` directory elsewhere.
    #[test]
    fn entries_skip_only_what_git_ignores_at_the_root() {
        let tree = Temporary::new("ratchet-entries");
        tree.write("xtask/src/a.rs", "a");
        tree.write(".git/HEAD", "ref");
        tree.write("target/debug/x", "built");
        tree.write("lints/target/release/y", "built");
        tree.write("crates/a/target/kept.rs", "kept");
        tree.write("nested/.git", "gitdir: elsewhere");
        tree.write("nested/inside.rs", "hidden");
        unix::fs::symlink("xtask/src/a.rs", tree.root().join("link")).unwrap();
        let found = entries(tree.root()).unwrap();
        let paths: Vec<&str> = found.keys().map(String::as_str).collect();
        assert_eq!(paths, ["crates/a/target/kept.rs", "link", "xtask/src/a.rs"]);
        assert_eq!(found.get("link"), Some(&Entry::Link("xtask/src/a.rs".into())));
        assert_eq!(found.get("xtask/src/a.rs"), Some(&Entry::File(b"a".to_vec())));
    }

    /// Runs git with `arguments` in `root`, and asserts that it succeeds.
    fn git(root: &Path, arguments: &[&str]) {
        let mut command = Command::new("git");
        for variable in super::GIT_VARIABLES {
            let _withheld = command.env_remove(variable);
        }
        let output = command.current_dir(root).args(arguments).output().unwrap();
        assert!(output.status.success(), "git {arguments:?}: {output:?}");
    }

    // Goal: a symbolic link at a name the walk skips is listed, and in the fingerprint's links
    // (which `scope_step` refuses), when git tracks it, so that a committed `target` link cannot
    // hide what it points at; an untracked one, such as a local build directory, is still
    // skipped. Method: plant untracked links in a fresh repository, walk, then `git add` two of
    // them and walk again.
    #[test]
    fn a_tracked_link_at_a_skipped_name_is_listed() {
        let tree = Temporary::new("ratchet-skipped-links");
        tree.write("xtask/src/a.rs", "a");
        git(tree.root(), &["init", "--quiet"]);
        unix::fs::symlink("xtask", tree.root().join("target")).unwrap();
        tree.write("lints/kept.rs", "kept");
        unix::fs::symlink("/elsewhere", tree.root().join("lints/target")).unwrap();
        unix::fs::symlink("/elsewhere", tree.root().join(".bazel")).unwrap();
        let untracked = entries(tree.root()).unwrap();
        let skipped: Vec<&str> = untracked.keys().map(String::as_str).collect();
        assert_eq!(skipped, ["lints/kept.rs", "xtask/src/a.rs"], "untracked links are skipped");
        git(tree.root(), &["add", "--force", "--", "target", "lints/target"]);
        let tracked = entries(tree.root()).unwrap();
        let listed: Vec<&str> = tracked.keys().map(String::as_str).collect();
        assert_eq!(listed, ["lints/kept.rs", "lints/target", "target", "xtask/src/a.rs"]);
        assert_eq!(tracked.get("target"), Some(&Entry::Link("xtask".into())));
        let (_, links) = super::fingerprint(tree.root()).unwrap();
        assert_eq!(links, ["lints/target", "target"], "the fingerprint lists them");
    }

    // Goal: a directory or file at a name the walk skips is refused, not entered, when git tracks
    // it or a path below it, with a reason that names the committed path, so that a force-added
    // `target/x.rs` cannot ride along unread; untracked build output is still skipped, and so is
    // a directory git cannot answer for. Method: plant build output in a fresh repository, walk,
    // then force-add a path at or below each skipped name but `.git`, and walk again.
    #[test]
    fn a_tracked_path_below_a_skipped_name_is_refused() {
        let tree = Temporary::new("ratchet-skipped-tracked");
        tree.write("xtask/src/a.rs", "a");
        tree.write("target/x.rs", "committed");
        tree.write("target/debug/built", "built");
        tree.write("lints/target", "a file");
        // Bazel's convenience links point into its output base, outside the tree.
        tree.write(".bazel/x", "committed");
        unix::fs::symlink("/elsewhere", tree.root().join(".bazel/bin")).unwrap();
        // An untracked directory under `.claude/worktrees/` holds no `.git`, so only the
        // root's name skips it.
        tree.write(".claude/worktrees/bazel-cache/x", "committed");
        tree.write(".claude/settings.json", "{}");
        git(tree.root(), &["init", "--quiet"]);
        assert_eq!(super::refused(tree.root()).unwrap(), [], "untracked build output is skipped");
        let paths: Vec<String> = entries(tree.root()).unwrap().into_keys().collect();
        let kept = [".claude/settings.json", "xtask/src/a.rs"];
        assert_eq!(paths, kept, "nothing at a skipped name is listed");
        let committed =
            [".bazel/x", ".claude/worktrees/bazel-cache/x", "lints/target", "target/x.rs"];
        let mut add = vec!["add", "--force", "--"];
        add.extend(committed);
        git(tree.root(), &add);
        let refused = super::refused(tree.root()).unwrap();
        let skipped = [".bazel", ".claude/worktrees", "lints/target"];
        let expected = skipped
            .into_iter()
            .chain(["target"])
            .zip(committed)
            .map(|(name, path)| {
                let why =
                    format!("is build output the ratchet never judges, yet git tracks `{path}`");
                (name.to_owned(), why)
            })
            .collect::<Vec<_>>();
        assert_eq!(refused, expected);
        let found = entries(tree.root()).unwrap();
        assert!(!found.contains_key("target/x.rs"), "a refused directory is not entered");
        let file = found.get("lints/target");
        assert!(
            matches!(file, Some(Entry::Refused { content, .. }) if content == b"a file"),
            "a refused file keeps its bytes: {file:?}"
        );
        let remedy = super::remedy("target");
        assert!(remedy.contains("`git rm -r --cached -- target`"), "it leaves the index: {remedy}");
        assert!(super::remedy("lints/src/a\\b.rs").contains("rename it"), "a name is renamed");
        let outside = Temporary::new("ratchet-skipped-untracked");
        outside.write("target/x.rs", "no repository to ask");
        assert_eq!(super::refused(outside.root()).unwrap(), [], "git cannot say: skipped");
        unix::fs::symlink("/elsewhere", outside.root().join(".git")).unwrap();
        let outside_found = entries(outside.root()).unwrap();
        let link = outside_found.get(".git");
        assert_eq!(link, Some(&Entry::Link("/elsewhere".into())), "a `.git` link git cannot vouch");
    }

    // Goal: a tree without its own `.git`, or whose `.git` is no repository, is one git cannot
    // answer for, so a link at a skipped name in it is listed, even inside another repository
    // whose index does not hold it.
    #[test]
    fn a_link_git_cannot_answer_for_is_listed() {
        let outer = Temporary::new("ratchet-skipped-links-outer");
        git(outer.root(), &["init", "--quiet"]);
        for tree in ["plain", "broken"] {
            outer.write(&format!("{tree}/xtask/src/a.rs"), "a");
            let root = outer.root().join(tree);
            unix::fs::symlink("/elsewhere", root.join("target")).unwrap();
            if tree == "broken" {
                fs::create_dir(root.join(".git")).unwrap();
            }
            let found = entries(&root).unwrap();
            let paths: Vec<&str> = found.keys().map(String::as_str).collect();
            assert_eq!(paths, ["target", "xtask/src/a.rs"], "in {tree}");
            assert_eq!(found.get("target"), Some(&Entry::Link("/elsewhere".into())));
        }
    }

    /// Darwin's `EILSEQ` (`errno.h`): APFS keeps names in UTF-8 and refuses any other name.
    const EILSEQ_MACOS: i32 = 92;

    /// Writes `text` at `path`, whose name is not valid UTF-8, and says whether the file system
    /// holds the name. macOS refuses it with `EILSEQ`, so the ratchet never meets such a name
    /// there, and a test checks what it can without one. Any other error, or a refusal on another
    /// platform, fails the test.
    fn write_odd(path: &Path, text: &str) -> bool {
        let name = path.file_name().expect("the path names a file");
        assert!(name.to_str().is_none(), "the name is not valid UTF-8: {}", path.display());
        match fs::write(path, text) {
            Ok(()) => {
                assert_eq!(fs::read(path).unwrap(), text.as_bytes(), "the file holds it");
                true
            }
            Err(error)
                if cfg!(target_os = "macos") && error.raw_os_error() == Some(EILSEQ_MACOS) =>
            {
                false
            }
            Err(error) => panic!("cannot write {}: {error}", path.display()),
        }
    }

    // Goal: a path the base refuses is listed when the head removes it or holds another entry
    // at its key, here the valid name that spells the escape, and not when the head keeps it
    // unchanged; two identical trees list nothing. Where the file system refuses the name
    // (macOS), the base holds nothing refused, and nothing is listed.
    #[test]
    fn a_refused_path_of_the_base_is_listed_when_the_head_drops_it() {
        use std::os::unix::ffi::OsStrExt;
        let (base, head) =
            (Temporary::new("ratchet-gone-base"), Temporary::new("ratchet-gone-head"));
        for tree in [&base, &head] {
            tree.write("crates/a/lib.rs", "kept");
        }
        let odd = Path::new("crates/a").join(OsStr::from_bytes(b"\xff.rs"));
        let held = write_odd(&base.root().join(&odd), "hidden");
        let listed = || super::refused_and_changed(base.root(), head.root()).unwrap();
        let gone = ("crates/a/\\xff.rs".to_owned(), "is not valid UTF-8".to_owned());
        let expected = if held { vec![gone] } else { Vec::new() };
        assert_eq!(listed(), expected, "removed; held: {held}");
        head.write("crates/a/\\xff.rs", "spelled like the escape");
        assert_eq!(listed(), expected, "replaced by the valid name; held: {held}");
        fs::remove_file(head.root().join("crates/a/\\xff.rs")).unwrap();
        assert_eq!(write_odd(&head.root().join(&odd), "hidden"), held, "the same file system");
        assert_eq!(listed(), Vec::new(), "kept unchanged");
        let same = super::refused_and_changed(base.root(), base.root()).unwrap();
        assert_eq!(same, Vec::new(), "two identical trees");
    }

    // Goal: a name that is not valid UTF-8 is keyed by its escaped bytes and refused, never
    // turned into lossy text; a valid name that spells the same key is refused with it, whichever
    // the directory lists first. Refused paths are no changed paths, no copied files, and still
    // count in the fingerprint. Where the file system refuses the name (macOS), the valid name is
    // refused alone, as a rule path that spells an escape.
    #[test]
    fn names_that_are_not_utf8_are_refused() {
        use std::os::unix::ffi::OsStrExt;
        let base = Temporary::new("ratchet-names-base");
        let head = Temporary::new("ratchet-names-head");
        for tree in [&base, &head] {
            tree.write("lints/src/lib.rs", "kept");
        }
        let odd = head.root().join("lints/src").join(OsStr::from_bytes(b"\xff.rs"));
        let held = write_odd(&odd, "hidden");
        let refused = super::refused(head.root()).unwrap();
        let odd_refused = ("lints/src/\\xff.rs".to_owned(), "is not valid UTF-8".to_owned());
        let expected = if held { vec![odd_refused] } else { Vec::new() };
        assert_eq!(refused, expected, "held: {held}");
        assert_eq!(changed_paths(base.root(), head.root()).unwrap(), Vec::<String>::new());
        if held {
            let before = super::fingerprint(head.root()).unwrap().0;
            fs::write(&odd, "changed").unwrap();
            assert_ne!(super::fingerprint(head.root()).unwrap().0, before, "its bytes count");
        }
        head.write("lints/src/\\xff.rs", "spelled like the escape");
        let clash = super::refused(head.root()).unwrap();
        assert_eq!(clash.len(), 1, "{clash:?}");
        let why = if held { "is the key of two names" } else { "is a rule path whose name" };
        assert!(clash[0].1.starts_with(why), "{clash:?}");
        let clashed = super::fingerprint(head.root()).unwrap().0;
        head.write("lints/src/\\xff.rs", "spelled like the escape, edited");
        assert_ne!(super::fingerprint(head.root()).unwrap().0, clashed, "both names' bytes count");
        let place = Temporary::new("ratchet-names-copy");
        let copy = Scratch::copy_of(head.root(), &place.root().join("tree")).unwrap();
        let copied: Vec<String> = entries(copy.root()).unwrap().into_keys().collect();
        assert_eq!(copied, ["lints/src/lib.rs"], "refused paths are not copied");
    }

    // Goal: the base holds a valid name that spells an escape, and the head keeps it and adds the
    // name that is not valid UTF-8 with the same key. In the rule paths the base refuses the valid
    // name already; outside them the base holds it as a file. Either way the key is no changed
    // path, since a key that either tree refuses is dropped from both, and the head refuses it as
    // a clash. Where the file system refuses the name (macOS), the head is the base, and refuses
    // only the rule path, as the base does.
    #[test]
    fn a_clash_against_the_base_is_no_changed_path() {
        use std::os::unix::ffi::OsStrExt;
        let base = Temporary::new("ratchet-clash-base");
        let head = Temporary::new("ratchet-clash-head");
        let odd = OsStr::from_bytes(b"\xff.rs");
        for tree in [&base, &head] {
            tree.write("lints/src/lib.rs", "kept");
            tree.write("lints/src/\\xff.rs", "spelled like the escape");
            tree.write("crates/a/\\xff.rs", "spelled like the escape");
        }
        let held_per_directory = ["lints/src", "crates/a"]
            .map(|directory| write_odd(&head.root().join(directory).join(odd), "hidden"));
        let [held, held_in_crates] = held_per_directory;
        assert_eq!(held, held_in_crates, "one file system holds both names or neither");
        let found = entries(base.root()).unwrap();
        let outside = found.get("crates/a/\\xff.rs");
        assert_eq!(outside, Some(&Entry::File(b"spelled like the escape".to_vec())), "outside");
        let refused_in_base: Vec<String> =
            super::refused(base.root()).unwrap().into_iter().map(|(path, _)| path).collect();
        assert_eq!(refused_in_base, ["lints/src/\\xff.rs"], "the base refuses the rule path");
        let clashes = super::refused(head.root()).unwrap();
        let keys: Vec<&str> = clashes.iter().map(|(path, _)| path.as_str()).collect();
        let expected: &[&str] = if held {
            &["crates/a/\\xff.rs", "lints/src/\\xff.rs"]
        } else {
            &["lints/src/\\xff.rs"]
        };
        assert_eq!(keys, expected, "{clashes:?}");
        let why = if held { "is the key of two names" } else { "is a rule path whose name" };
        assert!(clashes.iter().all(|(_, reason)| reason.starts_with(why)), "{clashes:?}");
        assert_eq!(changed_paths(base.root(), head.root()).unwrap(), Vec::<String>::new());
        assert_eq!(changed_paths(head.root(), base.root()).unwrap(), Vec::<String>::new());
    }

    // Goal: a rule path whose name holds a `\` or a character outside printable ASCII is refused,
    // a directory without being entered; the same names outside the rule paths, and a plain rule
    // path with a space, are files as before.
    #[test]
    fn rule_path_names_that_could_spell_an_escape_are_refused() {
        let tree = Temporary::new("ratchet-rule-names");
        tree.write("lints/src/a\\b.rs", "backslash");
        tree.write("lints/src/caf\u{e9}.rs", "not ASCII");
        tree.write("xtask/fixtures/tidy/bell\u{7}.fires.fixture", "a control character");
        tree.write("lints/ui/odd\\dir/inside.rs", "not entered");
        tree.write("lints/src/plain name.rs", "plain");
        tree.write("crates/a/a\\b.rs", "outside");
        tree.write("crates/a/caf\u{e9}.rs", "outside");
        let refused = super::refused(tree.root()).unwrap();
        let keys: Vec<&str> = refused.iter().map(|(path, _)| path.as_str()).collect();
        let expected = [
            "lints/src/a\\b.rs",
            "lints/src/caf\u{e9}.rs",
            "lints/ui/odd\\dir",
            "xtask/fixtures/tidy/bell\u{7}.fires.fixture",
        ];
        assert_eq!(keys, expected, "{refused:?}");
        assert!(refused.iter().all(|(_, why)| why.starts_with("is a rule path whose name")));
        let found = entries(tree.root()).unwrap();
        let refused_file = found.get("lints/src/caf\u{e9}.rs");
        assert!(
            matches!(refused_file, Some(Entry::Refused { content, .. }) if content == b"not ASCII"),
            "a refused file keeps its bytes: {refused_file:?}"
        );
        assert!(!found.contains_key("lints/ui/odd\\dir/inside.rs"), "a refused directory");
        for kept in ["lints/src/plain name.rs", "crates/a/a\\b.rs", "crates/a/caf\u{e9}.rs"] {
            assert!(matches!(found.get(kept), Some(Entry::File(_))), "{kept} is a file");
        }
    }

    // Goal: a key clash keeps the bytes of both entries, the same whichever the directory lists
    // first, so the fingerprint counts every byte.
    #[test]
    fn a_clash_keeps_both_entries_bytes_in_any_order() {
        let valid = Entry::File(b"valid".to_vec());
        let other =
            Entry::Refused { why: "is not valid UTF-8".to_owned(), content: b"other".to_vec() };
        let mut found = [BTreeMap::new(), BTreeMap::new()];
        super::insert(&mut found[0], "k".to_owned(), valid.clone());
        super::insert(&mut found[0], "k".to_owned(), other.clone());
        super::insert(&mut found[1], "k".to_owned(), other);
        super::insert(&mut found[1], "k".to_owned(), valid);
        assert_eq!(found[0], found[1], "the order of the listing does not count");
        let Some(Entry::Refused { why, content }) = found[0].get("k") else {
            panic!("a clash is refused: {found:?}");
        };
        assert_eq!(why, "is the key of two names, `k`");
        let expected = [&5_u64.to_le_bytes()[..], b"other", &5_u64.to_le_bytes(), b"valid"];
        assert_eq!(*content, expected.concat(), "both entries' bytes, the smaller first");
    }

    // Goal: two clashes whose parts concatenate to the same bytes keep different contents, so
    // that they give different fingerprints.
    #[test]
    fn a_clash_s_content_tells_its_parts_apart() {
        let clash = |first: &[u8], second: &[u8]| {
            let mut found = BTreeMap::new();
            super::insert(&mut found, "k".to_owned(), Entry::File(first.to_vec()));
            super::insert(&mut found, "k".to_owned(), Entry::File(second.to_vec()));
            found.remove("k").expect("the key is held")
        };
        assert_ne!(clash(b"ab", b"c"), clash(b"a", b"bc"), "the parts are length-prefixed");
        assert_eq!(
            clash(b"ab", b"c"),
            clash(b"c", b"ab"),
            "the order of the listing does not count"
        );
    }

    /// The fingerprint of a fresh scratch tree that holds `files` and `links` at its root, each
    /// a name with its text or target.
    fn fingerprint_of(files: &[(&str, &str)], links: &[(&str, &str)]) -> String {
        let tree = Temporary::new("ratchet-fingerprint");
        for (name, text) in files {
            tree.write(name, text);
        }
        for (name, target) in links {
            unix::fs::symlink(target, tree.root().join(name)).unwrap();
        }
        let (fingerprint, linked) = super::fingerprint(tree.root()).unwrap();
        assert_eq!(linked.len(), links.len(), "the fingerprint lists every link");
        fingerprint
    }

    // Goal: trees that differ have different fingerprints, even where their names and bytes, run
    // together, read the same: a file's name counts as well as its text, a link's target counts,
    // a kind byte ends each name, and a terminator ends each entry. A directory that cannot be
    // read is an error, never an empty directory.
    #[test]
    fn the_fingerprint_tells_trees_apart() {
        use std::io::ErrorKind;
        use std::os::unix::fs::PermissionsExt;
        let named = fingerprint_of(&[("a.rs", "x")], &[]);
        assert_ne!(named, fingerprint_of(&[("b.rs", "x")], &[]), "the name counts");
        assert_ne!(named, fingerprint_of(&[("a.rs", "y")], &[]), "the text counts");
        let joined = fingerprint_of(&[("a", "bc")], &[]);
        assert_ne!(joined, fingerprint_of(&[("ab", "c")], &[]), "a file's kind ends its name");
        let linked = fingerprint_of(&[], &[("a", "bc")]);
        assert_ne!(linked, fingerprint_of(&[], &[("ab", "c")]), "a link's kind ends its name");
        assert_ne!(linked, fingerprint_of(&[], &[("a", "bd")]), "the target counts");
        let two = fingerprint_of(&[("a", "x"), ("b", "y")], &[]);
        assert_ne!(two, fingerprint_of(&[("a", "xb\0y")], &[]), "a terminator ends each entry");
        let tree = Temporary::new("ratchet-fingerprint-unreadable");
        tree.write("sealed/a.rs", "x");
        let sealed = tree.root().join("sealed");
        fs::set_permissions(&sealed, Permissions::from_mode(0o000)).unwrap();
        let read = super::fingerprint(tree.root());
        fs::set_permissions(&sealed, Permissions::from_mode(0o755)).unwrap();
        let error = read.expect_err("an unreadable directory is an error");
        assert_eq!(error.kind(), ErrorKind::PermissionDenied, "{error}");
    }

    // Goal: a refused path's reason counts in the fingerprint, and a kind byte ends its name: a
    // name that is not valid UTF-8 and the valid rule path that spells its escape, refused with
    // one key and the same bytes, differ; so do a refused name and a file whose name runs on
    // with that reason and whose text is the rest of the refused file's. Where the file system
    // refuses the name (macOS), no tree holds one, and the fingerprint has nothing to tell apart.
    #[test]
    fn a_refused_path_s_reason_counts_in_the_fingerprint() {
        use std::os::unix::ffi::OsStrExt;
        let odd = Temporary::new("ratchet-fingerprint-odd");
        odd.write("lints/src/lib.rs", "kept");
        let named = odd.root().join("lints/src").join(OsStr::from_bytes(b"\xff.rs"));
        if !write_odd(&named, "t") {
            return;
        }
        let spelled = Temporary::new("ratchet-fingerprint-spelled");
        spelled.write("lints/src/lib.rs", "kept");
        spelled.write("lints/src/\\xff.rs", "t");
        let refusals =
            [super::refused(odd.root()).unwrap(), super::refused(spelled.root()).unwrap()];
        assert_eq!(refusals[0][0].0, refusals[1][0].0, "one key: {refusals:?}");
        assert_eq!(refusals[0][0].1, "is not valid UTF-8", "{refusals:?}");
        assert_ne!(refusals[0][0].1, refusals[1][0].1, "two reasons: {refusals:?}");
        let fingerprints =
            [odd.root(), spelled.root()].map(|root| super::fingerprint(root).unwrap().0);
        assert_ne!(fingerprints[0], fingerprints[1], "the reason counts");
        let at_root = Temporary::new("ratchet-fingerprint-odd-root");
        assert!(write_odd(&at_root.root().join(OsStr::from_bytes(b"\xff.rs")), "\0z"), "held");
        let refused = super::fingerprint(at_root.root()).unwrap().0;
        let run_on = fingerprint_of(&[("\\xff.rsis not valid UTF-8", "z")], &[]);
        assert_ne!(refused, run_on, "a refused path's kind ends its name");
    }

    // Goal: a path counts as changed when its content differs, when it exists on one side
    // only, or when a file became a link; equal files do not count.
    #[test]
    fn changed_paths_compare_content() {
        let base = Temporary::new("ratchet-changed-base");
        let head = Temporary::new("ratchet-changed-head");
        for tree in [&base, &head] {
            tree.write("same.rs", "same");
            tree.write("Cargo.toml", "[workspace]\n");
        }
        base.write("edited.rs", "before");
        head.write("edited.rs", "after");
        base.write("removed.rs", "gone");
        head.write("added.rs", "new");
        base.write("linked.rs", "file");
        base.write(".git", "gitdir: a worktree's link to its repository");
        unix::fs::symlink("same.rs", head.root().join("linked.rs")).unwrap();
        let changed = changed_paths(base.root(), head.root()).unwrap();
        assert_eq!(changed, ["added.rs", "edited.rs", "linked.rs", "removed.rs"]);
        assert_eq!(changed_paths(base.root(), base.root()).unwrap(), Vec::<String>::new());
    }

    // Goal: the copy keeps each file's permissions, so an executable script stays executable and
    // runs from the copy as from the source, and a read-only file stays read-only. The copy is
    // run through `sh`, not executed: this process wrote it, and under libtest a thread that
    // forks meanwhile can hold it open for writing, so an `exec` of it could fail with "Text
    // file busy"; its mode says that it is executable.
    #[cfg(unix)]
    #[test]
    fn scratch_copies_keep_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let source = Temporary::new("ratchet-tree-modes");
        let script = source.write_program("tools/run.sh", "#!/bin/sh\necho ran\n");
        source.write("tools/plain.txt", "plain\n");
        let plain = source.root().join("tools/plain.txt");
        fs::set_permissions(&plain, Permissions::from_mode(0o444)).unwrap();
        let target = Temporary::new("ratchet-tree-modes-copy");
        let copy = Scratch::copy_of(source.root(), &target.root().join("copy")).unwrap();
        let output =
            Command::new("/bin/sh").arg(copy.root().join("tools/run.sh")).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout), "ran\n");
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&copy.root().join("tools/run.sh")), mode(&script));
        assert_eq!(mode(&script), 0o755);
        assert_eq!(mode(&copy.root().join("tools/plain.txt")), 0o444);
        fs::set_permissions(&plain, Permissions::from_mode(0o644)).unwrap();
        let copied = copy.root().join("tools/plain.txt");
        fs::set_permissions(&copied, Permissions::from_mode(0o644)).unwrap();
    }

    // Goal: the copy holds the regular files only, and planting a file over an existing one or
    // in new directories is undone exactly by removing it.
    #[test]
    fn scratch_copies_files_and_plants_reversibly() {
        let source = Temporary::new("ratchet-scratch-source");
        source.write("Cargo.toml", "[workspace]\n");
        source.write(".git/HEAD", "ref");
        unix::fs::symlink("Cargo.toml", source.root().join("link")).unwrap();
        let place = Temporary::new("ratchet-scratch-copy");
        let scratch = Scratch::copy_of(source.root(), &place.root().join("tree")).unwrap();
        let copied: Vec<String> = entries(scratch.root()).unwrap().into_keys().collect();
        assert_eq!(copied, ["Cargo.toml"], "no links and no version control");
        let before = entries(scratch.root()).unwrap();
        let over = scratch.plant(Path::new("Cargo.toml"), "planted").unwrap();
        let fresh = scratch.plant(Path::new("crates/new/src/lib.rs"), "planted").unwrap();
        let text = fs::read_to_string(scratch.root().join("Cargo.toml")).unwrap();
        assert_eq!(text, "planted");
        fresh.remove().unwrap();
        over.remove().unwrap();
        assert_eq!(entries(scratch.root()).unwrap(), before, "the tree is as it was");
        assert!(!scratch.root().join("crates").exists(), "created directories are removed");
    }

    // Goal: a scratch checkout is a git checkout of its own, whose top level is the copy, whose
    // commit holds every copied file, ignored ones too, with nothing changed, and whose commit
    // is the known one for the tree, whoever makes it and when.
    #[test]
    fn scratch_checkouts_commit_the_copy_deterministically() {
        let source = Temporary::new("ratchet-checkout-source");
        source.write("Cargo.toml", "[workspace]\n");
        source.write(".gitignore", "*.log\n");
        source.write("kept.log", "ignored, but in the tree\n");
        let place = Temporary::new("ratchet-checkout-copies");
        let output = |root: &Path, arguments: &[&str]| {
            let mut command = Command::new("git");
            for variable in super::GIT_VARIABLES {
                let _withheld = command.env_remove(variable);
            }
            let ran = command.current_dir(root).args(arguments).output().unwrap();
            assert!(ran.status.success(), "git {arguments:?}: {ran:?}");
            String::from_utf8(ran.stdout).unwrap()
        };
        let mut heads = Vec::new();
        for name in ["first", "second"] {
            let copy = Scratch::checkout_of(source.root(), &place.root().join(name)).unwrap();
            let top = output(copy.root(), &["rev-parse", "--show-toplevel"]);
            assert_eq!(Path::new(top.trim_end()), fs::canonicalize(copy.root()).unwrap());
            assert_eq!(output(copy.root(), &["status", "--porcelain", "--ignored"]), "");
            let tracked = output(copy.root(), &["ls-files"]);
            assert_eq!(tracked, ".gitignore\nCargo.toml\nkept.log\n", "every file is committed");
            heads.push(output(copy.root(), &["rev-parse", "HEAD"]));
        }
        // The commit of this tree by the fixed author, committer and date: a git with an
        // identity, a date or a configuration of its own would make another.
        let known = "badc097105c4e776d4279b725adc17925813f9a9\n";
        assert_eq!(heads, [known, known], "the same tree gives the same, known commit");
    }

    // Goal: the scratch git steps withhold every inherited variable of git's and nothing else,
    // and the caller's attributes file does not change what is committed: a CRLF file keeps
    // its `\r` though the user's attributes say `* text`.
    #[test]
    fn scratch_git_ignores_the_caller_s_git_setup() {
        let place = Temporary::new("ratchet-checkout-setup");
        place.write("home/git/attributes", "* text\n");
        place.write("tree/crlf.txt", "a\r\nb\r\n");
        let tree = place.root().join("tree");
        let names = ["GIT_CONFIG_PARAMETERS", "GIT_DIR", "HOME"];
        let inherited = names.map(OsString::from);
        for arguments in super::SCRATCH_GIT_STEPS {
            let mut command = super::scratch_git(&tree, &inherited, arguments);
            let removed: Vec<&OsStr> = command
                .get_envs()
                .filter(|(_, value)| value.is_none())
                .map(|(name, _)| name)
                .collect();
            assert!(removed.contains(&OsStr::new("GIT_CONFIG_PARAMETERS")), "{removed:?}");
            assert!(removed.contains(&OsStr::new("GIT_DIR")), "{removed:?}");
            assert!(!removed.contains(&OsStr::new("HOME")), "only git's variables are withheld");
            let _user = command.env("XDG_CONFIG_HOME", place.root().join("home"));
            let output = command.output().unwrap();
            assert!(output.status.success(), "git {arguments:?}: {output:?}");
        }
        let mut show = Command::new("git");
        for variable in super::GIT_VARIABLES {
            let _withheld = show.env_remove(variable);
        }
        let shown = show.current_dir(&tree).args(["show", "HEAD:crlf.txt"]).output().unwrap();
        assert!(shown.status.success(), "{shown:?}");
        assert_eq!(shown.stdout, b"a\r\nb\r\n", "the user's attributes convert nothing");
    }

    // Goal: only plain relative paths may be planted: no root, no parent and no empty path.
    #[test]
    fn planted_paths_stay_inside_the_tree() {
        assert!(is_plain_relative(Path::new("crates/solver/src/example.rs")));
        assert!(!is_plain_relative(Path::new("/etc/passwd")));
        assert!(!is_plain_relative(Path::new("crates/../../escape.rs")));
        assert!(!is_plain_relative(Path::new("./crates/a.rs")));
        assert!(!is_plain_relative(Path::new("")));
    }
}
