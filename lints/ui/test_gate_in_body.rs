// UI test for `nami_test_gate_in_body`: a `test` predicate inside a function that is not test
// code fires, as an attribute or as a `cfg!`, also inside another macro's call and in methods;
// one in test code, one outside a function body, and other predicates do not.

// Fires four times: a condition, a statement built only for tests, a `cfg!` inside another
// macro's call, and a match arm.
fn step(value: u32) -> u32 {
    if cfg!(test) {
        return 0;
    }
    #[cfg(test)]
    let value = value + 1;
    let shown = format!("{}", cfg!(any(test, miri)));
    let next = match value {
        #[cfg(not(test))]
        7 => 8,
        _ => value,
    };
    next + u32::try_from(shown.len()).unwrap_or(0)
}

struct Counter;

impl Counter {
    // Fires: in a method.
    fn next(&self) -> bool {
        cfg!(all(test, unix))
    }
}

trait Gate {
    // Fires: in a trait's default method.
    fn open(&self) -> bool {
        cfg!(test)
    }
}

impl Gate for Counter {}

// Does not fire: other predicates.
fn platform() -> bool {
    cfg!(unix) && cfg!(debug_assertions)
}

// Does not fire: outside a function body (a known gap).
const TESTING: bool = cfg!(test);

// Does not fire: a function under `#[cfg(test)]` is test code, and its attribute is outside any
// function body.
#[cfg(test)]
fn helper() -> u32 {
    if cfg!(test) { 1 } else { 2 }
}

// Does not fire: a test, and a test module.
// Goal: a test may branch on `test`; the lint leaves it alone.
#[test]
fn top() {
    assert!(cfg!(test), "runs under test");
}

#[cfg(test)]
mod tests {
    fn helper() -> bool {
        cfg!(test)
    }

    // Goal: a statement under `#[cfg(test)]` in a test is not reported.
    #[test]
    fn checks() {
        #[cfg(test)]
        let ready = helper();
        assert!(ready, "the helper runs under test");
    }
}

fn main() {
    let counter = Counter;
    println!("{} {} {} {} {}", step(1), counter.next(), counter.open(), platform(), TESTING);
}
