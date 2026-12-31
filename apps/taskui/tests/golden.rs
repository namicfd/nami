//! The golden image of the board, in `tests/golden/`, and its comparison, the tolerances included
//! (ADR-20261201-2115, point 5; ADR-20261222-0830). The code owner owns both.
//!
//! The image is Linux's: it is rendered with Mesa's lavapipe and the font `DejaVu Sans`, which
//! Bazel pins for this test. On macOS only the main thread renders, so the tests are not compiled
//! there.
//!
//! When the comparison fails, it leaves the expected image, the render and their difference in the
//! test's outputs, which Bazel keeps in `.bazel/testlogs/apps/taskui/golden_test/test.outputs/`, or
//! in the temporary directory without Bazel, and names them. Without a golden image that it can
//! read, it leaves only the render.
//!
//! When the board changes on purpose, look at the render and rewrite the image: with
//! `UPDATE_GOLDEN=1`, the test writes its render over it. Bazel lets the test write to the tree
//! only outside its sandbox: `bazel/bazel.sh test --config=check --test_env=UPDATE_GOLDEN=1
//! --strategy=TestRunner=local //apps/taskui:golden_test`. The pull request shows both images,
//! says why the picture changed, and waits for the code owner.
#![cfg(not(target_os = "macos"))]

use std::path::{Path, PathBuf};
use std::{env, fs, process};

use image::{Rgba, RgbaImage};
use taskui::headless::{SceneWindow, WindowSize};
use taskui::snapshot;

/// The largest difference of a channel, of 255, with which a pixel still counts as equal. It is
/// meant to cover how another processor rounds the blending at the edges of glyphs and corners. A
/// glyph or a card that moves by a pixel differs by far more.
const GOLDEN_PIXEL_TOLERANCE: u8 = 16;

/// How many pixels may differ by more than [`GOLDEN_PIXEL_TOLERANCE`].
const GOLDEN_MAX_DIFFERING_PIXELS: usize = 0;

/// The images' directory, as cargo runs the test: in the package's directory.
const GOLDEN_CARGO: &str = "tests/golden";

/// The images' directory, as Bazel runs the test: in the root of its runfiles, where the package's
/// `data` lies at its path in the tree.
const GOLDEN_BAZEL: &str = "apps/taskui/tests/golden";

/// The window that the image shows, in logical pixels: the board, and the details beside it.
const WINDOW: WindowSize = WindowSize { width: 1224, height: 228 };

/// The board that the image shows: a card in each of the four states, one of them selected, and a
/// folded lane beside two others.
const BOARD: &str = r#"{"plans": [
    {"name": "strict-rust", "active": true, "tasks": [
        {"id": "rustfmt-nightly", "title": "Format with the nightly", "depends_on": [],
         "state": {"kind": "done"}, "owner_paths": [], "acceptance": [], "section": ""},
        {"id": "naming-rules", "title": "Names", "depends_on": ["rustfmt-nightly"],
         "state": {"kind": "claimed", "holder": "ada", "session": "s-1",
                   "claimed_at": "2026-12-22T10:00:00Z", "age": "5 hours ago",
                   "tip": "0000000000000000000000000000000000000000"},
         "owner_paths": [], "acceptance": [], "section": ""},
        {"id": "rustdoc-gate", "title": "Docs", "depends_on": ["naming-rules"],
         "state": {"kind": "blocked", "waiting": ["naming-rules"],
                   "can_stack_on": ["task/naming-rules"]},
         "owner_paths": [], "acceptance": [], "section": ""}]},
    {"name": "guardrails", "active": true, "tasks": [
        {"id": "usize-alias", "title": "Aliases", "depends_on": [],
         "state": {"kind": "ready"}, "owner_paths": [], "acceptance": [], "section": ""}]},
    {"name": "m0-advection", "active": true, "tasks": [
        {"id": "m0-scaffold", "title": "The crates", "depends_on": [],
         "state": {"kind": "ready"}, "owner_paths": [], "acceptance": [], "section": ""}]}],
    "view": {"selected": "naming-rules", "pan": {"left": 0, "top": 0}, "zoom": 100,
             "folded": ["guardrails"]}}"#;

/// The path of the image `name` where the test runs.
fn golden(name: &str) -> PathBuf {
    let cargo = Path::new(GOLDEN_CARGO);
    let directory = if cargo.is_dir() { cargo } else { Path::new(GOLDEN_BAZEL) };
    directory.join(name)
}

/// A render and the image that it is compared with.
#[derive(Clone, Copy)]
struct Comparison<'image> {
    /// The render.
    render: &'image RgbaImage,
    /// The image it should look as.
    expected: &'image RgbaImage,
}

