//! What the build records about itself for the output's metadata (ADR-0041, point 6).
//!
//! The index of every checkpoint holds these fields (`crate::output`). A restart refuses a
//! checkpoint whose `rustc` version or `Cargo.lock` hash differs from the running build's, and
//! records the commit, the dirty flag and the target without comparing them (ADR-0041, point 7).
//!
//! `crates/solver/build.rs` measures the `rustc` version, the lockfile's hash, the target triple
//! and, under cargo, the commit and the dirty flag. Under Bazel, `bazel/cargo_package.bzl` gives
//! the commit and the dirty flag from the workspace status under `--stamp`, and `unstamped`
//! otherwise. The CPU features are read here, from the configuration the crate was compiled
//! with, which is the same under both.

/// The build that wrote an output: what a restart compares, and what a reader reports.
///
/// Each text is one line without a double quote, a backslash or a control character, so that
/// a message or an index can quote it as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildFields {
    /// The nami commit, as the 40 hexadecimal digits of its hash, or `unstamped`.
    pub commit: Box<str>,
    /// Whether the working tree differed from the commit: see [`TreeState`].
    pub tree: TreeState,
    /// The first line of `rustc -vV`, such as `rustc 1.100.0 (… 2026-…)`.
    pub rustc: Box<str>,
    /// `fnv1a64:` and the FNV-1a 64 hash of `Cargo.lock`, in hexadecimal.
    pub cargo_lock: Box<str>,
    /// The target triple the build was compiled for, such as `x86_64-unknown-linux-gnu`.
    pub target: Box<str>,
    /// The CPU features the build was compiled with, of those that [`FEATURES`] lists,
    /// separated by commas.
    pub cpu_flags: Box<str>,
}

/// Whether the working tree differed from the commit when the build was made.
///
/// A tracked file that differed, or an untracked file that git does not ignore, makes it dirty:
/// `git status --porcelain`, run by `crates/solver/build.rs` under cargo and by
/// `bazel/workspace_status.sh` in a stamped Bazel build. Both systems use this one definition.
///
/// A known limit under cargo: the build script runs again when a tracked file or `HEAD` changes,
/// so a newly created untracked file is not seen until one of them does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeState {
    /// Every tracked file was as committed, and git ignored every untracked file.
    Clean,
    /// A tracked file differed from the commit, or an untracked file was not ignored.
    Dirty,
    /// A Bazel build without `--stamp`, which does not read the checkout.
    Unstamped,
}

/// The CPU features that a build records, with whether this build was compiled with each one.
/// The features of other architectures are never enabled, so they are never recorded.
pub const FEATURES: [(&str, bool); 16] = [
    ("sse2", cfg!(target_feature = "sse2")),
    ("sse3", cfg!(target_feature = "sse3")),
    ("ssse3", cfg!(target_feature = "ssse3")),
    ("sse4.1", cfg!(target_feature = "sse4.1")),
    ("sse4.2", cfg!(target_feature = "sse4.2")),
    ("popcnt", cfg!(target_feature = "popcnt")),
    ("avx", cfg!(target_feature = "avx")),
    ("avx2", cfg!(target_feature = "avx2")),
    ("fma", cfg!(target_feature = "fma")),
    ("bmi1", cfg!(target_feature = "bmi1")),
    ("bmi2", cfg!(target_feature = "bmi2")),
    ("lzcnt", cfg!(target_feature = "lzcnt")),
    ("f16c", cfg!(target_feature = "f16c")),
    ("avx512f", cfg!(target_feature = "avx512f")),
    ("neon", cfg!(target_feature = "neon")),
    ("sve", cfg!(target_feature = "sve")),
];

/// The commit that a Bazel build without `--stamp` records.
pub const UNSTAMPED: &str = "unstamped";

