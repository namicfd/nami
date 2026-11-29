// UI test for `nami_recursion`: calls that the compiler makes on the code's behalf. Dropping a
// value runs the `Drop` impls of the types it holds, and a call through `dyn Trait` runs the
// method of a type whose values became `dyn Trait`. Most cases build the dropped value in a
// helper, so that the shortest cycle, which the message prints, runs through the part of the
// drop walk that the case is about.

use std::cell::RefCell;
use std::marker::PhantomData;
use std::rc::Rc;

// Recursive: a `Drop` impl that makes a temporary of its own type and drops it.
struct Guard(u32);

impl Drop for Guard {
    fn drop(&mut self) {
        if self.0 > 0 {
            let _ = Guard(self.0 - 1);
        }
    }
}

// Recursive: a parameter is dropped at the end of the function that takes it.
struct Spark(u32);

impl Drop for Spark {
    fn drop(&mut self) {
        if self.0 > 0 {
            relay(Spark(self.0 - 1));
        }
    }
}

fn relay(spark: Spark) -> u32 {
    spark.0
}

// Recursive: dropping a `Vec<Log>` drops its `Log`s.
struct Log(u32);

impl Drop for Log {
    fn drop(&mut self) {
        flush(self.0);
    }
}

fn flush(n: u32) {
    if n > 0 {
        let _pending = logs(n - 1);
    }
}

fn logs(n: u32) -> Vec<Log> {
    vec![Log(n)]
}

// Recursive: dropping an `Outer` drops its field, an `Inner`.
struct Outer {
    _inner: Inner,
}

struct Inner(u32);

impl Drop for Inner {
    fn drop(&mut self) {
        if self.0 > 0 {
            let _next = outer(self.0 - 1);
        }
    }
}

fn outer(n: u32) -> Outer {
    Outer { _inner: Inner(n) }
}

// Recursive: dropping a tuple drops its elements.
struct Knot(u32);

impl Drop for Knot {
    fn drop(&mut self) {
        if self.0 > 0 {
            let _pair = pair(self.0 - 1);
        }
    }
}

fn pair(n: u32) -> (u32, Knot) {
    (n, Knot(n))
}

// Recursive: dropping an array drops its elements.
struct Brick(u32);

impl Drop for Brick {
    fn drop(&mut self) {
        if self.0 > 0 {
            let _row = row(self.0 - 1);
        }
    }
}

fn row(n: u32) -> [Brick; 1] {
    [Brick(n)]
}

// Recursive: dropping a closure drops what it captured by value.
struct Ticket(u32);

impl Drop for Ticket {
    fn drop(&mut self) {
        if self.0 > 0 {
            let _hold = holder(self.0 - 1);
        }
    }
}

fn holder(n: u32) -> impl Fn() -> u32 {
    let ticket = Ticket(n);
    move || ticket.0
}

// Recursive: dropping a `Box<dyn Tock>` drops the type that became `dyn Tock`.
trait Tock {}

struct Fuse(u32);

impl Tock for Fuse {}

impl Drop for Fuse {
    fn drop(&mut self) {
        if self.0 > 0 {
            let _next = fuse(self.0 - 1);
        }
    }
}

fn fuse(n: u32) -> Box<dyn Tock> {
    Box::new(Fuse(n))
}

// Recursive: the value that became `dyn Tack` was an opaque `impl Tack`, which is a `Pin`.
trait Tack {}

struct Pin(u32, Option<Box<dyn Tack>>);

impl Tack for Pin {}

impl Drop for Pin {
    fn drop(&mut self) {
        let _held = self.1.take();
    }
}

fn pin() -> impl Tack {
    Pin(0, None)
}

// Not recursive: a `Drop` impl that touches only its own fields, through references.
struct Counter {
    count: u32,
}

impl Drop for Counter {
    fn drop(&mut self) {
        let count = &mut self.count;
        *count = 0;
    }
}

// Not recursive: dropping a `Counter` is not a call to the function that drops it.
fn reset() -> u32 {
    let counter = Counter { count: 3 };
    counter.count
}

// Not recursive: a `Drop` impl that only borrows a value of its own type.
struct Borrowed(u32);

impl Drop for Borrowed {
    fn drop(&mut self) {
        peek(self);
    }
}

fn peek(value: &Borrowed) -> u32 {
    value.0
}

// Not recursive: a `PhantomData<Mark>` holds no `Mark`, so dropping a `Bag<Mark>` drops none.
struct Mark(u32);

impl Drop for Mark {
    fn drop(&mut self) {
        let _bag = Bag::<Mark> { _marker: PhantomData, _name: String::new() };
    }
}

struct Bag<T> {
    _marker: PhantomData<T>,
    _name: String,
}

trait Step {
    fn step(&self, n: u32) -> u32;
}

