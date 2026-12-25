// UI test for `nami_recursion`: a call cycle that crosses crates. A generic function of another
// crate, whose body the lint does not see, is taken to call every method that an impl of this
// crate gives to a trait in its bounds (`callbacks`). The standard library stands in for the
// other crate: a case is one file, so it has no other.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, BufWriter, Write};

// Recursive: `max` compares with `<`, which calls `Rank::partial_cmp`, that calls `Rank::cmp`, and
// that calls `max` again.
#[derive(PartialEq, Eq)]
struct Rank(u32);

impl PartialOrd for Rank {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Rank {
    fn cmp(&self, other: &Self) -> Ordering {
        let top = std::cmp::max(Rank(self.0), Rank(other.0));
        top.0.cmp(&other.0)
    }
}

// Recursive: a default method of a foreign trait, `count`, calls `next`.
struct Countdown(u32);

impl Iterator for Countdown {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        let rest = Countdown(self.0.checked_sub(1)?).count();
        u32::try_from(rest).ok()
    }
}

// Recursive: `into` is the standard library's, for every `U: From<T>`, and calls `from`.
struct Metres(u32);
struct Feet(u32);

impl From<Feet> for Metres {
    fn from(feet: Feet) -> Metres {
        Feet(feet.0 / 3).into()
    }
}

// Recursive, through an impl of the standard library: `Vec<Tree>: PartialEq` needs
// `Tree: PartialEq`, whose method is `eq`.
struct Tree(u32);

impl PartialEq for Tree {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0 || vec![Tree(self.0)] == vec![Tree(other.0)]
    }
}

// Recursive: references compare through the standard library's impl for `&A`.
struct Leaf(u32);

impl PartialEq for Leaf {
    fn eq(&self, other: &Self) -> bool {
        let (one, two) = (&self, &other);
        self.0 == other.0 || one == two
    }
}

// Recursive: the bound names `Ord`, and the method is of its supertrait `PartialOrd`.
#[derive(PartialEq, Eq)]
struct Level(u32);

impl PartialOrd for Level {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        let mut levels = [Level(self.0), Level(other.0)];
        levels.sort_unstable();
        Some(self.0.cmp(&other.0))
    }
}

impl Ord for Level {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.cmp(&other.0)
    }
}

// Recursive: `flatten` is bounded by `Iterator<Item: IntoIterator>`, whose associated type
// `IntoIter` is an `Iterator`: `Steps`.
struct Path(u32);
struct Steps(u32);

impl IntoIterator for Path {
    type IntoIter = Steps;
    type Item = u32;

    fn into_iter(self) -> Steps {
        Steps(self.0)
    }
}

impl Iterator for Steps {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        let mut nested = [Path(self.0)].into_iter().flatten();
        nested.next()
    }
}

// Recursive: the method called back has a type parameter of its own, and drops a value of a type
// that only its own bounds make known.
struct Bag(u32);

impl Extend<u32> for Bag {
    fn extend<Source: IntoIterator<Item = u32>>(&mut self, source: Source) {
        let mut values = source.into_iter();
        let first = values.next();
        let halves: (Bag, Bag) = first.into_iter().map(|value| (value, value)).unzip();
        self.0 = halves.0.0;
    }
}

impl Default for Bag {
    fn default() -> Self {
        Bag(0)
    }
}

// Recursive: the `next` that a `for` loop calls is that of the standard library's `Take`, which
// calls `Ticks::next`.
struct Ticks(u32);

impl Iterator for Ticks {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        let mut last = None;
        for tick in Ticks(self.0).take(2) {
            last = Some(tick);
        }
        last
    }
}

// Recursive: `?` converts the error through the standard library, which calls `from`.
struct Failure(u32);

impl From<u32> for Failure {
    fn from(code: u32) -> Failure {
        rejected(code).err().unwrap_or(Failure(code))
    }
}

fn rejected(code: u32) -> Result<(), Failure> {
    Err(code)?;
    Ok(())
}

// Recursive: the compiler's `clone` of a tuple clones each element, here below the standard
// library's `to_vec`, and called directly.
struct Pair(u32);

impl Clone for Pair {
    fn clone(&self) -> Self {
        let copies = [(Pair(self.0), 1_u32)].to_vec();
        Pair(copies[0].1)
    }
}

struct Couple(u32);

impl Clone for Couple {
    fn clone(&self) -> Self {
        let (copy, _) = (Couple(self.0), 1_u32).clone();
        copy
    }
}

// Recursive: the compiler's `clone` of a closure clones what it captures.
struct Echo(u32);

impl Clone for Echo {
    fn clone(&self) -> Self {
        let inner = Echo(self.0);
        let read = move || {
            let whole = &inner;
            whole.0
        };
        Echo(Some(read).clone().map_or(0, |again| again()))
    }
}

// Recursive: the call of `max` names no type of this crate, but the caller's `where` clause says
// that the items are `Card`s, so that the bound `Self::Item: Ord` leads to `Card`.
#[derive(PartialEq, Eq)]
struct Card(u32);
struct Hand(u32);