impl BuildFields {
    /// The fields of the running build.
    #[must_use]
    pub fn current() -> Self {
        let built_by = env!("NAMI_BUILT_BY");
        let given = TreeState::from_text(env!("NAMI_BUILD_DIRTY"));
        let tree = given.expect("the build gives the dirty flag as true, false or unstamped");
        let enabled = FEATURES.iter().filter(|(_, enabled)| *enabled).map(|(name, _)| *name);
        let fields = Self {
            commit: env!("NAMI_BUILD_COMMIT").into(),
            tree,
            rustc: env!("NAMI_BUILD_RUSTC").into(),
            cargo_lock: env!("NAMI_BUILD_CARGO_LOCK").into(),
            target: env!("NAMI_BUILD_TARGET").into(),
            cpu_flags: enabled.collect::<Vec<_>>().join(",").into(),
        };
        let unstamped = &*fields.commit == UNSTAMPED;
        assert_eq!(
            unstamped,
            tree == TreeState::Unstamped,
            "commit and tree are unstamped together"
        );
        assert!(!unstamped || built_by == "bazel", "only a Bazel build is unstamped: {fields:?}");
        assert!(unstamped || hexadecimal(&fields.commit, 40), "the commit is a hash: {fields:?}");
        let lock_hash = fields.cargo_lock.strip_prefix("fnv1a64:");
        let lock_measured = lock_hash.is_some_and(|hash| hexadecimal(hash, 16));
        assert!(lock_measured, "the Cargo.lock hash is 16 hexadecimal digits: {fields:?}");
        assert!(is_triple(&fields.target), "the target is a triple: {fields:?}");
        fields
    }

    /// The text fields, in the index's order, each with the name the index gives it.
    #[must_use]
    pub fn texts(&self) -> [(&'static str, &str); 5] {
        let texts = [
            ("commit", &*self.commit),
            ("rustc", &*self.rustc),
            ("cargo_lock", &*self.cargo_lock),
            ("target", &*self.target),
            ("cpu_flags", &*self.cpu_flags),
        ];
        // `cpu_flags` is empty on a target that enables none of [`FEATURES`].
        let mut measured = texts.iter().filter(|(name, _)| *name != "cpu_flags");
        assert!(measured.all(|(_, text)| !text.is_empty()), "a build field is measured");
        assert!(
            texts.iter().all(|(_, text)| quotable(text)),
            "a build field is quotable: {self:?}"
        );
        texts
    }
}

impl TreeState {
    /// The index's text for the state: `clean`, `dirty` or `unstamped`.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Dirty => "dirty",
            Self::Unstamped => UNSTAMPED,
        }
    }

    /// The state that `text` names: the index's `clean`, `dirty` or `unstamped`, or the build's
    /// `false` and `true`.
    #[must_use]
    pub fn from_text(text: &str) -> Option<Self> {
        match text {
            "clean" | "false" => Some(Self::Clean),
            "dirty" | "true" => Some(Self::Dirty),
            UNSTAMPED => Some(Self::Unstamped),
            _ => None,
        }
    }
}

/// Whether `text` is `length` lowercase hexadecimal digits.
fn hexadecimal(text: &str, length: u32) -> bool {
    let digits = text.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    u32::try_from(text.len()) == Ok(length) && digits
}

/// Whether `target` has the three or four parts of a target triple, separated by hyphens.
fn is_triple(target: &str) -> bool {
    let parts = target.split('-').count();
    (3..=4).contains(&parts)
}

/// Whether `text` can be quoted as it is, in an index or a message: no double quote, backslash or
/// control character.
#[must_use]
pub fn quotable(text: &str) -> bool {
    text.chars().all(|character| character != '"' && character != '\\' && !character.is_control())
}

#[cfg(test)]
mod tests {
    use super::{BuildFields, FEATURES, TreeState, UNSTAMPED, hexadecimal, is_triple, quotable};

    // Goal: the running build records a real commit, unless it is a Bazel build without
    // `--stamp`, which says so; a cargo build always records one. The other fields are
    // measured, not empty but for `cpu_flags` on a target without any of `FEATURES`, and
    // each can be quoted as it is.
    #[test]
    fn the_build_records_a_commit_or_says_it_is_unstamped() {
        let fields = BuildFields::current();
        if env!("NAMI_BUILT_BY") == "cargo" {
            assert_ne!(&*fields.commit, UNSTAMPED, "a cargo build reads the checkout");
            assert_ne!(fields.tree, TreeState::Unstamped);
        }
        assert!(fields.rustc.starts_with("rustc 1."), "{fields:?}");
        assert!(fields.cargo_lock.starts_with("fnv1a64:"), "{fields:?}");
        let parts: Vec<&str> = fields.target.split('-').collect();
        assert!((3..=4).contains(&parts.len()), "a target triple: {fields:?}");
        assert!(parts.iter().all(|part| !part.is_empty()), "no empty part: {fields:?}");
        let names = fields.texts().map(|(name, _)| name);
        assert_eq!(
            names,
            ["commit", "rustc", "cargo_lock", "target", "cpu_flags"],
            "the index's order"
        );
    }

