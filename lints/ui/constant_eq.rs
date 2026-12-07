// UI test for `nami_constant_eq`: a method of a hand-written `PartialEq`, `PartialOrd` or `Ord`
// that reads none of its parameters fires; one that reads its operands, one that reads only one
// (a known gap), a derived one, and another trait's method do not.

use std::cmp::Ordering;
use std::fmt;

// Fires: `eq` that is always true.
struct Always(u32);

impl PartialEq for Always {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

// Fires twice: `eq` and `ne` that are constant.
struct Never(u32);

impl PartialEq for Never {
    fn eq(&self, _: &Self) -> bool {
        false
    }

    fn ne(&self, _: &Self) -> bool {
        true
    }
}

// Fires twice: `partial_cmp` and `cmp` that are constant; `eq` reads its operands.
struct Flat(u32);

impl PartialEq for Flat {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Eq for Flat {}

impl PartialOrd for Flat {
    fn partial_cmp(&self, _other: &Self) -> Option<Ordering> {
        Some(Ordering::Equal)
    }
}

impl Ord for Flat {
    fn cmp(&self, _other: &Self) -> Ordering {
        Ordering::Less
    }
}

// Fires: a comparison with another type.
struct Real(u32);

impl PartialEq<u32> for Real {
    fn eq(&self, _other: &u32) -> bool {
        true
    }
}

// Does not fire: reads both operands.
impl PartialEq for Real {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

// Does not fire: reads one operand only (a known gap).
struct Half(u32);

impl PartialEq for Half {
    fn eq(&self, _other: &Self) -> bool {
        self.0 == 0
    }
}

// Does not fire: derived.
#[derive(PartialEq)]
struct Derived;

// Does not fire: not a comparison.
struct Shown;

impl fmt::Display for Shown {
    fn fmt(&self, _formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        Ok(())
    }
}

fn main() {
    let compared = [
        Always(1) == Always(2),
        Never(1) != Never(2),
        Flat(1) < Flat(2),
        Flat(1).cmp(&Flat(2)) == Ordering::Less,
        Real(1) == 1,
        Real(1) == Real(2),
        Half(1) == Half(2),
        Derived == Derived,
    ];
    println!("{compared:?} {}", Shown);
}
