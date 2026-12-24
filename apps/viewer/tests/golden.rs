//! The golden images of the app, in `tests/golden/`, and their comparison, its tolerance included
//! (ADR-20261217-0004, point 7; ADR-20261222-0830). The code owner owns both.
//!
//! The images are Linux's: they are rendered with Mesa's lavapipe and the font `DejaVu Sans`, which
//! Bazel pins for this test. On macOS only the main thread renders, so the tests are not compiled
//! there.
//!
//! When a view changes on purpose, the test leaves its render in the test's outputs, which Bazel
//! keeps in `.bazel/testlogs/apps/viewer/golden_test/test.outputs/`, or in the temporary directory
//! without Bazel, and names it: look at it, copy it over the image, and the pull request waits
//! for the code owner.
#![cfg(not(target_os = "macos"))]

use std::path::{Path, PathBuf};
use std::{env, fs, process};

use image::{Rgba, RgbaImage};
use viewer::app::State;
use viewer::headless::{measurer, render_state};
use viewer::script;

/// The most that a channel of a pixel may differ from the image's, of 255. It covers how another
/// processor rounds the blending at the edges of lines and glyphs. A line that moves by a pixel
/// differs by far more.
const TOLERANCE: u8 = 16;

/// The images' directory, as cargo runs the test: in the package's directory.
const GOLDEN_CARGO: &str = "tests/golden";

/// The images' directory, as Bazel runs the test: in the root of its runfiles, where the
/// package's `data` lies at its path in the tree.
const GOLDEN_BAZEL: &str = "apps/viewer/tests/golden";

/// The index of an output time of the variable `u` in one block along x, from 0 to 1, with `TIME`
/// and `CELLS` in the place of its time and its count of cells (ADR-20261217-0003). This package
/// does not depend on `ndf`, so the test writes an output's files itself.
const INDEX: &str = r#"[format]
name = "ndf"
major = 1
minor = 0

[output]
name = "field"
kind = "checkpoint"
time = TIME
steps = 0

[problem]
name = "advection"
system = "advection"

[problem.parameters]

[mesh]
coordinates = "cartesian"
lower.x = 0e0
lower.y = 0e0
lower.z = 0e0
upper.x = 1e0
upper.y = 1e0
upper.z = 1e0
cells.x = CELLS
cells.y = 1
cells.z = 1
block_cells.x = CELLS
block_cells.y = 1
block_cells.z = 1
levels = 1

[variable.u]
position = 0
centring = "cell"
type = "f64"

[blocks]
count = 1
record_bytes = 32

[files]
count = 1

[build]
results_version = 1
commit = "0000000000000000000000000000000000000000"
tree = "clean"
rustc = "rustc 0.0.0"
cargo_lock = "0000000000000000"
target = "x86_64-unknown-linux-gnu"
cpu_flags = "+sse2"
combination = "Advection"
different_build = ""
"#;

/// Writes the output time `number` of the output `field` of the run in `run`, at `time`: a
/// triangle of height 1 and half width 0.2 around `time / 2 + 0.25`, at the centres of `cells`
/// cells.
fn write_output(run: &Path, (number, time): (u32, f64), cells: u32) {
    assert!(cells > 1, "a profile has several cells");
    let output = run.join("field").join(format!("{number:06}.ndf"));
    fs::create_dir_all(&output).expect("the output's directory");
    let centre = time / 2.0 + 0.25;
    let averages = (0..cells).map(|cell| {
        let along = (f64::from(cell) + 0.5) / f64::from(cells);
        let height = 1.0 - (along - centre).abs() / 0.2;
        if height > 0.0 { height } else { 0.0 }
    });
    let record_bytes: Vec<u8> = averages.flat_map(f64::to_le_bytes).collect();
    let index = INDEX.replace("TIME", &format!("{time:e}")).replace("CELLS", &cells.to_string());
    // One record: the key, the file, the offset and the length.
    let record = [0, 0, 0, u64::from(cells) * 8].map(u64::to_le_bytes).concat();
    let table = [&b"NDFBLOCK"[..], &record].concat();
    for (name, bytes) in [
        ("index.toml", index.into_bytes()),
        ("configuration.toml", b"[advection]\n".to_vec()),
        ("blocks", table),
        ("data-000", record_bytes),
    ] {
        fs::write(output.join(name), bytes).expect("the output's file is written");
    }
}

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

/// How the render differs from the expected image by more than [`TOLERANCE`]; `None` if it does
/// not.
fn difference(Comparison { render, expected }: Comparison<'_>) -> Option<String> {
    if render.dimensions() != expected.dimensions() {
        let (sizes, wanted) = (render.dimensions(), expected.dimensions());
        return Some(format!("it is {sizes:?} pixels, not {wanted:?}"));
    }
    let far = |(ours, theirs): (&Rgba<u8>, &Rgba<u8>)| {
        ours.0.iter().zip(&theirs.0).any(|(one, other)| one.abs_diff(*other) > TOLERANCE)
    };
    let pairs = render.enumerate_pixels().zip(expected.pixels());
    let mut places = pairs
        .filter(|&((_, _, ours), theirs)| far((ours, theirs)))
        .map(|((column, row, _), _)| (column, row));
    let first = places.next()?;
    Some(format!("{} pixels differ, the first at {first:?}", places.count() + 1))
}

// Goal: the profile view looks as the image that a person approved: two runs of different cells
// as steps over one another, a legend with an entry for each, and the slider at the second of three
// times. Method: write a run of 16 cells and one of 64 with outputs at 0, 0.5 and 1, open them by a
// script, move the slider to 0.5, and compare the window's render with the image.
#[test]
fn the_profile_view_matches_its_golden_image() {
    let scratch = env::temp_dir().join(format!("viewer-golden-{}", process::id()));
    let [coarse, fine] = [("coarse", 16), ("fine", 64)].map(|(name, cells)| {
        let run = scratch.join(name);
        for output in [(0, 0.0), (1, 0.5), (2, 1.0)] {
            write_output(&run, output, cells);
        }
        run
    });
    let text = format!("profile field u {} {}\ntime 1\n", coarse.display(), fine.display());
    let actions = script::parse(&text).expect("two actions");
    let steps = script::run(State::initial(), &actions, &scratch, &measurer());
    let shown = steps.expect("the script runs").pop().expect("two steps").state;
    let render = render_state(shown).expect("it renders (see src/headless.rs's tests)").image;
    fs::remove_dir_all(&scratch).expect("the test's directory is removed");

    let path = golden("profile.png");
    let differs = match image::open(&path) {
        Ok(image) => difference(Comparison { render: &render, expected: &image.into_rgba8() }),
        Err(error) => Some(format!("{} cannot be read: {error}", path.display())),
    };
    if let Some(how) = differs {
        let outputs = env::var_os("TEST_UNDECLARED_OUTPUTS_DIR").map(PathBuf::from);
        let left = outputs.unwrap_or_else(env::temp_dir).join("viewer-golden-profile.png");
        render.save(&left).expect("the render is written");
        panic!("the render, left in {}, is not the golden image: {how}", left.display());
    }
}

// Goal: the comparison accepts a render within the tolerance and refuses one past it in any
// channel of one pixel, and one of another size.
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
        assert_eq!(how, "1 pixels differ, the first at (2, 1)", "{past:?}");
    }
    let wide = RgbaImage::from_pixel(5, 3, Rgba([100, 100, 100, 200]));
    let sizes = difference(Comparison { render: &wide, expected: &expected });
    assert_eq!(sizes.as_deref(), Some("it is (5, 3) pixels, not (4, 3)"), "another size");
}
