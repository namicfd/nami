// UI test for `nami_recursion`: calls that the compiler makes on the code's behalf. Dropping a
// value runs the `Drop` impls of the types it holds, and a call through `dyn Trait` runs the
// method of a type whose values became `dyn Trait`.

use std::cell::RefCell;
use std::rc::Rc;

// Recursive: a `Drop` impl that makes and drops a value of its own type.
struct Guard(u32);

impl Drop for Guard {
    fn drop(&mut self) {
        if self.0 > 0 {
            let _inner = Guard(self.0 - 1);
        }
    }
}

// Recursive: `Drop` that calls a function that drops a value of its type, held in a `Vec`.
struct Log(u32);

impl Drop for Log {
    fn drop(&mut self) {
        flush(self.0);
    }
}

fn flush(n: u32) {
    if n > 0 {
        let _pending = vec![Log(n - 1)];
    }
}

// Recursive: the drop glue of `Outer` runs `Inner`'s `Drop`, which drops an `Outer`.
struct Outer {
    _inner: Inner,
}

struct Inner(u32);

impl Drop for Inner {
    fn drop(&mut self) {
        if self.0 > 0 {
            let _next = Outer { _inner: Inner(self.0 - 1) };
        }
    }
}

// Recursive: a closure that captures a `Ticket` by value drops it.
struct Ticket(u32);

impl Drop for Ticket {
    fn drop(&mut self) {
        if self.0 > 0 {
            let ticket = Ticket(self.0 - 1);
            let _hold = move || ticket.0;
        }
    }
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

// Recursive: the coercion is in a `static`, through `Rc<RefCell<..>>` in the function.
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

// Recursive: dropping a `Box<dyn Tock>` runs the `Drop` of the type that became `dyn Tock`.
trait Tock {}

struct Fuse(u32);

impl Tock for Fuse {}

impl Drop for Fuse {
    fn drop(&mut self) {
        if self.0 > 0 {
            let _next: Box<dyn Tock> = Box::new(Fuse(self.0 - 1));
        }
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
    let _log = Log(1);
    let _outer = Outer { _inner: Inner(1) };
    let _ticket = Ticket(1);
    let _ = reset();
    let _borrowed = Borrowed(1);
    let _ = run(&Walker, 2);
    let _ = climb(&Machine { stepper: Box::new(Climber) }, 2);
    let _ = boxed(Rabbit).hop(2);
    let _ = lift(&Ladder, 2);
    let _ = Bell.tick(2);
    let _fuse = Fuse(1);
    let _ = Quiet.echo(2);
}
