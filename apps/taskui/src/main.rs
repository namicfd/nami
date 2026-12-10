//! `taskui <png>`: renders the fixed board headlessly and writes it to the PNG path given.
//!
//! It renders on the main thread, which macOS's headless renderer needs. It exits non-zero on
//! any failure, a render of one colour included, so a run is judged by its exit code.

use std::env;
use std::process::ExitCode;

use taskui::board;
use taskui::headless::{WINDOW, refuse_blank, render};

fn main() -> ExitCode {
    let output = match taskui::output_path(env::args()) {
        Ok(output) => output,
        Err(usage) => {
            eprintln!("{usage}");
            return ExitCode::FAILURE;
        }
    };
    let rendered = match render(&board::fixed(), WINDOW) {
        Ok(shot) => shot,
        Err(error) => {
            eprintln!("taskui: cannot render the board: {error:#}");
            return ExitCode::FAILURE;
        }
    };
    let shot = match refuse_blank(rendered) {
        Ok(shot) => shot,
        Err(reason) => {
            eprintln!("taskui: {reason}");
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
