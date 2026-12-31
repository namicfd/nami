//! The team: threads that run one program together, and all that they share (ADR-0039, point 2).
//!
//! [`Team::run`] runs the same program on every member, each on a thread of its own, the first on
//! the calling one. A member owns its blocks, which no other member reads or writes. The members
//! meet only in the functions of [`Member`]: they wait for each other, agree on a maximum, on a
//! sum and on whether one has failed, and exchange values through shared buffers.
//!
//! # Phases
//!
//! A wait ends when every member has made it, so the waits cut the run into phases. Every member
//! calls the same functions in the same order, since each call waits for all the others. The
//! shared values are atomics, which one member writes in one phase and others read in the next.
//! The barrier orders the phases, so the atomics need no ordering of their own.
//!
//! A member may still read what the last phase wrote when another already writes for the next
//! wait. So all shared values exist twice, for the odd and the even rounds: a round's values are
//! overwritten two rounds later, after a wait that every reader has made.
//!
//! Members that meet with different calls are a bug in the program. Each buffer holds the number
//! of the round that filled it and of the values it got, maxima and sums have buffers of their own,
//! and an exchange checks that every member makes it at the same wait. So a member that would read
//! values that nobody gave it in this round panics instead of reading those of an earlier one.
//! Nothing detects a member that makes fewer waits than the others: they wait for it for ever.
//!
//! # Failures and panics
//!
//! A barrier waits for every member, so one that stopped alone would leave the others waiting for
//! ever. The waits are numbered from 1, and each member counts its own. The mark holds the number
//! of the wait that ends the phase in which a member failed, the least if several did.
//!
//! - A member that fails or panics in the phase before wait k marks k, and still makes wait k. When
//!   it panics, dropping its [`Member`] does both while the thread unwinds.
//! - After wait k, a member stops if the mark is at most k. A later mark is of a member that is
//!   already in the next phase, and makes wait k + 1: a member that stopped for it now would leave
//!   that one waiting for ever.
//! - The run ends with a closing wait, so the last phase ends in a wait too.
//!
//! So every member makes wait k and none makes a later one. This needs a panic to unwind: where
//! panics abort, the first one ends the process.

use core::iter;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Barrier, BarrierWaitResult, mpsc};
use std::{io, panic, thread};

use base::index::CellCount;

use crate::tree::Share;

/// The mark while no member has failed: a wait that no run reaches.
const UNMARKED: u64 = u64::MAX;

/// Position of a shared buffer, counted from zero in the order of [`Capacity::buffers`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BufferIndex(u32);

impl BufferIndex {
    /// Creates an index from its raw `u32` value.
    #[must_use]
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    /// Returns the raw `u32` value.
    #[must_use]
    pub const fn value(self) -> u32 {
        self.0
    }
}

/// How many values the members share, all allocated before the program starts.
///
/// They take 16 bytes for each value of [`Capacity::buffers`], and 16 bytes for each member and
/// value of [`Capacity::maxima`] and [`Capacity::limbs`], since each exists twice, besides a few
/// words for each buffer and member. The caller takes them out of the run's memory budget.
#[derive(Clone, Copy, Debug)]
pub struct Capacity<'sizes> {
    /// The most values that one call of [`Member::maximum`] agrees on.
    pub maxima: CellCount,
    /// The most limbs that one call of [`Member::sum`] adds up.
    pub limbs: CellCount,
    /// The values that each buffer of [`Member::put`] holds, at least one.
    pub buffers: &'sizes [CellCount],
}

/// A member has failed, so the program ends here: what a wait returns to every member that has
/// not failed itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopped;

/// Why the program of a member ended early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop<Failure> {
    /// The member itself failed.
    Failed(Failure),
    /// Another member failed or panicked.
    Elsewhere,
}

impl<Failure> From<Stopped> for Stop<Failure> {
    fn from(_: Stopped) -> Self {
        Self::Elsewhere
    }
}

/// Why a run has no result.
#[derive(Debug)]
pub enum TeamError<Failure> {
    /// The system did not create the thread of a member, so no member has started the program.
    Thread {
        /// The member.
        member: u32,
        /// What the system reported.
        error: io::Error,
    },
    /// The program failed. Of several members that failed in the same phase, this is the failure
    /// of the first.
    Program(Failure),
}

/// What the members of a run share.
#[derive(Debug)]
pub struct Team {
    /// The members, at least one.
    members: u32,
    /// Where all members wait for each other.
    barrier: Barrier,
    /// The least number of a wait that ends a phase in which a member failed, or [`UNMARKED`].
    mark: AtomicU64,
    /// For each member, what it gives to a maximum. Their rounds are the waits.
    maxima: Buffers,
    /// For each member, what it gives to a sum. Their rounds are the waits.
    limbs: Buffers,
    /// For each member, the number of the exchange that it makes. Their rounds are the waits.
    exchanges: Buffers,
    /// The buffers of [`Capacity::buffers`]. Their rounds are the exchanges.
    exchanged: Buffers,
}

