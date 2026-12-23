//! The app's commands, both headless:
//!
//! - `taskui <png>` renders the fixed board and writes it to the PNG path given;
//! - `taskui state` prints the board of the plans in this checkout and the claims on the remote as
//!   one line of JSON ([`taskui::model`]). The remote is `origin`, or `$NAMI_TASK_REMOTE`, as for
//!   `cargo xtask task status`, and like it the command fetches the claims.
//!
//! It renders on the main thread, which macOS's headless renderer needs. It exits non-zero on
//! any failure, a render of one colour included, so a run is judged by its exit code.

use std::env;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context as _, Result, anyhow};
use task_model::claims::Checkout;
use task_model::plan::PLANS_DIRECTORY;
use taskui::headless::{WINDOW, refuse_blank, render};
use taskui::{Command, board, model};

fn main() -> ExitCode {
    let done = match taskui::command(env::args()) {
        Ok(Command::State) => print_state(),
        Ok(Command::Render(output)) => write_render(&output),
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
    shot.image.save(output).with_context(|| format!("cannot write {output}"))?;
    println!("wrote {output} ({}x{})", shot.image.width(), shot.image.height());
    Ok(())
}

/// Prints the board of the checkout around the current directory: the nearest directory, from
/// the current one up, that holds plans.
fn print_state() -> Result<()> {
    let current = env::current_dir().context("cannot read the current directory")?;
    let root = current
        .ancestors()
        .find(|directory| directory.join(PLANS_DIRECTORY).is_dir())
        .with_context(|| format!("no {PLANS_DIRECTORY} at or above {}", current.display()))?;
    let remote = env::var("NAMI_TASK_REMOTE").unwrap_or_else(|_| "origin".to_owned());
    let checkout = Checkout { git: Path::new("git"), root };
    print!("{}", model::to_json(&model::Board::read(checkout, &remote)?));
    Ok(())
}
