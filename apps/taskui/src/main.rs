//! The app's commands, all but `open` headless:
//!
//! - `taskui open [--board <state.json>]` opens a window on the desktop and runs until it is closed
//!   ([`taskui::window`]). It reads the plans and claims, or that file, again every 30 seconds and
//!   for the key `r` ([`taskui::live`]);
//! - `taskui <png>` renders the fixed board and writes it to the PNG path given;
//! - `taskui state` prints the board of the plans in this checkout and the claims on the remote as
//!   one line of JSON ([`taskui::model`]). The remote is `origin`, or `$NAMI_TASK_REMOTE`, as for
//!   `cargo xtask task status`, and like it the command fetches the claims;
//! - `taskui shot [--board <state.json>] --out <file.png>` renders a state ([`taskui::snapshot`]):
//!   the one in that file, or the board that `taskui state` prints;
//! - `taskui script <steps.json> [--board <state.json>] --out <dir>` runs a script of actions
//!   ([`taskui::script`]) from such a state. After each it writes the render, the state and the
//!   text snapshot to the directory, which it creates if it is missing, as `<n>.png`,
//!   `<n>.state.json` and `<n>.snapshot.txt`, where `<n>` is the action's place, from `01`. If an
//!   action fails, the files of those before it stay. So do files that an earlier run left there:
//!   give each run a directory of its own.
//!
//! In each direction, a PNG has two pixels for each logical pixel, in which a text snapshot gives
//! its places: what lies at `16,108` there is at 32, 216 in the picture.
//!
//! It renders on the main thread, which macOS's headless renderer needs. It exits non-zero on
//! any failure, a render of one colour included if a whole card lies in the window, so a run is
//! judged by its exit code.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs};

use anyhow::{Context as _, Result, anyhow};
use task_model::plan::PLANS_DIRECTORY;
use taskui::app::{self, State, View};
use taskui::headless::{SceneWindow, Shot, WINDOW, refuse_blank, render};
use taskui::live::{self, Source};
use taskui::{Command, Options, board, model, script, snapshot, window};

fn main() -> ExitCode {
    let done = match taskui::command(env::args()) {
        Ok(Command::Open(board)) => {
            start(board.as_deref()).and_then(|(state, source)| window::run(state, source))
        }
        Ok(Command::State) => print_state(),
        Ok(Command::Render(output)) => write_render(&output),
        Ok(Command::Shot(options)) => write_shot(&options),
        Ok(Command::Script { steps, options }) => run_script(Path::new(&steps), &options),
        Err(usage) => {
            eprintln!("{usage}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = done {
        eprintln!("taskui: {error:#}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// Renders the fixed board to the PNG file `output`.
fn write_render(output: &str) -> Result<()> {
    let rendered = render(&board::fixed(), WINDOW).context("cannot render the board")?;
    let shot = refuse_blank(rendered).map_err(|reason| anyhow!(reason))?;
    save(&shot, Path::new(output))
}

/// Writes `shot` to the PNG file `output`.
fn save(shot: &Shot, output: &Path) -> Result<()> {
    let file = output.display();
    shot.image.save(output).with_context(|| format!("cannot write {file}"))?;
    println!("wrote {file} ({}x{})", shot.image.width(), shot.image.height());
    Ok(())
}

/// Renders the state that `options` name to their PNG file.
fn write_shot(options: &Options) -> Result<()> {
    let (state, _) = start(options.board.as_deref())?;
    let scene = state.scene(app::WINDOW);
    let shot = SceneWindow::open(scene, app::WINDOW)?.shot().context("cannot render the state")?;
    save(&shot, Path::new(&options.output))
}

/// Runs the script in the file `steps` on one window, from the state that `options` name, and
/// writes the files of each step to their directory before the next step runs.
fn run_script(steps: &Path, options: &Options) -> Result<()> {
    let text = read(steps)?;
    let actions = script::parse(&text).with_context(|| steps.display().to_string())?;
    let (first, source) = start(options.board.as_deref())?;
    let directory = Path::new(&options.output);
    fs::create_dir_all(directory)
        .with_context(|| format!("cannot create {}", directory.display()))?;
    let mut shown = SceneWindow::open(first.scene(app::WINDOW), app::WINDOW)?;
    let step = |state: &State, action: &app::Action| live::step(state, action, &source);
    let _: State = script::run_with(first, &actions, step, |place, state| {
        let scene = state.scene(app::WINDOW);
        for (suffix, content) in
            [("state.json", snapshot::to_json(state)), ("snapshot.txt", snapshot::text(&scene))]
        {
            let file = directory.join(format!("{place:02}.{suffix}"));
            fs::write(&file, content)
                .with_context(|| format!("cannot write {}", file.display()))?;
        }
        shown.show(scene)?;
        let shot = shown.shot().context("cannot render the state")?;
        save(&shot, &directory.join(format!("{place:02}.png")))
    })?;
    Ok(())
}

/// The state in the file `board`, or else the board of the checkout as the app starts, and where a
/// refresh reads its board.
fn start(board: Option<&str>) -> Result<(State, Source)> {
    let Some(path) = board else {
        let source = checkout()?;
        return Ok((State::new(source.read()?, View::initial())?, source));
    };
    let state = snapshot::from_json(&read(Path::new(path))?).with_context(|| path.to_owned())?;
    Ok((state, Source::File(PathBuf::from(path))))
}

/// The text of the file `path`.
fn read(path: &Path) -> Result<String> {
    fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))
}

/// Prints the board of the checkout.
fn print_state() -> Result<()> {
    print!("{}", model::to_json(&checkout()?.read()?));
    Ok(())
}

/// The checkout around the current directory, which is the nearest directory, from the current one
/// up, that holds plans, and its remote.
fn checkout() -> Result<Source> {
    let current = env::current_dir().context("cannot read the current directory")?;
    let root = current
        .ancestors()
        .find(|directory| directory.join(PLANS_DIRECTORY).is_dir())
        .with_context(|| format!("no {PLANS_DIRECTORY} at or above {}", current.display()))?;
    let remote = env::var("NAMI_TASK_REMOTE").unwrap_or_else(|_| "origin".to_owned());
    Ok(Source::Checkout { git: PathBuf::from("git"), root: root.to_owned(), remote })
}
