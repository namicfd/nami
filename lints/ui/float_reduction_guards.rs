// UI test for `nami_float_reduction`: cases that each decide one check of the lint, so that a
// change to that check changes the output. They cover the recognition of `Iterator`'s methods, of
// the float `mul_add` and of the arithmetic methods, the kinds of fold function, and each part of
// the selection exemption. Each reported fold is an argmin or argmax that the exemption would
// cover but for the one thing its comment names.

use std::iter::Sum;
use std::ops::{Add, Sub};

// Not reported: a method that is only named `sum`, called. It is not `Iterator`'s.
struct Ledger {
    balance: f64,
}

impl Ledger {
    fn sum(&self) -> f64 {
        self.balance
    }
}

fn ledger_sum(ledger: &Ledger) -> f64 {
    ledger.sum()
}

// Not reported: a sum into a type of the crate's own that holds a float. The lint sees only a
// float, or an `Option` or `Result` of one; such a type's `Sum` decides how it adds.
struct Meters<T>(T);

impl Sum<f64> for Meters<f64> {
    fn sum<I: Iterator<Item = f64>>(values: I) -> Self {
        Meters(values.fold(f64::NEG_INFINITY, f64::max))
    }
}

fn sum_into_a_wrapper(values: &[f64]) -> Meters<f64> {
    values.iter().copied().sum::<Meters<f64>>()
}

// Not reported: a free function that is only named `mul_add`, with the accumulator third. It is
// not the float `mul_add`, so the accumulator is no addend.
fn mul_add(value: f64, steps: u32, total: f64) -> f64 {
    value.max(total).max(f64::from(steps))
}

fn fold_local_mul_add(values: &[f64]) -> f64 {
    values.iter().fold(0.0, |total, &value| mul_add(value, 2, total))
}

// Not reported: another method of the float type with the accumulator third. Only `mul_add`
// adds its third operand.
fn fold_clamped(values: &[f64]) -> f64 {
    values.iter().fold(f64::INFINITY, |least, &value| value.clamp(f64::NEG_INFINITY, least))
}

// Not reported: an argmax whose branch is a `return` expression, not a statement. The `return`
// diverges, and its value is checked as an exit.
fn fold_argmax_returning_in_a_branch(values: &[f64]) -> f64 {
    values.iter().fold(
        f64::NEG_INFINITY,
        |best, &value| if value - best > 0.0 { return value } else { best },
    )
}

// Not reported: an argmax that compares with the result of a function called by its path, which
// takes no `&mut`.
fn limit() -> f64 {
    0.0
}

fn fold_argmax_against_a_function(values: &[f64]) -> f64 {
    values
        .iter()
        .fold(f64::NEG_INFINITY, |best, &value| if value - best > limit() { value } else { best })
}

// Not reported: an argmin that subtracts with the method `sub`, a difference like `-`.
fn fold_argmin_with_the_sub_method(values: &[f64]) -> f64 {
    values
        .iter()
        .fold(f64::INFINITY, |best, &value| if value.sub(best) < 0.0 { value } else { best })
}

// Not reported: an argmin that selects with a `match`, each arm a parameter.
fn fold_argmin_with_a_match(values: &[f64]) -> f64 {
    values.iter().fold(f64::INFINITY, |best, &value| match value - best < 0.0 {
        true => value,
        false => best,
    })
}

// Not reported: a fold whose function is a free function, or the result of a call. The lint
// checks only a closure written at the call and a path to `Add` or `Sub`.
fn larger(best: f64, value: &f64) -> f64 {
    best.max(*value)
}

fn pick_larger() -> fn(f64, &f64) -> f64 {
    larger
}

fn fold_with_a_free_function(values: &[f64]) -> f64 {
    values.iter().fold(f64::NEG_INFINITY, larger)
}

fn fold_with_a_made_function(values: &[f64]) -> f64 {
    values.iter().fold(f64::NEG_INFINITY, pick_larger())
}

// Reported: an argmin that also counts its steps with a compound assignment.
fn fold_argmin_counting_steps(values: &[f64]) -> (f64, u32) {
    let mut steps = 0_u32;
    let best = values.iter().fold(f64::INFINITY, |best, &value| {
        steps += 1;
        if value - best < 0.0 { value } else { best }
    });
    (best, steps)
}

// Reported: an argmin that holds a nested closure, whatever the closure does.
fn fold_argmin_with_a_nested_closure(values: &[f64]) -> f64 {
    values.iter().fold(f64::INFINITY, |best, &value| {
        if Some(value).map(|inner| inner).unwrap_or(value) - best < 0.0 { value } else { best }
    })
}

// Reported: an argmin that takes a `&mut` of a captured value, if only to read it.
fn fold_argmin_with_a_mut_borrow(values: &[f64]) -> f64 {
    let mut floor = 0.0;
    values.iter().fold(f64::INFINITY, |best, &value| {
        let borrowed = &mut floor;
        if value - *borrowed - best < 0.0 { value } else { best }
    })
}

