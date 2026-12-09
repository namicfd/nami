// UI test for `nami_test_gate_in_body`: a `test` predicate inside a body that is not test code,
// a function body or a `const`'s or `static`'s initialiser, fires, as an attribute, a `cfg_attr`
// that applies a `cfg`, or a `cfg!`, also inside another macro's call, in methods, closures,
// nested functions, items and associated `const`s, and under a `cfg` that also builds outside
// tests; one in test code, one outside any body, other predicates, and a `cfg_attr` that applies
// no `cfg` do not.

// Fires five times: a condition, a statement built only for tests, a `cfg!` inside another
// macro's call, a match arm, and an attribute inside another macro's call.
fn step(value: u32) -> u32 {
    if cfg!(test) {
        return 0;
    }
    #[cfg(test)]
    let value = value + 1;
    let shown = format!("{}", cfg!(any(test, debug_assertions)));
    let next = match value {
        #[cfg(not(test))]
        7 => 8,
        _ => value,
    };
    println!("{}", {
        #[cfg(test)]
        let next = 0;
        next
    });
    next + u32::try_from(shown.len()).unwrap_or(0)
}

struct Point {
    across: u32,
    along: u32,
}

// Fires seven times: an expression statement, two fields, a closure, a nested function, an item,
// and a `cfg_attr` that applies a `cfg`.
fn shapes(value: u32) -> Point {
    #[cfg(test)]
    println!("testing");
    let point = Point {
        #[cfg(not(test))]
        across: value,
        #[cfg(test)]
        across: 0,
        along: value,
    };
    let doubled = |number: u32| if cfg!(test) { number } else { number * 2 };
    fn nested() -> bool {
        cfg!(test)
    }
    #[cfg(test)]
    struct Probe;
    #[cfg_attr(test, cfg(any()))]
    let along = doubled(point.along);
    Point { across: point.across, along: along + u32::from(nested()) }
}

struct Counter;

impl Counter {
    // Fires: in an associated `const`.
    const LIMIT: u32 = if cfg!(test) { 1 } else { 2 };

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

// Fires: `any(test, unix)` also builds outside tests, so the function is not test code.
#[cfg(any(test, unix))]
fn shipped_on_unix() -> bool {
    cfg!(test)
}

// Fires: so does `any(test, feature = "x")`.
#[cfg(any(test, feature = "x"))]
fn shipped_with_feature() -> bool {
    cfg!(test)
}

// Does not fire: `all(test, unix)` implies `test`, so the function is test code.
#[cfg(all(test, unix))]
fn testing_on_unix() -> bool {
    cfg!(test)
}

// Does not fire: a `cfg_attr` that applies no `cfg` changes attributes only.
fn hinted() -> u32 {
    #[cfg_attr(test, inline)]
    fn inner() -> u32 {
        1
    }
    inner()
}

// Does not fire: other predicates.
fn platform() -> bool {
    cfg!(unix) && cfg!(debug_assertions)
}

// Fires twice: a `const` and a `static` ship like a function's body.
const TESTING: bool = cfg!(test);
static SHOWN: &str = if cfg!(test) { "test" } else { "shipped" };

// Does not fire: a `const` under `#[cfg(test)]` is test code.
#[cfg(test)]
const TEST_ONLY: bool = cfg!(test);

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
    let point = shapes(2);
    println!(
        "{} {} {} {} {} {} {} {} {} {} {}",
        step(1),
        counter.next(),
        counter.open(),
        shipped_on_unix(),
        platform(),
        TESTING,
        SHOWN,
        Counter::LIMIT,
        hinted(),
        point.across,
        point.along
    );
}
