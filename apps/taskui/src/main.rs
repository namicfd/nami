//! `taskui <png>`: renders the fixed board headlessly and writes it to the PNG path given.
//!
//! It renders on the main thread, which macOS's headless renderer needs. It exits non-zero on
//! any failure, a render of one colour included, so a run is judged by its exit code.

use std::env;
use std::process::ExitCode;

use taskui::board;
use taskui::headless::{WINDOW, is_one_colour, render};

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let [output] = arguments.as_slice() else {
        eprintln!("usage: taskui <png>: renders the fixed board to that PNG file");
        return ExitCode::FAILURE;
    };
    if output.is_empty() {
        eprintln!("usage: taskui <png>: the PNG path is empty");
        return ExitCode::FAILURE;
    }
    let shot = match render(&board::fixed(), WINDOW) {
        Ok(shot) => shot,
        Err(error) => {
            eprintln!("taskui: cannot render the board: {error:#}");
            return ExitCode::FAILURE;
        }
    };
    if is_one_colour(&shot.image) {
        eprintln!("taskui: the board rendered as one colour: nothing was drawn");
        return ExitCode::FAILURE;
    }
    if let Err(error) = shot.image.save(output) {
        eprintln!("taskui: cannot write {output}: {error}");
        return ExitCode::FAILURE;
    }
    println!("wrote {output} ({}x{})", shot.image.width(), shot.image.height());
    ExitCode::SUCCESS
}