impl Team {
    /// Runs `program` on `members` threads, of which the calling one is the first, and returns
    /// what each member's program returned, in the order of the members.
    ///
    /// The program returns the [`Stop`] that one of its calls gave it, or [`Stop::Failed`] with a
    /// failure of its own, which reaches the other members at their next wait. A member that
    /// panics stops the others in the same way, and then this function panics with the same
    /// payload, that of the first member if several panicked.
    ///
    /// # Errors
    ///
    /// [`TeamError::Thread`] if the system refuses a thread, and [`TeamError::Program`] if the
    /// program of a member failed.
    pub fn run<Value, Failure, Program>(
        members: u32,
        capacity: Capacity<'_>,
        program: Program,
    ) -> Result<Box<[Value]>, TeamError<Failure>>
    where
        Value: Send,
        Failure: Send,
        Program: Fn(&mut Member<'_>) -> Result<Value, Stop<Failure>> + Sync,
    {
        assert!(members > 0, "a run has at least the calling thread");
        let thread_of = |member| thread::Builder::new().name(format!("member {member}"));
        Self::new(members, capacity).run_on(thread_of, &program)
    }

    /// The shared values of `members` members, of which none has failed.
    fn new(members: u32, capacity: Capacity<'_>) -> Self {
        assert!(members > 0, "a team has a member");
        assert!(capacity.buffers.iter().all(|size| size.value() > 0), "a buffer holds a value");
        let waiting = usize::try_from(members).expect("usize holds every u32");
        Self {
            members,
            barrier: Barrier::new(waiting),
            mark: AtomicU64::new(UNMARKED),
            maxima: Buffers::new(&vec![capacity.maxima; waiting]),
            limbs: Buffers::new(&vec![capacity.limbs; waiting]),
            exchanges: Buffers::new(&vec![CellCount::new(1); waiting]),
            exchanged: Buffers::new(capacity.buffers),
        }
    }

    /// Runs `program` on every member, on threads that `thread_of` configures.
    ///
    /// A thread starts the program only once every thread exists. Otherwise the threads before one
    /// that the system refuses would wait for it for ever: a refusal drops their signals instead,
    /// and they end.
    fn run_on<Value, Failure, Program, ThreadOf>(
        &self,
        thread_of: ThreadOf,
        program: &Program,
    ) -> Result<Box<[Value]>, TeamError<Failure>>
    where
        Value: Send,
        Failure: Send,
        Program: Fn(&mut Member<'_>) -> Result<Value, Stop<Failure>> + Sync,
        ThreadOf: Fn(u32) -> thread::Builder,
    {
        assert_eq!(self.mark.load(Ordering::Relaxed), UNMARKED, "a team runs one program");
        let ended = thread::scope(|scope| {
            let start = |member| {
                let (signal, started) = mpsc::channel::<()>();
                let body = move || started.recv().ok().map(|()| self.run_member(member, program));
                match thread_of(member).spawn_scoped(scope, body) {
                    Ok(handle) => Ok((signal, handle)),
                    Err(error) => Err(TeamError::Thread { member, error }),
                }
            };
            let threads = (1..self.members).map(start).collect::<Result<Vec<_>, _>>()?;
            for (signal, _) in &threads {
                signal.send(()).expect("a thread waits for its signal");
            }
            let first = self.run_member(0, program);
            let others = threads.into_iter().map(|(_, handle)| {
                let joined = handle.join().unwrap_or_else(|payload| panic::resume_unwind(payload));
                joined.expect("every thread got its signal")
            });
            Ok(iter::once(first).chain(others).collect::<Vec<_>>())
        })?;
        assert_eq!(u32::try_from(ended.len()), Ok(self.members), "every member has ended");
        let is_marked = self.mark.load(Ordering::Relaxed) != UNMARKED;
        assert!(ended.iter().all(|end| end.is_err() == is_marked), "a failure reaches all or none");
        values_of(ended)
    }

    /// Runs `program` as `member`, up to and including the closing wait.
    fn run_member<Value, Failure, Program>(
        &self,
        member: u32,
        program: &Program,
    ) -> Result<Value, Stop<Failure>>
    where
        Program: Fn(&mut Member<'_>) -> Result<Value, Stop<Failure>>,
    {
        assert!(member < self.members, "the member is one of the team");
        let share = Share { member, members: self.members };
        let mut own = Member { team: self, share, waits: 0, exchanges: 0, running: true };
        let ended = program(&mut own);
        let closed = own.close(ended);
        assert!(!own.running, "no other member waits for one that has closed");
        if closed.is_err() {
            let mark = self.mark.load(Ordering::Relaxed);
            assert_eq!(mark, own.waits, "every member stops at the wait that is marked");
        }
        closed
    }
}

/// The values of all members, or the failure of the first member that failed.
fn values_of<Value, Failure>(
    ended: Vec<Result<Value, Stop<Failure>>>,
) -> Result<Box<[Value]>, TeamError<Failure>> {
    let members = ended.len();
    assert!(members > 0, "a team has a member");
    let mut values = Vec::with_capacity(members);
    for of_member in ended {
        match of_member {
            Ok(value) => values.push(value),
            Err(Stop::Failed(failure)) => return Err(TeamError::Program(failure)),
            Err(Stop::Elsewhere) => {}
        }
    }
    assert_eq!(values.len(), members, "a member stops only for one that failed");
    Ok(values.into_boxed_slice())
}

/// One member of a running team: its place, and its functions to meet the others.
///
/// Each function that waits returns [`Stopped`] once a member has failed. The program then ends,
/// and must not wait again.
#[derive(Debug)]
pub struct Member<'team> {
    /// What the members share.
    team: &'team Team,
    /// Which member this is, of how many.
    share: Share,
    /// The waits that this member has made. The next one ends the phase that it is in.
    waits: u64,
    /// The exchanges that this member has made.
    exchanges: u64,
    /// Whether the others still count on this member to make the next wait.
    running: bool,
}

impl Member<'_> {
    /// Returns which member this is, of how many: what [`crate::tree::BlockTree::range`] turns
    /// into its blocks.
    #[must_use]
    pub const fn share(&self) -> Share {
        self.share
    }

    /// Waits for every other member.
    ///
    /// # Errors
    ///
    /// [`Stopped`] if a member failed before this wait.
    pub fn wait(&mut self) -> Result<(), Stopped> {
        self.arrive();
        self.look()
    }

    /// Waits, and returns the value of `outcome` if every member had one.
    ///
    /// Use it where the members must know that none of them has failed before they go on. A failure
    /// that the program returns without this call stops the others at their next wait.
    ///
    /// # Errors
    ///
    /// [`Stop::Failed`] with this member's own failure, or [`Stop::Elsewhere`] if only others
    /// failed.
    pub fn agree<Value, Failure>(
        &mut self,
        outcome: Result<Value, Failure>,
    ) -> Result<Value, Stop<Failure>> {
        assert!(self.running, "a member that has stopped agrees on nothing");
        if outcome.is_err() {
            self.mark_failure();
        }
        let all_succeeded = self.wait();
        match outcome {
            Ok(value) => all_succeeded.map(|()| value).map_err(Stop::from),
            Err(failure) => {
                assert_eq!(all_succeeded, Err(Stopped), "a member sees its own mark");
                Err(Stop::Failed(failure))
            }
        }
    }

    /// Replaces each of `values` by the largest that any member gave in its place.
    ///
    /// The values are finite and have no sign, not even that of `-0.0`: the bits of such numbers
    /// are in the order of the numbers. Every member gives equally many, at most
    /// [`Capacity::maxima`].
    ///
    /// # Errors
    ///
    /// [`Stopped`] if a member failed before this wait. `values` is then unchanged.
    pub fn maximum(&mut self, values: &mut [f64]) -> Result<(), Stopped> {
        assert!(!values.is_empty(), "the members agree on at least one maximum");
        for value in &*values {
            assert!(value.is_finite(), "a value to agree on is finite, got {value} (ADR-0005)");
            assert!(value.is_sign_positive(), "a value to agree on has no sign, got {value}");
        }
        self.contribute(&self.team.maxima, values.iter().map(|value| value.to_bits()));
        self.wait()?;
        let count = CellCount::from_usize(values.len());
        values.fill(0.0);
        for of_member in self.team.maxima.of_round(self.waits) {
            for (value, bits) in values.iter_mut().zip(of_member.words(self.waits, count)) {
                *value = f64::from_bits(value.to_bits().max(bits));
            }
        }
        assert!(values.iter().all(|value| value.is_finite()), "the members gave finite values");
        Ok(())
    }

    /// Replaces each of `limbs` by the sum of those that all members gave in its place.
    ///
    /// The additions wrap, so the sums do not depend on the number of members or their order. The
    /// limbs of an exact sum are added in this way. Every member gives equally many, at most
    /// [`Capacity::limbs`], so the limbs of several sums can go in one call.
    ///
    /// # Errors
    ///
    /// [`Stopped`] if a member failed before this wait. `limbs` is then unchanged.
    pub fn sum(&mut self, limbs: &mut [i64]) -> Result<(), Stopped> {
        assert!(self.running, "a member that has stopped adds nothing up");
        assert!(!limbs.is_empty(), "the members agree on at least one sum");
        self.contribute(&self.team.limbs, limbs.iter().map(|limb| limb.cast_unsigned()));
        self.wait()?;
        let count = CellCount::from_usize(limbs.len());
        limbs.fill(0);
        for of_member in self.team.limbs.of_round(self.waits) {
            for (limb, bits) in limbs.iter_mut().zip(of_member.words(self.waits, count)) {
                *limb = limb.wrapping_add(bits.cast_signed());
            }
        }
        Ok(())
    }

    /// Copies `values` into `buffer`, for any member to take after the next [`Member::exchange`].
    ///
    /// They fill the buffer. One member at most puts into a buffer between two exchanges. Any
    /// other waits may come between this call and the exchange.
    pub fn put(&self, buffer: BufferIndex, values: &[f64]) {
        assert!(self.running, "a member that has stopped puts nothing into a buffer");
        let round = self.exchanges + 1;
        let shared = self.team.exchanged.buffer(round, buffer);
        assert_eq!(values.len(), shared.words.len(), "the values fill {buffer:?}");
        shared.fill(round, values.iter().map(|value| value.to_bits()));
    }

    /// Waits until every member has put its values into the buffers, and gives access to them.
    ///
    /// The values can be taken as long as the result lives. It borrows the member, which therefore
    /// cannot wait meanwhile, so no other member can reach the round that overwrites them.
    ///
    /// # Errors
    ///
    /// [`Stopped`] if a member failed before this wait.
    pub fn exchange(&mut self) -> Result<Incoming<'_>, Stopped> {
        let next = self.exchanges + 1;
        self.contribute(&self.team.exchanges, iter::once(next));
        self.wait()?;
        for of_member in self.team.exchanges.of_round(self.waits) {
            let is_same = of_member.words(self.waits, CellCount::new(1)).eq([next]);
            assert!(is_same, "every member makes exchange {next} at the same wait");
        }
        self.exchanges = next;
        assert!(self.exchanges <= self.waits, "each exchange makes one wait");
        Ok(Incoming { team: self.team, round: self.exchanges })
    }