impl PartialOrd for Card {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Card {
    fn cmp(&self, other: &Self) -> Ordering {
        let hand: Hand = [Card(self.0), Card(other.0)].into_iter().collect();
        hand.0.cmp(&other.0)
    }
}

impl FromIterator<Card> for Hand {
    fn from_iter<Source: IntoIterator<Item = Card>>(source: Source) -> Self {
        Hand(source.into_iter().max().map_or(0, |card| card.0))
    }
}

// Recursive: the call of `min` names only the function `Coin`, which returns the items compared.
#[derive(PartialEq, Eq)]
struct Coin(u32);

impl PartialOrd for Coin {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Coin {
    fn cmp(&self, other: &Self) -> Ordering {
        let least = [self.0, other.0].into_iter().map(Coin).min();
        least.map_or(0, |coin| coin.0).cmp(&other.0)
    }
}

// Recursive: the arguments of `max` name `Page` in a closure, beside an item of an item, a type
// that projects from itself.
#[derive(PartialEq, Eq)]
struct Page(u32);
struct Book(u32);

impl PartialOrd for Page {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Page {
    fn cmp(&self, other: &Self) -> Ordering {
        let nested = [[[self.0].into_iter()].into_iter(), [[other.0].into_iter()].into_iter()];
        let book: Book = nested.into_iter().collect();
        book.0.cmp(&other.0)
    }
}

impl<Block> FromIterator<Block> for Book
where
    Block: Iterator,
    Block::Item: Iterator<Item: Into<u32>>,
{
    fn from_iter<Source: IntoIterator<Item = Block>>(source: Source) -> Self {
        let pages = source.into_iter().flatten().flatten().map(|value| Page(value.into()));
        Book(pages.max().map_or(0, |page| page.0))
    }
}

// Recursive: dropping a `BufWriter<Port>` runs its `Drop` impl, of the standard library, which
// writes what is left through `Port::write`. The lint reads the type that is dropped, not that the
// value here is a `None`.
struct Port(u32);

impl Write for Port {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        discard(None);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn discard(_buffered: Option<BufWriter<Port>>) {}

// Reported, an over-approximation: `max_by_key` never calls `nth`, but its bound is `Iterator`,
// which has it.
struct Strides(u32);

impl Iterator for Strides {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        self.0.checked_sub(1)
    }

    fn nth(&mut self, _skipped: usize) -> Option<u32> {
        Strides(self.0).max_by_key(|&value| value)
    }
}

// Not recursive: a function of another crate calls back, but nothing there calls it again. The
// comparison that a derive writes for a field is of another type.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Key(u32);

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Keys(Vec<Key>, Option<Key>);

impl fmt::Display for Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

impl fmt::Display for Keys {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|key| write!(formatter, "{key}"))
    }
}

fn sorted(mut keys: Vec<Key>) -> Vec<Key> {
    keys.sort();
    keys.dedup();
    keys
}

// Not recursive: a closure counts for the function that defines it, so that `map` calls it back
// is no cycle.
fn doubled(keys: &[Key]) -> u32 {
    keys.iter().map(|key| key.0).map(|value| value * 2).sum()
}

// Not recursive: a decorator forwards to what it wraps, through the standard library or not.
struct Wrapper<Inner>(Inner);

impl<Inner: Iterator> Iterator for Wrapper<Inner> {
    type Item = Inner::Item;

    fn next(&mut self) -> Option<Inner::Item> {
        self.0.by_ref().next()
    }
}

fn wrapped() -> usize {
    Wrapper(Wrapper([1, 2].into_iter())).count()
}

// Not recursive: the function of another crate has no bound that leads to `borrow`.
struct Label(u32);

impl Borrow<u32> for Label {
    fn borrow(&self) -> &u32 {
        std::hint::black_box(self);
        &self.0
    }
}

fn main() {
    let ranks = BTreeMap::from([(Rank(1), 1)]);
    let mut bag = Bag(0);
    bag.extend([1]);
    println!("{} {}", ranks.len(), bag.0);
    println!("{:?} {}", Countdown(1).next(), Metres::from(Feet(1)).0);
    println!("{} {}", Tree(1) == Tree(1), Leaf(1) == Leaf(1));
    println!("{:?} {:?}", Level(1).partial_cmp(&Level(2)), Path(1).into_iter().next());
    println!("{:?} {}", Ticks(1).next(), Failure::from(1).0);
    println!("{} {} {}", Pair(1).clone().0, Couple(1).clone().0, Echo(1).clone().0);
    println!("{:?} {:?}", Card(1).cmp(&Card(2)), Coin(1).cmp(&Coin(2)));
    println!("{:?}", Page(1).cmp(&Page(2)));
    println!("{:?}", Port(1).write(&[1]).is_ok());
    println!("{:?} {}", Strides(2).nth(0), Keys::default());
    println!("{:?} {} {}", sorted(vec![Key(1)]), doubled(&[Key(1)]), wrapped());
    println!("{}", <Label as Borrow<u32>>::borrow(&Label(1)));
}