// Reported: an argmin that assigns its accumulator a value that is not a parameter.
fn fold_argmin_assigning_a_product(values: &[f64]) -> f64 {
    values.iter().fold(f64::INFINITY, |mut best, &value| {
        if value - best < 0.0 {
            best = value * 2.0;
        }
        best
    })
}

// Reported: an argmin that assigns a parameter to a captured variable.
fn fold_argmin_remembering_the_last(values: &[f64]) -> f64 {
    let mut last = 0.0;
    let best = values.iter().fold(f64::INFINITY, |best, &value| {
        last = value;
        if value - best < 0.0 { value } else { best }
    });
    best.max(last)
}

// Reported: an argmin that reads a bound difference outside a comparison, as an operand of `*`.
fn fold_argmin_scaling_the_gain(values: &[f64]) -> f64 {
    values.iter().fold(f64::INFINITY, |best, &value| {
        let gain = value - best;
        if gain < 0.0 && gain * 0.5 > -1.0 { value } else { best }
    })
}

// Reported: an argmin that binds a difference and never reads it.
fn fold_argmin_with_an_unread_gain(values: &[f64]) -> f64 {
    values.iter().fold(f64::INFINITY, |best, &value| {
        let _gain = value - best;
        if value < best { value } else { best }
    })
}

// Reported: an argmin that binds a difference with a pattern that is not a single binding.
fn fold_argmin_with_a_typed_wildcard(values: &[f64]) -> f64 {
    values.iter().fold(f64::INFINITY, |best, &value| {
        let _: f64 = value - best;
        if value < best { value } else { best }
    })
}

// Reported: an argmin that compares a difference only through a method of it.
fn fold_argmin_comparing_a_distance(values: &[f64]) -> f64 {
    values.iter().fold(
        f64::INFINITY,
        |best, &value| {
            if (value - best).abs() < 1.0 { value } else { best }
        },
    )
}

// Reported: a selection that also compares a sum with the accumulator. A sum, written as `+` or
// as the method `add`, is never exempt.
fn fold_argmin_also_comparing_a_sum(values: &[f64]) -> f64 {
    values.iter().fold(f64::INFINITY, |best, &value| {
        if value - best < 0.0 || value + best > 1.0 { value } else { best }
    })
}

fn fold_argmax_comparing_an_add_method(values: &[f64]) -> f64 {
    values.iter().fold(
        f64::NEG_INFINITY,
        |best, &value| {
            if best.add(value) > 0.0 { value } else { best }
        },
    )
}

// Reported: an argmin that returns something other than a parameter: a product, the result of a
// call of a function that is no constructor, a variant built from a sum, and a product returned
// by a `return` statement.
fn identity(value: f64) -> f64 {
    value
}

fn fold_argmin_returning_a_product(values: &[f64]) -> f64 {
    values.iter().fold(
        f64::INFINITY,
        |best, &value| {
            if value - best < 0.0 { value * 0.5 } else { best }
        },
    )
}

fn fold_argmin_returning_a_call(values: &[f64]) -> f64 {
    values.iter().fold(
        f64::INFINITY,
        |best, &value| {
            if value - best < 0.0 { value } else { identity(best) }
        },
    )
}

fn try_fold_argmin_returning_a_variant_of_a_sum(values: &[f64]) -> Option<f64> {
    values.iter().try_fold(f64::INFINITY, |best, &value| {
        if value - best < 0.0 { Some(value + 1.0) } else { Some(best) }
    })
}

fn fold_argmin_returning_a_product_early(values: &[f64]) -> f64 {
    values.iter().fold(f64::INFINITY, |best, &value| {
        if value - best < 0.0 {
            return value * 0.5;
        }
        best
    })
}

// Reported: an argmin that calls a function through a callee that is not a path. Such a call may
// change anything.
fn make_hook() -> fn(f64) -> f64 {
    f64::abs
}

fn fold_argmin_through_a_made_hook(values: &[f64]) -> f64 {
    values.iter().fold(
        f64::INFINITY,
        |best, &value| {
            if make_hook()(value) - best < 0.0 { value } else { best }
        },
    )
}

// Reported: an argmin that calls a function, by its path, whose signature takes a `&mut` among
// other arguments. Passing `None` adds no borrow, so only the signature shows it.
fn bump(best: f64, slot: Option<&mut u32>) {
    if let Some(count) = slot
        && best < 0.0
    {
        *count += 1;
    }
}

fn fold_argmin_calling_a_function_that_takes_mut(values: &[f64]) -> f64 {
    values.iter().fold(f64::INFINITY, |best, &value| {
        bump(best, None);
        if value - best < 0.0 { value } else { best }
    })
}

// Reported: an argmin that calls a method whose signature takes a `&mut`. As above, nothing is
// borrowed mutably at the call.
struct Tracker;

impl Tracker {
    fn note(&self, slot: Option<&mut u32>) {
        if let Some(count) = slot {
            *count += 1;
        }
    }
}

fn fold_argmin_calling_a_method_that_takes_mut(values: &[f64], tracker: &Tracker) -> f64 {
    values.iter().fold(f64::INFINITY, |best, &value| {
        tracker.note(None);
        if value - best < 0.0 { value } else { best }
    })
}

fn main() {}