    // Goal: an empty build field is a programmer error: every field but the CPU features is
    // measured.
    #[test]
    #[should_panic(expected = "a build field is measured")]
    fn an_empty_build_field_is_rejected() {
        let fields = BuildFields { rustc: "".into(), ..BuildFields::current() };
        assert!(fields.texts().is_empty(), "texts refuses the empty rustc before it returns");
    }

    // Goal: the CPU features are the names of those that the build was compiled with, in the order
    // of `FEATURES`, separated by commas.
    #[test]
    fn the_cpu_flags_are_the_enabled_features() {
        let fields = BuildFields::current();
        let mut recorded = fields.cpu_flags.split(',').filter(|name| !name.is_empty());
        for (name, enabled) in FEATURES {
            if enabled {
                assert_eq!(recorded.next(), Some(name), "{fields:?}");
            }
        }
        assert_eq!(recorded.next(), None, "no other feature is recorded: {fields:?}");
    }

    // Goal: a build for a target without any of `FEATURES` records no CPU feature, which is no
    // error, unlike any other empty field.
    #[test]
    fn a_build_without_cpu_features_is_accepted() {
        let fields = BuildFields { cpu_flags: "".into(), ..BuildFields::current() };
        assert_eq!(fields.texts().last(), Some(&("cpu_flags", "")));
    }

    // Goal: a hash is lowercase hexadecimal digits, all of them, and of its length.
    #[test]
    fn a_hash_is_hexadecimal_digits_of_its_length() {
        assert!(hexadecimal("0189abcdef", 10), "every kind of digit");
        assert!(!hexadecimal("0189abcdef", 11), "too short");
        assert!(!hexadecimal("0189abcdef", 9), "too long");
        for other in ["g", "x", "A", "-", "`", "/", ":", "\u{1}"] {
            assert!(!hexadecimal(&format!("a{other}"), 2), "{other:?} is no digit");
        }
    }

    // Goal: a target has three or four parts between hyphens, and no other character separates
    // them.
    #[test]
    fn a_target_triple_has_three_or_four_parts() {
        for target in ["aarch64-apple-darwin", "x86_64-unknown-linux-gnu"] {
            assert!(is_triple(target), "{target}");
        }
        for other in ["", "linux", "linux-gnu", "a-b-c-d-e", "axbxc"] {
            assert!(!is_triple(other), "{other}");
        }
    }

    // Goal: a double quote, a backslash or a control character anywhere in a text makes it one
    // that cannot be quoted as it is, and nothing else does.
    #[test]
    fn a_text_with_a_quote_a_backslash_or_a_control_character_is_not_quotable() {
        for text in ["", "rustc 1.100.0 (é, 2026-12-01)", "it's"] {
            assert!(quotable(text), "{text:?}");
        }
        for text in ["a\"b", "a\\b", "a\nb", "a\u{7f}b"] {
            assert!(!quotable(text), "{text:?}");
        }
    }

    // Goal: a tree state's text reads back as the same state, and the build's `true` and
    // `false` read as dirty and clean.
    #[test]
    fn tree_states_round_trip_through_their_text() {
        for state in [TreeState::Clean, TreeState::Dirty, TreeState::Unstamped] {
            assert_eq!(TreeState::from_text(state.text()), Some(state));
        }
        assert_eq!(TreeState::from_text("true"), Some(TreeState::Dirty));
        assert_eq!(TreeState::from_text("false"), Some(TreeState::Clean));
        assert_eq!(TreeState::from_text("maybe"), None);
    }
}
