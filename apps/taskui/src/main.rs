//! `taskui <png>`: renders the fixed board headlessly and writes it to the PNG path given.
//!
//! It renders on the main thread, which macOS's headless renderer needs. It exits non-zero on
//! any failure, a render of one colour included, so a run is judged by its exit code.

use std::env;
use std::process::ExitCode;

use taskui::board;
use taskui::headless::{WINDOW, render_drawn};

fn main() -> ExitCode {
    let output = match taskui::output_path(env::args()) {
        Ok(output) => output,
        Err(usage) => {
            eprintln!("{usage}");
            return ExitCode::FAILURE;
        }
    };
    let shot = match render_drawn(&board::fixed(), WINDOW) {
        Ok(shot) => shot,
        Err(error) => {
            eprintln!("taskui: {error:#}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = shot.image.save(&output) {
        eprintln!("taskui: cannot write {output}: {error}");
        return ExitCode::FAILURE;
    }
    println!("wrote {output} ({}x{})", shot.image.width(), shot.image.height());
    ExitCode::SUCCESS
}
