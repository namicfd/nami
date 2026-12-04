//! The dylint driver: rustc with the libraries in `DYLINT_LIBS` loaded, as `cargo dylint`
//! generates it.
#![feature(rustc_private)]

extern crate rustc_driver;

use std::env;

fn main() -> anyhow::Result<()> {
    let arguments: Vec<String> = env::args().collect();
    dylint_driver::dylint_driver(&arguments)
}
