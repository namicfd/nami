//! Spike runtime for mutant schemata. Generated into the scratch copy only.
//!
//! The control file's path is baked in, so child processes whose environment a test cleared
//! still see the same mode. Contents: `off`, `run <id>` or `trace <dir>`.
extern crate std;
use std::io::Write as _;
use std::string::String;
use std::sync::{Mutex, OnceLock};
use std::vec::Vec;

const CONTROL: &str = "@CONTROL@";

enum Mode {
    Off,
    Run(u32),
    Trace(String),
}

static MODE: OnceLock<Mode> = OnceLock::new();
static SEEN: Mutex<Vec<u32>> = Mutex::new(Vec::new());

fn mode() -> &'static Mode {
    MODE.get_or_init(|| {
        let text = std::fs::read_to_string(CONTROL).unwrap_or_default();
        let mut words = text.split_whitespace();
        match (words.next(), words.next()) {
            (Some("run"), Some(id)) => Mode::Run(id.parse().unwrap_or(0)),
            (Some("trace"), Some(dir)) => Mode::Trace(String::from(dir)),
            _ => Mode::Off,
        }
    })
}

fn record(dir: &str, id: u32) {
    let Ok(mut seen) = SEEN.lock() else { return };
    if seen.contains(&id) {
        return;
    }
    seen.push(id);
    let path = std::format!("{dir}/{}.trace", std::process::id());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{id}");
    }
}

/// Whether mutant `id` is the active one (records reach in trace mode).
pub fn m(id: u32) -> bool {
    match mode() {
        Mode::Off => false,
        Mode::Run(a) => *a == id,
        Mode::Trace(dir) => {
            record(dir, id);
            false
        }
    }
}

/// The active mutant among `ids`, or 0 (records reach of all of them in trace mode).
pub fn sel(ids: &[u32]) -> u32 {
    match mode() {
        Mode::Off => 0,
        Mode::Run(a) => {
            if ids.contains(a) {
                *a
            } else {
                0
            }
        }
        Mode::Trace(dir) => {
            for id in ids {
                record(dir, *id);
            }
            0
        }
    }
}
