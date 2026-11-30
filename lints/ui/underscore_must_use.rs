// UI test for `nami_underscore_must_use`: a `#[must_use]` value bound to an `_name` fires; a
// value without `#[must_use]`, a handled one, and the bare `_` (clippy's case) do not.

use std::io::Write;

fn fallible() -> Result<u32, String> {
    Ok(1)
}

fn plain() -> u32 {
    2
}

#[must_use]
fn counted() -> u32 {
    3
}

#[must_use]
struct Token;

struct Sink;

impl Sink {
    #[must_use]
    fn flushed(&self) -> bool {
        true
    }

    fn written(&self) -> usize {
        4
    }
}

// A `let` that a macro writes is seen too. Its note in the expected output reads `b$DIRlds` for
// `builds`: the UI harness replaces the directory name `ui` with `$DIR` inside words too.
macro_rules! bind_fallible {
    () => {
        let _bound = fallible();
    };
}

// Each `let` here drops a `#[must_use]` value unread.
fn fires(sink: &Sink, buffer: &mut Vec<u8>) {
    let _written = buffer.write_all(b"payload");
    let _result = fallible();
    let mut _mutable = fallible();
    let _typed: Result<u32, String> = fallible();
    let __double = fallible();
    let _pair = (fallible(), 1);
    let _token = Token;
    let _count = counted();
    let _flushed = sink.flushed();
    let _array = [fallible()];
    let _formatted = write!(buffer, "{}", 5);
    bind_fallible!();
}

// Nothing here drops a `#[must_use]` value under an `_name`.
fn silent(sink: &Sink) -> Result<u32, String> {
    let _unwrapped = fallible()?;
    let _plain = plain();
    let _length = sink.written();
    let handled = fallible();
    let _uninitialised: Result<u32, String>;
    let _ = fallible();
    match handled {
        Ok(value) => Ok(value + _unwrapped + _plain),
        Err(error) => Err(error),
    }
}

fn main() {
    let mut buffer = Vec::new();
    fires(&Sink, &mut buffer);
    assert!(silent(&Sink).is_ok(), "the silent cases succeed");
}