    /// Ends the member's part after its program returned `ended`: with the closing wait, unless an
    /// earlier one has stopped it.
    fn close<Value, Failure>(
        &mut self,
        ended: Result<Value, Stop<Failure>>,
    ) -> Result<Value, Stop<Failure>> {
        if !self.running {
            assert!(ended.is_err(), "a program returns the stop that a wait gave it");
            return ended;
        }
        let closed = match ended {
            Ok(value) => self.agree(Ok(value)),
            Err(Stop::Failed(failure)) => self.agree(Err(failure)),
            Err(Stop::Elsewhere) => panic!("a program stops for others only where a wait says so"),
        };
        assert!(self.waits > 0, "a member that still ran has made the closing wait");
        self.running = false;
        closed
    }

    /// Puts `words` into this member's buffer of `shared`, for the round of the next wait.
    fn contribute<Words: ExactSizeIterator<Item = u64>>(&self, shared: &Buffers, words: Words) {
        let round = self.waits + 1;
        shared.buffer(round, BufferIndex::new(self.share.member)).fill(round, words);
    }

    /// Records that this member failed in the phase that its next wait ends.
    fn mark_failure(&self) {
        assert!(self.running, "a member that has stopped has no next wait");
        let wait = self.waits + 1;
        let before = self.team.mark.fetch_min(wait, Ordering::Relaxed);
        assert!(wait < UNMARKED, "the number of a wait marks it");
        assert!(before >= wait, "a member stops at the first wait that is marked");
    }

