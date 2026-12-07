// expect: clippy::disallowed_methods
// One call of each method that `disallowed-methods` in clippy.toml bans.

/// Calls every banned float method once.
pub fn transcendental(x: f64) -> [f64; 26] {
    [
        x.sqrt(),
        x.cbrt(),
        x.exp(),
        x.exp2(),
        x.exp_m1(),
        x.ln(),
        x.log(2.0),
        x.log2(),
        x.log10(),
        x.ln_1p(),
        x.powf(x),
        x.powi(3),
        x.hypot(x),
        x.sin(),
        x.cos(),
        x.tan(),
        x.sin_cos().0,
        x.asin(),
        x.acos(),
        x.atan(),
        x.atan2(x),
        x.sinh(),
        x.cosh(),
        x.tanh(),
        x.algebraic_add(x),
        x.algebraic_sub(x),
    ]
}

/// Calls the rest of the banned float methods once.
pub fn algebraic(x: f64) -> [f64; 3] {
    [x.algebraic_mul(x), x.algebraic_div(x), x.algebraic_rem(x)]
}

/// Reads both wall clocks.
pub fn clocks() -> (std::time::Instant, std::time::SystemTime) {
    (std::time::Instant::now(), std::time::SystemTime::now())
}

/// Selects with each banned float method once.
pub fn selection(x: f64) -> ([f64; 3], bool) {
    ([x.min(1.0), x.max(1.0), x.clamp(0.0, 1.0)], x.is_nan())
}

/// Ends the process with `exit`.
pub fn exits() -> ! {
    std::process::exit(1)
}

/// Ends the process with `abort`.
pub fn aborts() -> ! {
    std::process::abort()
}

/// Forgets a value, spawns two detached threads and leaks a box.
pub fn escapes(value: String, boxed: Box<u32>) -> &'static mut u32 {
    std::mem::forget(value);
    let _handle: std::thread::JoinHandle<()> = std::thread::spawn(|| ());
    let _named: std::io::Result<std::thread::JoinHandle<()>> =
        std::thread::Builder::new().name("worker".to_owned()).spawn(|| ());
    Box::leak(boxed)
}

/// Leaks a vector and a string.
pub fn leaks(values: Vec<u32>, text: String) -> (&'static mut [u32], &'static mut str) {
    (values.leak(), text.leak())
}