// Recursive: a call through `dyn Step` runs `Walker::step`, whose value became `&dyn Step`.
struct Walker;

impl Step for Walker {
    fn step(&self, n: u32) -> u32 {
        if n == 0 { 0 } else { run(&Walker, n - 1) }
    }
}

fn run(stepper: &dyn Step, n: u32) -> u32 {
    stepper.step(n)
}

// Recursive: the same through `Box<dyn Step>` held in a struct, with an `as` cast.
struct Machine {
    stepper: Box<dyn Step>,
}

struct Climber;

impl Step for Climber {
    fn step(&self, n: u32) -> u32 {
        if n == 0 { 0 } else { climb(&Machine { stepper: Box::new(Climber) as Box<dyn Step> }, n) }
    }
}

fn climb(machine: &Machine, n: u32) -> u32 {
    machine.stepper.step(n - 1)
}

// Recursive: a value that a generic function coerces stands for every impl of the trait.
trait Hop {
    fn hop(&self, n: u32) -> u32;
}

struct Rabbit;

impl Hop for Rabbit {
    fn hop(&self, n: u32) -> u32 {
        if n == 0 { 0 } else { boxed(Rabbit).hop(n - 1) }
    }
}

fn boxed<T: Hop + 'static>(value: T) -> Box<dyn Hop> {
    Box::new(value)
}

// Recursive: a value coerced to `dyn Sub` and upcast to `dyn Super`, called through `dyn Super`.
trait Super {
    fn up(&self, n: u32) -> u32;
}

trait Sub: Super {}

struct Ladder;

impl Super for Ladder {
    fn up(&self, n: u32) -> u32 {
        let sub: &dyn Sub = &Ladder;
        if n == 0 { 0 } else { lift(sub, n - 1) }
    }
}

impl Sub for Ladder {}

fn lift(sub: &dyn Sub, n: u32) -> u32 {
    let sup: &dyn Super = sub;
    sup.up(n)
}

// Recursive: two upcasts in a row, `dyn Low` to `dyn Mid` to `dyn Top`, written in the
// opposite order, so that the types reach `dyn Top` only in a second round.
trait Top {
    fn top(&self, n: u32) -> u32;
}

trait Mid: Top {}

trait Low: Mid {}

fn mid_to_top(mid: &dyn Mid) -> &dyn Top {
    mid
}

fn low_to_mid(low: &dyn Low) -> &dyn Mid {
    low
}

struct Rope;

impl Top for Rope {
    fn top(&self, n: u32) -> u32 {
        if n == 0 { 0 } else { pull(mid_to_top(low_to_mid(&Rope)), n - 1) }
    }
}

impl Mid for Rope {}

impl Low for Rope {}

fn pull(top: &dyn Top, n: u32) -> u32 {
    top.top(n)
}

// Recursive: the coercion is in a `static`, or through `Rc<RefCell<..>>` in the function.
trait Tick {
    fn tick(&self, n: u32) -> u32;
}

struct Clock;

impl Tick for Clock {
    fn tick(&self, n: u32) -> u32 {
        if n == 0 { 0 } else { CLOCKS[0].tick(n - 1) }
    }
}

static CLOCKS: [&(dyn Tick + Sync); 1] = [&Clock];

struct Bell;

impl Tick for Bell {
    fn tick(&self, n: u32) -> u32 {
        let shared: Rc<RefCell<dyn Tick>> = Rc::new(RefCell::new(Bell));
        if n == 0 { 0 } else { shared.borrow().tick(n - 1) }
    }
}

// Not recursive: `Quiet` never becomes `dyn Echo`, so a call through `dyn Echo` cannot run it.
trait Echo {
    fn echo(&self, n: u32) -> u32;
}

struct Loud;

impl Echo for Loud {
    fn echo(&self, n: u32) -> u32 {
        n
    }
}

struct Quiet;

impl Echo for Quiet {
    fn echo(&self, n: u32) -> u32 {
        shout(&Loud, n)
    }
}

fn shout(echo: &dyn Echo, n: u32) -> u32 {
    echo.echo(n)
}

fn main() {
    let _guard = Guard(1);
    let _ = relay(Spark(1));
    let _log = Log(1);
    let _inner = Inner(1);
    let _knot = Knot(1);
    let _brick = Brick(1);
    let _ticket = Ticket(1);
    let _fuse = Fuse(1);
    let _pin = Pin(1, Some(Box::new(pin())));
    let _ = reset();
    let _borrowed = Borrowed(1);
    let _mark = Mark(1);
    let _ = run(&Walker, 2);
    let _ = climb(&Machine { stepper: Box::new(Climber) }, 2);
    let _ = boxed(Rabbit).hop(2);
    let _ = lift(&Ladder, 2);
    let _ = Rope.top(2);
    let _ = Bell.tick(2);
    let _ = Quiet.echo(2);
}
