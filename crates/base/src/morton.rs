//! The Morton key of a block: its place in the block tree (ADR-0038, point 2).
//!
//! A [`Key`] holds the logical coordinates of the block's lowest corner, in blocks of the run's
//! finest level, 19 bits per direction, interleaved with x in the lowest bit of each triple,
//! above a 5-bit field that holds the block's level. Sorted keys are the tree's order. Until
//! refinement every block is at level 0, and a run of one block has the single key 0.
//!
//! The key lives here so that `mesh` and `ndf`, neither of which depends on the other, share one
//! encoder. `ndf` stores a key's bits in its files, so a change of the bits changes that format.

/// The bits of a key's level field, below its coordinates.
pub const LEVEL_BITS: u32 = 5;

/// The bits of each coordinate of a block's corner.
pub const COORDINATE_BITS: u32 = 19;

/// What every coordinate of a corner is below.
const COORDINATE_LIMIT: u32 = 1 << COORDINATE_BITS;

/// The finest level that a key may hold: a single root block refined 19 times has 2¹⁹ blocks
/// per direction (ADR-0038, point 2).
pub const LEVEL_MAX: u32 = 19;

/// A block's Morton key: its level and the lowest corner's coordinates, interleaved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key(u64);

impl Key {
    /// The key of the block at `level` whose lowest corner lies at `corner`, x, y and z, in
    /// blocks of the run's finest level.
    #[must_use]
    pub fn new(level: u32, corner: [u32; 3]) -> Self {
        assert!(level <= LEVEL_MAX, "a key's level is at most {LEVEL_MAX}: {level}");
        let inside = corner.iter().all(|&coordinate| coordinate < COORDINATE_LIMIT);
        assert!(inside, "{corner:?} has 19 bits");
        let mut bits = u64::from(level);
        for bit in 0..COORDINATE_BITS {
            for (axis, &coordinate) in [0_u32, 1, 2].iter().zip(&corner) {
                let set = u64::from((coordinate >> bit) & 1);
                bits |= set << (LEVEL_BITS + 3 * bit + axis);
            }
        }
        let key = Self(bits);
        assert_eq!(key.level(), level, "the level field holds the level");
        key
    }

    /// The key whose bits are `bits`, as a file `blocks` of `ndf` stores them. They are not
    /// checked.
    #[must_use]
    pub const fn from_bits(bits: u64) -> Self {
        Self(bits)
    }

    /// The key's bits, as a file `blocks` of `ndf` stores them.
    #[must_use]
    pub const fn bits(self) -> u64 {
        self.0
    }

    /// The block's level, from the key's level field.
    #[must_use]
    pub fn level(self) -> u32 {
        let field = self.0 & ((1 << LEVEL_BITS) - 1);
        let level = u32::try_from(field).expect("five bits fit in u32");
        assert!(level < 1 << LEVEL_BITS, "the field holds five bits");
        let position = self.0 >> LEVEL_BITS << LEVEL_BITS;
        assert_eq!(position | u64::from(level), self.0, "the level and the position are the key");
        level
    }

    /// The coordinates of the block's lowest corner, x, y and z, in blocks of the run's finest
    /// level.
    #[must_use]
    pub fn corner(self) -> [u32; 3] {
        let mut corner = [0_u32; 3];
        for bit in 0..COORDINATE_BITS {
            for (axis, coordinate) in [0_u32, 1, 2].into_iter().zip(&mut corner) {
                let set = (self.0 >> (LEVEL_BITS + 3 * bit + axis)) & 1;
                *coordinate |= u32::try_from(set).expect("one bit fits in u32") << bit;
            }
        }
        let inside = corner.iter().all(|&coordinate| coordinate < COORDINATE_LIMIT);
        assert!(inside, "{corner:?} has 19 bits");
        corner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Goal: a key gives back the level and the corner it was made from, whichever single bit of
    // a coordinate is set, and that bit lies where ADR-0038 puts it: above the five bits of the
    // level, x lowest in each triple.
    #[test]
    fn a_key_gives_back_its_level_and_corner() {
        for (axis, place) in [(0, 5), (1, 6), (2, 7)] {
            for bit in 0..19 {
                let corner = [0, 1, 2].map(|other| u32::from(other == axis) << bit);
                let key = Key::new(bit, corner);
                assert_eq!((key.level(), key.corner()), (bit, corner), "{key:?}");
                assert_eq!(key.bits(), u64::from(bit) | 1 << (place + 3 * bit), "{corner:?}");
                assert_eq!(Key::from_bits(key.bits()), key, "the bits are the key");
            }
        }
        let largest = [(1 << 19) - 1; 3];
        let last = Key::new(19, largest);
        assert_eq!((last.level(), last.corner()), (19, largest), "every coordinate bit set");
        assert_eq!(last.bits(), (1 << 62) - 32 + 19, "the key uses 62 bits");
    }

    // Goal: sorted keys follow the Morton curve, which visits each cube of 2 × 2 × 2 blocks
    // before the next, x fastest, and the cubes themselves in the same order; and a block sorts
    // before its children, the first of which shares its corner.
    #[test]
    fn keys_sort_along_the_morton_curve() {
        let corners = (0..64_u32).map(|block| [block & 3, (block >> 2) & 3, block >> 4]);
        let mut keys: Vec<Key> = corners.map(|corner| Key::new(2, corner)).collect();
        keys.sort_unstable();
        let cube = [
            [0, 0, 0],
            [1, 0, 0],
            [0, 1, 0],
            [1, 1, 0],
            [0, 0, 1],
            [1, 0, 1],
            [0, 1, 1],
            [1, 1, 1],
        ];
        let expected: Vec<[u32; 3]> = cube
            .iter()
            .flat_map(|outer| cube.map(|inner| [0, 1, 2].map(|axis| 2 * outer[axis] + inner[axis])))
            .collect();
        let order: Vec<[u32; 3]> = keys.iter().map(|key| key.corner()).collect();
        assert_eq!(order, expected, "a 4 × 4 × 4 grid, cube by cube");

        let parent = Key::new(1, [2, 0, 0]);
        let children = cube.map(|[right, back, above]| Key::new(2, [2 + right, back, above]));
        assert!(children.iter().all(|&child| parent < child), "a block precedes its children");
        assert!(children.iter().all(|&child| child < Key::new(1, [0, 2, 0])), "then the next");
    }

    // Goal: a corner past the 19 bits of a coordinate, beyond the blocks that the finest level
    // can have, is the caller's bug, which an assertion stops, since the key would name another
    // block.
    #[test]
    #[should_panic(expected = "has 19 bits")]
    fn a_corner_beyond_the_finest_level_is_refused() {
        let key = Key::new(LEVEL_MAX, [0, 0, 1 << 19]);
        panic!("the key was made: {key:?}");
    }

    // Goal: a level above the finest is the caller's bug, which an assertion stops, although the
    // level field could hold it.
    #[test]
    #[should_panic(expected = "a key's level is at most 19: 20")]
    fn a_level_above_the_finest_is_refused() {
        let key = Key::new(20, [0, 0, 0]);
        panic!("the key was made: {key:?}");
    }
}
