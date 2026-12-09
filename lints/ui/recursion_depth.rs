// UI test for `nami_recursion`: chains of calls that end, one just within the search's depth
// bound of 500 calls and one just past it. Each `<Option<T> as Step>::step` calls `T::step`,
// so a chain is as long as its type is deep.
#![recursion_limit = "1024"]

trait Step {
    fn step();
}

impl Step for () {
    fn step() {}
}

impl<T: Step> Step for Option<T> {
    fn step() {
        T::step();
    }
}

type Deeper2<T> = Option<Option<T>>;
type Deeper8<T> = Deeper2<Deeper2<Deeper2<Deeper2<T>>>>;
type Deeper32<T> = Deeper8<Deeper8<Deeper8<Deeper8<T>>>>;
type Deeper128<T> = Deeper32<Deeper32<Deeper32<Deeper32<T>>>>;

// 498 `Option`s: 384 + 96 + 16 + 2.
type Depth498 =
    Deeper128<Deeper128<Deeper128<Deeper32<Deeper32<Deeper32<Deeper8<Deeper8<Deeper2<()>>>>>>>>>;

// Not reported: the chain from `within_the_bound` calls 498 `Option` steps and then `()`'s, 499
// calls deep, so the search never expands an instance 500 calls from its start.
fn within_the_bound() {
    <Depth498 as Step>::step();
}

// Reported: one `Option` more, so `()`'s step is 500 calls deep, and the search stops there.
fn past_the_bound() {
    <Option<Depth498> as Step>::step();
}

fn main() {
    within_the_bound();
    past_the_bound();
}