/// Each channel's difference between two pixels.
///
/// # Symmetric
///
/// The absolute difference of two channels does not depend on their order.
fn distance(ours: Rgba<u8>, theirs: Rgba<u8>) -> [u8; 4] {
    let [red, green, blue, alpha] = theirs.0;
    let [our_red, our_green, our_blue, our_alpha] = ours.0;
    [
        our_red.abs_diff(red),
        our_green.abs_diff(green),
        our_blue.abs_diff(blue),
        our_alpha.abs_diff(alpha),
    ]
}

/// How the render differs from the expected image in more than [`GOLDEN_MAX_DIFFERING_PIXELS`]
/// pixels, or in its size; `None` if it does not.
fn difference(Comparison { render, expected }: Comparison<'_>) -> Option<String> {
    if render.dimensions() != expected.dimensions() {
        let (sizes, wanted) = (render.dimensions(), expected.dimensions());
        return Some(format!("it is {sizes:?} pixels, not {wanted:?}"));
    }
    let pairs = render.enumerate_pixels().zip(expected.pixels());
    let far: Vec<((u32, u32), u8)> = pairs
        .map(|((column, row, ours), theirs)| {
            let largest = distance(*ours, *theirs).into_iter().max().expect("four channels");
            ((column, row), largest)
        })
        .filter(|&(_, largest)| largest > GOLDEN_PIXEL_TOLERANCE)
        .collect();
    (far.len() > GOLDEN_MAX_DIFFERING_PIXELS).then(|| {
        let (first, _) = far.first().expect("more than none differ");
        let largest = far.iter().map(|&(_, largest)| largest).max().expect("more than none differ");
        format!("{} pixels differ, the first at {first:?}, by up to {largest}", far.len())
    })
}

/// The picture of how the images differ: white where a pixel differs by more than
/// [`GOLDEN_PIXEL_TOLERANCE`], or lies in only one of them, and black elsewhere.
fn difference_image(Comparison { render, expected }: Comparison<'_>) -> RgbaImage {
    let width = render.width().max(expected.width());
    let height = render.height().max(expected.height());
    RgbaImage::from_fn(width, height, |column, row| {
        let ours = render.get_pixel_checked(column, row);
        let theirs = expected.get_pixel_checked(column, row);
        let equal = ours.zip(theirs).is_some_and(|(one, other)| {
            distance(*one, *other).into_iter().all(|channel| channel <= GOLDEN_PIXEL_TOLERANCE)
        });
        if equal { Rgba([0, 0, 0, 255]) } else { Rgba([255, 255, 255, 255]) }
    })
}

/// Where a comparison reads and writes its images.
#[derive(Clone, Copy)]
struct Places<'path> {
    /// The golden image's file.
    golden: &'path Path,
    /// The directory for the images of a failed comparison.
    outputs: &'path Path,
}

/// How `render` is not the golden image, with the images that it leaves in the outputs' directory
/// for a person to look at; `None` if it matches.
fn mismatch(render: &RgbaImage, Places { golden, outputs }: Places<'_>) -> Option<String> {
    let expected = match image::open(golden) {
        Ok(image) => image.into_rgba8(),
        Err(error) => {
            let left = outputs.join("taskui-golden-board-actual.png");
            render.save(&left).expect("the render is written");
            let (missing, seen) = (golden.display(), left.display());
            return Some(format!("{missing} cannot be read: {error}; see {seen}"));
        }
    };
    let comparison = Comparison { render, expected: &expected };
    let how = difference(comparison)?;
    let left = leave_images(outputs, comparison);
    Some(format!("the render is not the golden image {}: {how}; see {left:?}", golden.display()))
}

/// Writes the images of a failed comparison to `directory`, and returns their paths: the expected
/// image, the render and their difference.
fn leave_images(directory: &Path, comparison: Comparison<'_>) -> [PathBuf; 3] {
    let differs = difference_image(comparison);
    [("expected", comparison.expected), ("actual", comparison.render), ("difference", &differs)]
        .map(|(name, image)| {
            let path = directory.join(format!("taskui-golden-board-{name}.png"));
            image.save(&path).expect("the image is written");
            path
        })
}

