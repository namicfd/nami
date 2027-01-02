//! No member of a team allocates after its first round (ADR-0003), in a binary whose global
//! allocator counts.
//!
//! The counts are per thread (ADR-0014), so the check is in the program that every member runs:
//! each wraps its own rounds in `assert_no_allocations` (ADR-0038, Enforcement).
//!
//! It misses: what a member allocates in its first round, where the standard library of some
//! systems creates a lock on its first use; the closing wait, and what `Team::run` does after it;
//! and any thread that is not a member of the team.

use core::convert::Infallible;

use alloc_guard::{CountingAllocator, assert_no_allocations};
use base::index::CellCount;
use mesh::team::{BufferIndex, Capacity, Member, Stop, Stopped, Team};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// The values that a member puts into its buffer.
const LAYER: usize = 64;

/// The limbs that the members add up: as many as `kernels::exact_sum` has.
const LIMBS: usize = 67;

/// The rounds of each member under the guard.
const ROUNDS: u32 = 500;

/// One call of every function that a member has, in a ring in which each takes the next one's
/// values.
fn round(member: &mut Member<'_>) -> Result<(), Stopped> {
    let share = member.share();
    let next = (share.member + 1).rem_euclid(share.members);
    member.wait()?;

    let mut speeds = [f64::from(share.member), 1.0, 0.0];
    member.maximum(&mut speeds)?;
    assert!(speeds[1] >= 1.0, "a maximum is at least what each member gave");

    let mut limbs = [1_i64; LIMBS];
    member.sum(&mut limbs)?;
    assert_eq!(limbs, [i64::from(share.members); LIMBS], "each member added one");

    let agreed = member.agree(Ok::<(), Infallible>(()));
    assert_eq!(agreed, Ok(()), "no member fails");

    let mut layer = [f64::from(share.member); LAYER];
    member.put(BufferIndex::new(share.member), &layer);
    member.exchange()?.take(BufferIndex::new(next), &mut layer);
    let expected = f64::from(next).to_bits();
    assert!(layer.iter().all(|value| value.to_bits() == expected), "the next one's values");
    Ok(())
}

/// The program of a member: one round that may allocate, and many that may not.
fn program(member: &mut Member<'_>) -> Result<(), Stop<Infallible>> {
    round(member)?;
    assert_no_allocations(|| {
        for _ in 0..ROUNDS {
            round(member)?;
        }
        Ok(())
    })
}

/// Goal: after one round of every function, no member allocates in many more.
/// Method: teams of 1, 2, 3 and 7 members, in which each member guards its own rounds.
#[test]
fn no_member_allocates_after_the_first_round() {
    for members in [1, 2, 3, 7] {
        let sizes = vec![CellCount::from_usize(LAYER); usize::try_from(members).unwrap()];
        let (maxima, limbs) = (CellCount::new(3), CellCount::from_usize(LIMBS));
        let capacity = Capacity { maxima, limbs, buffers: &sizes };
        let values = Team::run(members, capacity, program).expect("no member fails");
        assert_eq!(values.len(), usize::try_from(members).unwrap(), "every member ended");
    }
}