    /// Makes the next wait, without looking at the mark.
    fn arrive(&mut self) {
        assert!(self.running, "a member that has stopped makes no further wait");
        self.waits += 1;
        assert!(self.waits < UNMARKED, "a team without a failure has no marked wait");
        let _: BarrierWaitResult = self.team.barrier.wait();
    }

    /// Looks whether a member failed before the last wait. If one did, this member has stopped.
    ///
    /// The mark of a later wait does not count (the module's documentation says why).
    fn look(&mut self) -> Result<(), Stopped> {
        assert!(self.waits > 0, "a member looks after a wait");
        assert!(self.running, "a member that has stopped has seen the mark");
        if self.team.mark.load(Ordering::Relaxed) <= self.waits {
            self.running = false;
            return Err(Stopped);
        }
        Ok(())
    }
}

impl Drop for Member<'_> {
    /// Makes the wait that the others count on when the program panicked.
    ///
    /// `Member::close` leaves no member running, so one that still runs here is unwinding.
    fn drop(&mut self) {
        if self.running {
            self.mark_failure();
            self.arrive();
            assert!(thread::panicking(), "only a panic ends a program without the closing wait");
        }
    }
}

/// The values that the members put into the buffers before the last [`Member::exchange`].
#[derive(Debug)]
pub struct Incoming<'member> {
    /// What the members share.
    team: &'member Team,
    /// The number of the exchange.
    round: u64,
}

impl Incoming<'_> {
    /// Copies the content of `buffer`, which a member put there before this exchange, into
    /// `values`, of the buffer's size.
    pub fn take(&self, buffer: BufferIndex, values: &mut [f64]) {
        let shared = self.team.exchanged.buffer(self.round, buffer);
        assert_eq!(values.len(), shared.words.len(), "the values are all of {buffer:?}");
        let count = CellCount::from_usize(values.len());
        for (value, bits) in values.iter_mut().zip(shared.words(self.round, count)) {
            *value = f64::from_bits(bits);
        }
    }
}

/// Buffers that exist twice, so that one round can be filled while the last is still read.
#[derive(Debug)]
struct Buffers {
    /// Those of rounds 1, 3 and so on.
    odd: Box<[Buffer]>,
    /// Those of rounds 2, 4 and so on.
    even: Box<[Buffer]>,
}

impl Buffers {
    /// Allocates buffers of these sizes, twice.
    fn new(sizes: &[CellCount]) -> Self {
        let allocate = || sizes.iter().map(|&size| Buffer::new(size)).collect();
        let buffers = Self { odd: allocate(), even: allocate() };
        assert_eq!(buffers.odd.len(), sizes.len(), "each size has a buffer");
        assert_eq!(buffers.even.len(), sizes.len(), "each size has a buffer");
        buffers
    }

    /// The buffers of `round`.
    fn of_round(&self, round: u64) -> &[Buffer] {
        assert!(round > 0, "rounds count from one");
        if round.is_multiple_of(2) { &self.even } else { &self.odd }
    }

    /// The buffer `index` of `round`.
    fn buffer(&self, round: u64, index: BufferIndex) -> &Buffer {
        let position = usize::try_from(index.0).expect("usize holds every u32");
        let found = self.of_round(round).get(position);
        assert!(found.is_some(), "the team has the buffer: {index:?} of {}", self.odd.len());
        found.expect("asserted above")
    }
}

/// Values that one member writes in one phase and others read in the next.
#[derive(Debug)]
struct Buffer {
    /// The round that last filled the buffer, or zero.
    round: AtomicU64,
    /// How many values that round gave, from the first on.
    given: AtomicU32,
    /// The values, as bits.
    words: Box<[AtomicU64]>,
}

impl Buffer {
    /// A buffer of `size` values that no round has filled.
    fn new(size: CellCount) -> Self {
        let words: Box<[AtomicU64]> = size.indices().map(|_| AtomicU64::new(0)).collect();
        assert_eq!(words.len(), size.to_usize(), "the buffer has its size");
        Self { round: AtomicU64::new(0), given: AtomicU32::new(0), words }
    }