// Goal: the board looks as the image that a person approved: the lanes' headings, a card in each
// state with its colour, its ID and its state's text, a selected card with its chain and its
// details, and a folded lane. Method: render the state in `BOARD` and compare it with the image,
// which `UPDATE_GOLDEN=1` rewrites first.
#[test]
fn the_board_matches_its_golden_image() {
    let state = snapshot::from_json(BOARD).expect("a valid state");
    let mut window = SceneWindow::open(state.scene(WINDOW), WINDOW)
        .expect("it renders (see src/headless.rs's tests)");
    let render = window.shot().expect("it renders (see src/headless.rs's tests)").image;
    let path = golden("board.png");
    if env::var_os("UPDATE_GOLDEN").is_some_and(|value| value == "1") {
        render.save(&path).expect("the image can be rewritten where the test runs");
    }
    let outputs =
        env::var_os("TEST_UNDECLARED_OUTPUTS_DIR").map_or_else(env::temp_dir, PathBuf::from);
    let differs = mismatch(&render, Places { golden: &path, outputs: &outputs });
    assert!(differs.is_none(), "{}", differs.unwrap_or_default());
}

// Goal: without a golden image, as when a new one is made, the test fails, names the missing file
// and leaves the render, and nothing else; and a render that matches leaves no file.
#[test]
fn a_missing_image_leaves_the_render() {
    let scratch = env::temp_dir().join(format!("taskui-missing-{}", process::id()));
    fs::create_dir_all(&scratch).expect("a directory for the test");
    let render = RgbaImage::from_pixel(3, 2, Rgba([100, 100, 100, 255]));
    let missing = scratch.join("board.png");
    let differs = mismatch(&render, Places { golden: &missing, outputs: &scratch });
    let left = scratch.join("taskui-golden-board-actual.png");
    let image = image::open(&left).expect("the render is left").into_rgba8();
    let files = fs::read_dir(&scratch).expect("the directory").count();
    let same = mismatch(&render, Places { golden: &left, outputs: &scratch });
    let after = fs::read_dir(&scratch).expect("the directory").count();
    fs::remove_dir_all(&scratch).expect("the test's directory is removed");
    let how = differs.expect("there is no image to match");
    assert!(how.starts_with(&format!("{} cannot be read", missing.display())), "{how}");
    assert_eq!(image, render, "the render");
    assert_eq!((files, after), (1, 1), "one file, and none for a match");
    assert_eq!(same, None, "the render matches itself");
}

// Goal: the comparison accepts a render within the tolerance and refuses one past it in any
// channel of one pixel, and one of another size. Its constants are written out here, so that
// loosening one changes this test too.
#[test]
fn one_pixel_past_the_tolerance_differs() {
    let expected = RgbaImage::from_pixel(4, 3, Rgba([100, 100, 100, 200]));
    let mut render = expected.clone();
    render.put_pixel(2, 1, Rgba([116, 84, 100, 184]));
    let within = difference(Comparison { render: &render, expected: &expected });
    assert_eq!(within, None, "16 of 255 is within it");
    for past in
        [[117, 100, 100, 200], [100, 83, 100, 200], [100, 100, 117, 200], [100, 100, 100, 183]]
    {
        render.put_pixel(2, 1, Rgba(past));
        let differs = difference(Comparison { render: &render, expected: &expected });
        let how = differs.expect("17 of 255 is past it");
        assert_eq!(how, "1 pixels differ, the first at (2, 1), by up to 17", "{past:?}");
    }
    let wide = RgbaImage::from_pixel(5, 3, Rgba([100, 100, 100, 200]));
    let sizes = difference(Comparison { render: &wide, expected: &expected });
    assert_eq!(sizes.as_deref(), Some("it is (5, 3) pixels, not (4, 3)"), "another size");
}

// Goal: a failed comparison leaves three images a person can look at: the expected one, the
// render, and one that is white exactly where they differ, a column that only one has included.
#[test]
fn a_failure_leaves_three_images() {
    let scratch = env::temp_dir().join(format!("taskui-golden-{}", process::id()));
    fs::create_dir_all(&scratch).expect("a directory for the test");
    let expected = RgbaImage::from_pixel(2, 2, Rgba([100, 100, 100, 255]));
    let mut render = RgbaImage::from_pixel(3, 2, Rgba([100, 100, 100, 255]));
    render.put_pixel(0, 1, Rgba([100, 117, 100, 255]));
    render.put_pixel(1, 1, Rgba([100, 116, 100, 255]));
    let left = leave_images(&scratch, Comparison { render: &render, expected: &expected });
    let images = left.map(|path| image::open(path).expect("a PNG file").into_rgba8());
    fs::remove_dir_all(&scratch).expect("the test's directory is removed");
    assert_eq!(images[0], expected, "the expected image");
    assert_eq!(images[1], render, "the render");
    let white: Vec<(u32, u32)> = images[2]
        .enumerate_pixels()
        .filter(|(_, _, pixel)| **pixel == Rgba([255, 255, 255, 255]))
        .map(|(column, row, _)| (column, row))
        .collect();
    assert_eq!(white, [(2, 0), (0, 1), (2, 1)], "where they differ");
}
