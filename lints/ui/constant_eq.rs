// UI test for `nami_constant_eq`: a method of a hand-written `PartialEq`, `PartialOrd` or `Ord`
// fires when it reads none of its parameters, when it leaves one of two operands of one type
// unread, or when every way out is the same constant, also when its tail is or ends in a `return`,
// and in an `impl` that a `macro_rules!` writes; one that reads its operands, one with two
// different exits, a derived one, and another trait's method do not.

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

// Fires: a comparison with another type that reads neither operand.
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

// Fires: reads one of two operands of one type.
struct Half(u32);

impl PartialEq for Half {
    fn eq(&self, _other: &Self) -> bool {
        self.0 == 0
    }
}

// Fires: the typo that compares `self` with itself.
struct Typo(u32);

impl PartialEq for Typo {
    fn eq(&self, _other: &Self) -> bool {
        self.0 == self.0
    }
}

// Fires: reads the operand only to throw it away, and returns a constant.
struct Discard(u32);

impl PartialEq for Discard {
    fn eq(&self, other: &Self) -> bool {
        let _ = (self, other);
        true
    }
}

// Fires twice: a body whose last statement is a `return` of a constant, and one whose tail is
// such a `return`. rustfmt writes a `return` at the tail as a statement, so a macro writes the
// tail form.
struct Returned(u32);

impl PartialEq for Returned {
    fn eq(&self, other: &Self) -> bool {
        let _ = (self, other);
        return true;
    }
}

macro_rules! give {
    ($value:expr) => {
        (return $value)
    };
}

struct Given(u32);

impl PartialEq for Given {
    fn eq(&self, other: &Self) -> bool {
        let _ = (self, other);
        give!(true)
    }
}

// Fires: a body whose tail is a block that ends in a `return` of a constant.
struct Nested(u32);

impl PartialEq for Nested {
    fn eq(&self, other: &Self) -> bool {
        let _ = (self, other);
        {
            return true;
        }
    }
}

// Fires: an `impl` that a `macro_rules!` writes.
macro_rules! constant_eq {
    ($name:ident) => {
        impl PartialEq for $name {
            fn eq(&self, _other: &Self) -> bool {
                true
            }
        }
    };
}

struct Written(u32);

constant_eq!(Written);

// Does not fire: two different exits, one of which reads the operands.
struct Early(u32, u32);

impl PartialEq for Early {
    fn eq(&self, other: &Self) -> bool {
        if self.0 != other.0 {
            return false;
        }
        self.1 == other.1
    }
}

// Does not fire: a body without statements whose tail differs from its `return`.
struct Tail(u32);

impl PartialEq for Tail {
    fn eq(&self, other: &Self) -> bool {
        if self.0 == other.0 { return true } else { false }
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
        Typo(1) == Typo(2),
        Discard(1) == Discard(2),
        Returned(1) == Returned(2),
        Given(1) == Given(2),
        Nested(1) == Nested(2),
        Written(1) == Written(2),
        Early(1, 2) == Early(1, 3),
        Tail(1) == Tail(2),
        Derived == Derived,
    ];
    println!("{compared:?} {}", Shown);
}