    /// Writes `words`, at most as many as the buffer holds, as the content of `round`.
    fn fill<Words: ExactSizeIterator<Item = u64>>(&self, round: u64, words: Words) {
        let given = CellCount::from_usize(words.len());
        let room = self.words.len();
        assert!(
            given.to_usize() <= room,
            "the buffer has room for the values: {given:?} of {room}"
        );
        let before = self.round.swap(round, Ordering::Relaxed);
        assert!(before < round, "a buffer is filled once in a round: {before}, then {round}");
        self.given.store(given.value(), Ordering::Relaxed);
        for (shared, word) in self.words.iter().zip(words) {
            shared.store(word, Ordering::Relaxed);
        }
    }

    /// Iterates over the content: the `count` values that `round` gave.
    fn words(&self, round: u64, count: CellCount) -> impl Iterator<Item = u64> {
        let filled = self.round.load(Ordering::Relaxed);
        assert_eq!(filled, round, "a buffer that is read was filled in the same round");
        let given = self.given.load(Ordering::Relaxed);
        assert_eq!(given, count.value(), "a buffer is read for as many values as it got");
        self.words.iter().take(count.to_usize()).map(|word| word.load(Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use core::any::Any;
    use core::convert::Infallible;
    use core::panic::AssertUnwindSafe;
    use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
    use core::time::Duration;
    use std::{panic, thread};

    use base::index::CellCount;

    use super::{BufferIndex, Capacity, Incoming, Member, Stop, Stopped, Team, TeamError};
    use crate::tree::Share;

    /// The numbers of members that every function is tested with.
    const MEMBERS: [u32; 4] = [1, 2, 3, 7];

    /// The numbers of members of a test that needs two of them.
    const MEMBERS_SEVERAL: [u32; 3] = [2, 3, 7];

    /// The waits of [`phases`], the closing one not included.
    const WAITS: u32 = 3;

    /// The phases of [`phases`]: one before each wait, and the last before the closing wait.
    const PHASES: u32 = WAITS + 1;

    /// The rounds of a test that repeats a function.
    const ROUNDS: u32 = 50;

    /// The contributions to a sum, which every number of members in [`MEMBERS`] divides.
    const CONTRIBUTIONS: u32 = 42;

    /// Pauses of a millisecond after which a test gives up on an event of another member.
    const PAUSES_MAX: u32 = 60_000;

    /// No values.
    const NONE: CellCount = CellCount::new(0);

    /// A team that shares no values.
    const NOTHING: Capacity<'static> = Capacity { maxima: NONE, limbs: NONE, buffers: &[] };

    /// A team that agrees on up to four maxima or sums.
    const AGREEMENTS: Capacity<'static> =
        Capacity { maxima: CellCount::new(4), limbs: CellCount::new(4), buffers: &[] };

    /// The one buffer of [`ONE_BUFFER`].
    const SHARED: BufferIndex = BufferIndex::new(0);

    /// A team with one buffer of one value.
    const ONE_BUFFER: Capacity<'static> =
        Capacity { maxima: NONE, limbs: NONE, buffers: &[CellCount::new(1)] };

    /// A run in which one member fails.
    #[derive(Clone, Copy, Debug)]
    struct Case {
        members: u32,
        failing: u32,
        phase: u32,
    }

    impl Case {
        /// The outcome for a member in a phase: its index as the failure, if it fails there.
        fn outcome(self, (index, phase): (u32, u32)) -> Result<(), u32> {
            let fails = index == self.failing && phase == self.phase;
            if fails { Err(index) } else { Ok(()) }
        }
    }

    /// Every member of every team in [`MEMBERS`], in each phase up to `phase_last`.
    fn cases(phase_last: u32) -> impl Iterator<Item = Case> {
        let pairs = |members| (0..members).map(move |failing| (members, failing));
        let failures = MEMBERS.into_iter().flat_map(pairs);
        failures.flat_map(move |(members, failing)| {
            (1..=phase_last).map(move |phase| Case { members, failing, phase })
        })
    }

    /// Runs `work` in each phase of a member, with the member and the phase, counted from 1.
    fn phases<Failure, Work: Fn(u32, u32) -> Result<(), Failure>>(
        member: &mut Member<'_>,
        work: Work,
    ) -> Result<(), Stop<Failure>> {
        let index = member.share().member;
        for phase in 1..=WAITS {
            work(index, phase).map_err(Stop::Failed)?;
            member.wait()?;
        }
        work(index, PHASES).map_err(Stop::Failed)
    }

    /// Pauses until `event` is true, and fails the test if that takes a minute.
    fn pause_until<Event: Fn() -> bool>(event: Event) {
        for _ in 0..PAUSES_MAX {
            if event() {
                return;
            }
            thread::sleep(Duration::from_millis(1));
        }
        panic!("the other member did not get there");
    }

    /// The message with which a run panicked.
    fn message<Ended>(run: Result<Ended, Box<dyn Any + Send>>) -> String {
        let payload = run.err().expect("the run panics");
        *payload.downcast::<String>().expect("the panic has a formatted message")
    }

    /// Asserts that `run` returned the failure of member `failing`, which is its index.
    fn assert_failed(run: &Result<Box<[()]>, TeamError<u32>>, failing: u32) {
        let Err(TeamError::Program(failure)) = run else {
            panic!("the program fails: {run:?}");
        };
        assert_eq!(*failure, failing, "the run returns the failure of the member");
    }

    /// Agrees on maxima, of which the first moves from member to member and gets smaller.
    fn program_maximum(member: &mut Member<'_>) -> Result<(), Stop<Infallible>> {
        let share = member.share();
        for round in 0..ROUNDS {
            let largest = f64::from(1000 - round);
            let is_largest = share.member == round.rem_euclid(share.members);
            let own = if is_largest { largest } else { f64::from(share.member) };
            let mut values = [own, f64::from(share.member), 0.0];
            member.maximum(&mut values)?;
            let expected = [largest, f64::from(share.members - 1), 0.0];
            assert_eq!(values.map(f64::to_bits), expected.map(f64::to_bits), "round {round}");
        }
        Ok(())
    }

    /// Goal: `maximum` gives every member the largest value in each place, in each of many rounds.
    /// Method: the largest value moves from member to member and is smaller in later rounds, so a
    /// value left over from an earlier round would win.
    #[test]
    fn every_member_gets_the_same_maximum() {
        for members in MEMBERS {
            let run = Team::run(members, AGREEMENTS, program_maximum);
            assert_eq!(run.unwrap().len(), usize::try_from(members).unwrap(), "all have ended");
        }
    }

    /// Goal: a value whose bits are not in the order of the numbers is refused.
    /// Method: the only member of a team gives a negative zero.
    #[test]
    #[should_panic(expected = "a value to agree on has no sign")]
    fn a_negative_zero_has_no_maximum() {
        let run =
            Team::run::<_, Infallible, _>(1, AGREEMENTS, |member| Ok(member.maximum(&mut [-0.0])?));
        assert!(run.is_err(), "the assertion comes first");
    }

    /// Agrees in each phase on the outcome that `case` has there.
    fn program_agree(member: &mut Member<'_>, case: Case) -> Result<u64, Stop<u32>> {
        let index = member.share().member;
        for phase in 1..=WAITS {
            member.agree(case.outcome((index, phase)))?;
        }
        Ok(member.waits)
    }

    /// Goal: a failure stops every member at the wait that ends its phase, and the run returns it.
    /// Method: each member in turn fails in each phase that a wait follows, and tells the team by
    /// `agree`. The waits at which the members stopped are added up.
    #[test]
    fn a_failure_of_one_member_reaches_all_in_the_same_round() {
        for case in cases(WAITS) {
            let waits_stopped = AtomicU64::new(0);
            let run = Team::run(case.members, NOTHING, |member| {
                let stop = program_agree(member, case).expect_err("every member stops");
                let _: u64 = waits_stopped.fetch_add(member.waits, Ordering::Relaxed);
                let is_own = stop == Stop::Failed(member.share().member);
                assert_eq!(is_own, member.share().member == case.failing, "{stop:?} in {case:?}");
                Err(stop)
            });
            assert_failed(&run, case.failing);
            let expected = u64::from(case.members) * u64::from(case.phase);
            assert_eq!(waits_stopped.into_inner(), expected, "all stop at one wait: {case:?}");
        }
    }

    /// Goal: a failure that the program returns after its last wait reaches all.
    /// Method: each member in turn fails in the last phase, where the others succeed. What each
    /// member's program ends with is read after the closing wait.
    #[test]
    fn a_failure_in_the_last_phase_reaches_all() {
        for case in cases(PHASES).filter(|case| case.phase == PHASES) {
            let work = |index, phase| case.outcome((index, phase));
            let team = Team::new(case.members, NOTHING);
            let stops = AtomicU32::new(0);
            let run_as = |member| {
                let ended = team.run_member(member, &|own: &mut Member<'_>| phases(own, work));
                let _: u32 = stops.fetch_add(u32::from(ended.is_err()), Ordering::Relaxed);
            };
            thread::scope(|scope| {
                let started = (0..case.members).map(|member| scope.spawn(move || run_as(member)));
                let count = u32::try_from(started.count());
                assert_eq!(count, Ok(case.members), "each member has a thread");
            });
            assert_eq!(stops.into_inner(), case.members, "no member succeeds: {case:?}");
            assert_failed(&Team::run(case.members, NOTHING, |own| phases(own, work)), case.failing);
        }
    }

    /// Goal: of several failures in one phase, the run returns that of the first member.
    /// Method: every member but the first fails in the second phase, with its own index.
    #[test]
    fn the_first_of_several_failures_is_returned() {
        let work = |index, phase| if index > 0 && phase == 2 { Err(index) } else { Ok(()) };
        for members in MEMBERS_SEVERAL {
            let run = Team::run(members, NOTHING, |member| phases(member, work));
            assert_failed(&run, 1);
        }
    }

    /// The limbs of the contributions that `share` gets, of which each member takes every n-th,
    /// added up with wrapping additions. The second limb overflows.
    fn limbs_added(share: Share) -> [i64; 3] {
        let Share { member, members } = share;
        let places = (0..CONTRIBUTIONS).filter(|place| place.rem_euclid(members) == member);
        places.fold([0; 3], |sums: [i64; 3], place| {
            let signed = i64::from(place) - 20;
            [
                sums[0].wrapping_add(signed),
                sums[1].wrapping_add(i64::MAX - i64::from(place)),
                sums[2].wrapping_add(signed.wrapping_mul(1 << 58)),
            ]
        })
    }

    /// Adds up the limbs of all contributions, of which each member has its share.
    fn program_sum(member: &mut Member<'_>) -> Result<(), Stop<Infallible>> {
        let share = member.share();
        let expected = limbs_added(Share { member: 0, members: 1 });
        for round in 0..ROUNDS {
            let mut limbs = limbs_added(share);
            member.sum(&mut limbs)?;
            assert_eq!(limbs, expected, "round {round} of {share:?}");
        }
        Ok(())
    }

    /// Goal: a sum of limbs is the same for any number of members, also where additions wrap.
    /// Method: 42 contributions are shared out. The expected sums are those of one loop. Several
    /// rounds show that nothing is left over from an earlier one.
    #[test]
    fn a_sum_of_limbs_does_not_depend_on_the_members() {
        for members in MEMBERS {
            let run = Team::run(members, AGREEMENTS, program_sum);
            assert!(run.is_ok(), "every member has the sums");
        }
    }

    /// Goal: members that give different numbers of values to a sum do not add old values up.
    /// Method: after rounds in which both members gave three limbs, one gives two. Without the
    /// check the other would add a limb of two rounds before.
    #[test]
    #[should_panic(expected = "a buffer is read for as many values as it got")]
    fn a_sum_of_unequally_many_limbs_is_refused() {
        let run = Team::run::<_, Infallible, _>(2, AGREEMENTS, |member| {
            member.sum(&mut [100; 3])?;
            member.sum(&mut [100; 3])?;
            let mut limbs = [1; 3];
            let given = if member.share().member == 0 { 2 } else { 3 };
            Ok(member.sum(&mut limbs[..given])?)
        });
        assert!(run.is_err(), "the assertion comes first");
    }

    /// Goal: a member that adds up does not read what another gave to a maximum.
    /// Method: two members meet in one wait, one with a maximum and the other with a sum.
    #[test]
    #[should_panic(expected = "a buffer that is read was filled in the same round")]
    fn a_maximum_that_meets_a_sum_is_refused() {
        let run = Team::run::<_, Infallible, _>(2, AGREEMENTS, |member| {
            if member.share().member == 0 {
                member.maximum(&mut [1.0])?;
            } else {
                member.sum(&mut [1])?;
            }
            Ok(())
        });
        assert!(run.is_err(), "the assertion comes first");
    }

    /// Goal: an exchange that meets another call is refused, although the members make equally many
    /// waits. Without the check their exchanges would no longer be numbered alike, and one could
    /// take the values of another round.
    /// Method: one member exchanges and then waits, where the other waits and then exchanges.
    #[test]
    #[should_panic(expected = "a buffer that is read was filled in the same round")]
    fn an_exchange_that_meets_a_wait_is_refused() {
        let run = Team::run::<_, Infallible, _>(2, ONE_BUFFER, |member| {
            if member.share().member == 0 {
                let _: Incoming<'_> = member.exchange()?;
                member.wait()?;
            } else {
                member.wait()?;
                let _: Incoming<'_> = member.exchange()?;
            }
            Ok(())
        });
        assert!(run.is_err(), "the assertion comes first");
    }

    /// The values that a member puts into its buffer in a round.
    fn layer(buffer: BufferIndex, round: u32) -> [f64; 4] {
        let (of_member, of_round) = (f64::from(buffer.value()), f64::from(round));
        [of_member, -0.0, 0.1 * of_round, of_member - 100.0 * of_round]
    }

    /// Puts values of its own, and takes those of the next member.
    fn program_ring(member: &mut Member<'_>) -> Result<(), Stop<Infallible>> {
        let share = member.share();
        let own = BufferIndex::new(share.member);
        let next = BufferIndex::new((share.member + 1).rem_euclid(share.members));
        for round in 0..ROUNDS {
            member.put(own, &layer(own, round));
            if round.is_multiple_of(3) {
                member.wait()?;
            }
            let mut values = [f64::NAN; 4];
            member.exchange()?.take(next, &mut values);
            let expected = layer(next, round).map(f64::to_bits);
            assert_eq!(values.map(f64::to_bits), expected, "round {round}");
        }
        Ok(())
    }

    /// Goal: values reach the member that takes them, bit for bit, in each of many exchanges.
    /// Method: the members form a ring. Each puts values of its own and of the round, a negative
    /// zero among them, and takes those of the next member. In every third round another wait
    /// comes between the values and their exchange.
    #[test]
    fn a_layer_reaches_the_member_that_needs_it() {
        for members in MEMBERS {
            let sizes = vec![CellCount::new(4); usize::try_from(members).unwrap()];
            let capacity = Capacity { buffers: &sizes, ..NOTHING };
            let run = Team::run(members, capacity, program_ring);
            assert!(run.is_ok(), "every member took every layer");
        }
    }

    /// Goal: a member that takes its values late still gets those of its round.
    /// Method: member 1 takes the first round's value only after member 0 has put that of the
    /// second into the same buffer. With one copy of the buffer it would get this one.
    #[test]
    fn a_late_taker_gets_the_values_of_its_round() {
        let run = Team::run::<_, Infallible, _>(2, ONE_BUFFER, |member| {
            let (mut first, mut second) = ([1.0], [2.0]);
            if member.share().member == 0 {
                member.put(SHARED, &first);
                let _: Incoming<'_> = member.exchange()?;
                member.put(SHARED, &second);
            } else {
                let incoming = member.exchange()?;
                let next = incoming.team.exchanged.buffer(2, SHARED);
                pause_until(|| next.round.load(Ordering::Relaxed) == 2);
                incoming.take(SHARED, &mut first);
            }
            member.exchange()?.take(SHARED, &mut second);
            Ok([first, second].map(|[value]| value.to_bits()))
        });
        let expected = [1.0_f64, 2.0].map(f64::to_bits);
        assert_eq!(*run.unwrap(), [expected, expected], "each round's own value");
    }

    /// Goal: a buffer that nobody filled in this round is not read as if someone had.
    /// Method: the only member fills the buffer for the first exchange, and takes it after the
    /// third, whose copy of the buffer still holds the first round's value.
    #[test]
    #[should_panic(expected = "a buffer that is read was filled in the same round")]
    fn a_buffer_left_from_an_earlier_round_is_refused() {
        let run = Team::run::<_, Infallible, _>(1, ONE_BUFFER, |member| {
            member.put(SHARED, &[1.0]);
            let _: Incoming<'_> = member.exchange()?;
            let _: Incoming<'_> = member.exchange()?;
            member.exchange()?.take(SHARED, &mut [0.0]);
            Ok(())
        });
        assert!(run.is_err(), "the assertion comes first");
    }

    /// Goal: a panic of any member in any phase ends the run with that panic, and with no hang:
    /// every member stops at the wait that ends the phase.
    /// Method: each member in turn panics in each phase, the last one included. A member that
    /// went on after the wait would raise the last phase that was begun.
    #[test]
    fn a_panic_in_any_member_and_phase_ends_the_run() {
        for case in cases(PHASES) {
            let begun_last = AtomicU32::new(0);
            let work = |index, phase| -> Result<(), Infallible> {
                let _: u32 = begun_last.fetch_max(phase, Ordering::Relaxed);
                assert!(index != case.failing || phase != case.phase, "{index} fails in {phase}");
                Ok(())
            };
            let run = panic::catch_unwind(AssertUnwindSafe(|| {
                Team::run(case.members, NOTHING, |member| phases(member, work))
            }));
            let expected = format!("{} fails in {}", case.failing, case.phase);
            assert_eq!(message(run), expected, "the run ends with the member's panic");
            assert_eq!(begun_last.into_inner(), case.phase, "no member goes on: {case:?}");
        }
    }

    /// Goal: two panics in one phase end the run, with the panic of the first member and no hang.
    /// Method: every member but the first panics together with the member before it, in each phase.
    #[test]
    fn two_panics_in_one_phase_end_the_run() {
        for case in cases(PHASES).filter(|case| case.failing > 0) {
            let first = case.failing - 1;
            let work = |index, phase| -> Result<(), Infallible> {
                let fails = phase == case.phase && (index == first || index == case.failing);
                assert!(!fails, "{index} fails in {phase}");
                Ok(())
            };
            let run = panic::catch_unwind(|| {
                Team::run(case.members, NOTHING, |member| phases(member, work))
            });
            let expected = format!("{first} fails in {}", case.phase);
            assert_eq!(message(run), expected, "the run ends with the first member's panic");
        }
    }

    /// Panics as member `failing` in the phase before wait 3. Member `late` looks at the mark after
    /// wait 2 only when that has happened.
    fn program_late(member: &mut Member<'_>, (late, failing): (u32, u32)) -> Result<(), Stopped> {
        let index = member.share().member;
        member.wait()?;
        member.arrive();
        if index == late {
            pause_until(|| member.team.mark.load(Ordering::Relaxed) == 3);
        }
        member.look()?;
        assert_ne!(index, failing, "the member fails");
        member.wait()
    }

    /// Goal: a member that looks at the mark only after another has panicked in the next phase
    /// goes on to the next wait, which the panicking member makes, and stops there.
    /// Method: the late member makes wait 2, and pauses until the mark says that the other one
    /// panicked in the phase before wait 3. Then it looks. If it stopped there, the others would
    /// wait for it at wait 3 for ever, and this test would hang.
    #[test]
    fn a_member_that_looks_late_at_a_failure_still_makes_the_next_wait() {
        let pairs = |members| {
            let ends = [(0, 1), (1, 0), (members - 1, 0), (0, members - 1)];
            ends.map(|(late, failing)| (members, late, failing))
        };
        for (members, late, failing) in MEMBERS_SEVERAL.into_iter().flat_map(pairs) {
            let waits_stopped = AtomicU64::new(0);
            let program = |member: &mut Member<'_>| -> Result<(), Stop<Infallible>> {
                let ended = program_late(member, (late, failing));
                let _: u64 = waits_stopped.fetch_add(member.waits, Ordering::Relaxed);
                Ok(ended?)
            };
            let run =
                panic::catch_unwind(AssertUnwindSafe(|| Team::run(members, NOTHING, program)));
            assert!(message(run).contains("the member fails"), "the run ends with the panic");
            let expected = 3 * u64::from(members - 1);
            assert_eq!(waits_stopped.into_inner(), expected, "every other member stops at wait 3");
        }
    }

    /// Goal: a thread that the system refuses is an error, and the threads before it do not wait
    /// for it for ever.
    /// Method: the last member asks for a stack larger than the address space. No program starts.
    #[test]
    fn a_refused_thread_ends_the_run_with_an_error() {
        for members in MEMBERS_SEVERAL {
            let refused = members - 1;
            let started = AtomicU32::new(0);
            let program = |member: &mut Member<'_>| -> Result<(), Stop<Infallible>> {
                let _: u32 = started.fetch_add(1, Ordering::Relaxed);
                Ok(member.wait()?)
            };
            let stack_of = |member| if member == refused { 1 << 62 } else { 1 << 20 };
            let thread_of = |member| thread::Builder::new().stack_size(stack_of(member));
            let run = Team::new(members, NOTHING).run_on(thread_of, &program);
            let Err(TeamError::Thread { member, .. }) = run else {
                panic!("the system refuses the thread: {run:?}");
            };
            assert_eq!(member, refused, "the error names the member");
            assert_eq!(started.into_inner(), 0, "no member starts the program");
        }
    }
}
