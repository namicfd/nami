// UI test for `nami_constant_eq` on the forms of exits and operands that the main case does not
// hold. A method that reads its operands fires when its one way out is a constant path, a
// constructor of constants or a negated constant. It does not fire when its ways out differ, when
// its way out is a local, a call of a function, of a closure or of a function that a field holds,
// or a constructor of something that is no constant, or when it has no way out; nor does a
// comparison with another type that reads one operand only.

use std::cmp::Ordering;

// Fires twice: `partial_cmp` returns a constructor of constants, and `cmp` a constant path.
struct Pathed(u32);

impl PartialEq for Pathed {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Eq for Pathed {}

impl PartialOrd for Pathed {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        let _ = (self, other);
        Some(Ordering::Equal)
    }
}

impl Ord for Pathed {
    fn cmp(&self, other: &Self) -> Ordering {
        let _ = (self, other);
        Ordering::Less
    }
}

// Does not fire: a constructor of something that is no constant.
struct Wrapped(u32);

impl PartialEq for Wrapped {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl PartialOrd for Wrapped {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.0.cmp(&other.0))
    }
}

// Fires: a negated constant.
struct Negated(u32);

impl PartialEq for Negated {
    fn eq(&self, other: &Self) -> bool {
        let _ = (self, other);
        !false
    }
}

// Does not fire: a local.
struct Local(u32);

impl PartialEq for Local {
    fn eq(&self, other: &Self) -> bool {
        let same = self.0 == other.0;
        same
    }
}

// Does not fire: a call of a function.
fn always() -> bool {
    true
}

struct Called(u32);

impl PartialEq for Called {
    fn eq(&self, other: &Self) -> bool {
        let _ = (self, other);
        always()
    }
}

// Does not fire: a call of a closure.
struct Closure(u32);

impl PartialEq for Closure {
    fn eq(&self, other: &Self) -> bool {
        let _ = (self, other);
        (|| true)()
    }
}

// Does not fire: a call of a function that a field holds.
struct Hooked {
    same: fn() -> bool,
}

impl PartialEq for Hooked {
    fn eq(&self, other: &Self) -> bool {
        let _ = other;
        (self.same)()
    }
}

// Does not fire: two different constants.
struct Two(u32);

impl PartialEq for Two {
    fn eq(&self, other: &Self) -> bool {
        if self.0 == other.0 {
            return false;
        }
        true
    }
}

// Does not fire: no way out, as the body only panics.
struct Diverges(u32);

impl PartialEq for Diverges {
    fn eq(&self, other: &Self) -> bool {
        let _ = (self, other);
        panic!("never compared")
    }
}

// Does not fire: a comparison with another type that reads one operand only.
struct Meters(u32);

impl PartialEq<u32> for Meters {
    fn eq(&self, other: &u32) -> bool {
        *other == 1
    }
}

fn main() {}
