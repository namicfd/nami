//! Equation systems, their wave-speed bounds and the face frame (ADR-0037).
//!
//! An equation system is a type that names its `Conserved`, `Primitive` and `Parameters` types
//! and gives the per-face physics: the conversions between conserved and primitive variables,
//! the physical flux along a face normal and a bound on the signal speed. `WaveSpeedBounds`
//! adds the bounds on a Riemann fan that generic solvers such as LLF ask for, and
//! `AdmissibleStates` says which states are physical, such as those of positive density.
//!
//! The flux, the signal-speed bound and the wave-speed bounds take states and parameters in the
//! **face frame**: the vector components are permuted so that the normal component comes
//! first. A vector of three components has its two transverse ones after it in cyclic order (for
//! an x face y, z; for a y face z, x; for a z face x, y): `Direction` maps such a vector from the
//! global frame into a face frame and back. Shallow water's vectors have two components, which a y
//! face swaps. On a structured grid this is an exact permutation, so a problem rotated by a
//! cyclic permutation of the axes gives the same bits (ADR-0037, point 3;
//! `docs/ARCHITECTURE.md`, § 4(b) and § 7.4).
//!
//! The traits say what every system must do beyond their signatures (ADR-20261225-0807, point 3).
//! `crates/kernels/tests/equation_systems.rs` checks it for each system, but for what its module
//! doc lists.
//!
//! The functions of a system are called once per face or per cell in loops over a row, so their
//! checks are `debug_assert!` (ADR-0004, ADR-0043). In every build they are backed by
//! assertions once per row: the Riemann solver folds its checks on the bounds that
//! [`WaveSpeedBounds`] returns into a flag that the face loop asserts once per row
//! (`crate::riemann`, ADR-20261215-1518), and the kernels assert that each row they write is
//! finite. The per-block backstop checks the state at the start of each step, not what a step
//! writes (`solver::time_loop`'s module doc).

use core::ops::{Add, Mul, Sub};

/// The direction of a face normal on a structured grid: the axis the normal points along.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// A face normal to x, between cells i − 1 and i.
    AlongX,
    /// A face normal to y, between cells j − 1 and j.
    AlongY,
    /// A face normal to z, between cells k − 1 and k.
    AlongZ,
}

impl Direction {
    /// The three directions, in axis order.
    pub const ALL: [Self; 3] = [Self::AlongX, Self::AlongY, Self::AlongZ];

    /// Permutes a vector from the global frame `[x, y, z]` into the face frame: the normal
    /// component first, then the transverse components in cyclic order.
    ///
    /// The permutation only moves components, so it is exact.
    #[must_use]
    pub fn to_face_frame<T>(self, vector: [T; 3]) -> [T; 3] {
        let [component_x, component_y, component_z] = vector;
        match self {
            Self::AlongX => [component_x, component_y, component_z],
            Self::AlongY => [component_y, component_z, component_x],
            Self::AlongZ => [component_z, component_x, component_y],
        }
    }

    /// Permutes a vector from the face frame `[normal, first transverse, second transverse]`
    /// back into the global frame `[x, y, z]`: the inverse of [`Direction::to_face_frame`].
    #[must_use]
    pub fn to_global_frame<T>(self, vector: [T; 3]) -> [T; 3] {
        let [normal, transverse_first, transverse_second] = vector;
        match self {
            Self::AlongX => [normal, transverse_first, transverse_second],
            Self::AlongY => [transverse_second, normal, transverse_first],
            Self::AlongZ => [transverse_first, transverse_second, normal],
        }
    }
}

/// A state or parameter set as seen in a face frame: every state and parameter type of a system
/// implements it, and only its vector components change.
///
/// An implementation puts the normal component of each of its vectors first and leaves its scalars
/// as they are. It only moves values, so both ways are exact, and each undoes the other bit for
/// bit. The number of components is the system's own (ADR-20261225-0807, point 4): vectors of three
/// are permuted with [`Direction::to_face_frame`] and [`Direction::to_global_frame`], while shallow
/// water's two are swapped for a y face, and a z face is refused.
pub trait FaceFrame: Copy {
    /// The same quantity in the frame of a face normal to `direction`.
    #[must_use]
    fn to_face_frame(self, direction: Direction) -> Self;

    /// The same quantity back in the global frame, from the frame of a face normal to
    /// `direction`.
    #[must_use]
    fn to_global_frame(self, direction: Direction) -> Self;
}

/// A state whose components can be checked to be finite.
///
/// Every conserved state implements it, and so every flux, so that a generic Riemann solver can
/// fold into its flag that its flux is finite (ADR-0004, Pair assertions across boundaries).
pub trait Finite {
    /// Returns true if every component is finite.
    fn is_finite(&self) -> bool;
}

/// A state whose components can all be zero.
///
/// Every conserved state implements it, and so every flux, so that a generic Riemann solver has a
/// value to return at a face where it can compute no flux ([`crate::riemann::CheckedFlux`]).
pub trait Zero {
    /// The value whose components are all zero.
    const ZERO: Self;
}

/// A system of hyperbolic conservation laws, ∂U/∂t + ∇·F(U) = 0 (ADR-0037, point 2).
///
/// The system is a type with no value: its functions take the state and the `Parameters`, such
/// as the velocity of linear advection, which are always spelled out in full. States and
/// parameters are in the face frame wherever a face normal is involved.
///
/// `Conserved` is also the type of a flux, so it has the component-wise arithmetic that a
/// generic Riemann solver needs: sums and differences of states and fluxes, and scaling by a
/// speed or a time step.
///
/// The two conversions undo each other up to rounding, and they give the same bits in every frame:
/// a state converted in the global frame and then moved to a face frame has the bits of the state
/// moved first. Without that a rotated problem would not keep its bits (ADR-20261225-0807,
/// point 3).
pub trait EquationSystem {
    /// The conserved variables U, whose cell averages the update advances.
    type Conserved: FaceFrame
        + Finite
        + Zero
        + Add<Output = Self::Conserved>
        + Sub<Output = Self::Conserved>
        + Mul<f64, Output = Self::Conserved>;

    /// The primitive variables, which reconstruction and the flux work with.
    type Primitive: FaceFrame;

    /// The physical parameters of the system, fixed for a run.
    type Parameters: FaceFrame;

    /// The primitive variables of a conserved state.
    fn primitive_from_conserved(
        conserved: Self::Conserved,
        parameters: &Self::Parameters,
    ) -> Self::Primitive;

    /// The conserved variables of a primitive state. A system may return those that are too large
    /// for an `f64` as they are, not finite, as [`EquationSystem::flux_physical`] may.
    fn conserved_from_primitive(
        primitive: Self::Primitive,
        parameters: &Self::Parameters,
    ) -> Self::Conserved;

    /// The physical flux F·n along the face normal, the first component of the face frame, for
    /// a state and parameters in the face frame.
    ///
    /// Where the flux of an admissible state is too large for an `f64`, a system may return it as
    /// it is, not finite, only if every Riemann solver used with it folds into its flag that its
    /// flux is finite (`crate::riemann`, A flux that is not finite). LLF, HLLE and HLLC do.
    /// `ExactBurgers` does not, so Burgers must assert that its flux is finite.
    fn flux_physical(primitive: Self::Primitive, parameters: &Self::Parameters) -> Self::Conserved;

    /// A guaranteed upper bound on the magnitude of every signal speed along the face normal,
    /// for a state and parameters in the face frame. It is at least zero, and a Riemann solver
    /// asserts that the speed it uses is at least this bound (`TIGER_STYLE.md`, Physical
    /// admissibility).
    fn signal_speed_max(primitive: Self::Primitive, parameters: &Self::Parameters) -> f64;
}

/// Signed bounds on signal speeds along the face normal: on the Riemann fan at one face
/// ([`WaveSpeedBounds::signal_speeds`]), or on the signal speeds of one state
/// ([`WaveSpeedBounds::signal_range`]).
///
/// The bounds are signed speeds along the face normal, not magnitudes: for a fan such as
/// (−3, −1), `lower` is −3 and `upper` is −1. `lower` is at most `upper`. A solver that uses the
/// bounds must assert it.
#[derive(Clone, Copy, Debug)]
pub struct SignalSpeeds {
    /// A signed lower bound on every signal speed along the face normal.
    pub lower: f64,
    /// A signed upper bound on every signal speed along the face normal.
    pub upper: f64,
}

impl SignalSpeeds {
    /// The bounds of a fan that no finite `f64`s are known to hold, such as that of two streams
    /// of gas that collide at a thousand times their sound speed at a γ near 1: (−∞, ∞).
    ///
    /// They are true bounds that no flux can be computed with. A solver returns a false flag for
    /// them, and no other complaint, so that the loop over the row stops the run with a message
    /// that names the cell and this cause (`crate::riemann::CheckedFlux`).
    pub const UNBOUNDED: Self = Self { lower: f64::NEG_INFINITY, upper: f64::INFINITY };

    /// True for [`SignalSpeeds::UNBOUNDED`]. Bounds of which one alone is infinite are a bug of
    /// the system that gives them, and false here.
    #[must_use]
    pub fn is_unbounded(self) -> bool {
        let lower_unbounded = self.lower <= f64::NEG_INFINITY;
        let upper_unbounded = self.upper >= f64::INFINITY;
        // `&`, not `&&`: the solvers fold it into their flags without a branch.
        lower_unbounded & upper_unbounded
    }
}

/// Bounds on the Riemann fan of a system, for generic solvers such as LLF and HLLE (ADR-0037,
/// point 2), and the signed range of one state's signal speeds, which a solver checks them
/// against.
///
/// Between equal states the generic solvers must give the system's
/// [`EquationSystem::flux_physical`], up to rounding (ADR-20261225-0807, point 3).
pub trait WaveSpeedBounds: EquationSystem {
    /// Speeds that bound every wave of the Riemann problem between `left` and `right` along the
    /// face normal: `lower` is at most, and `upper` at least, every signed signal speed of the
    /// fan, and they hold the [`WaveSpeedBounds::signal_range`] of each state: `lower` is at
    /// most each one's `lower`, and `upper` at least each one's `upper`. They are finite, or
    /// [`SignalSpeeds::UNBOUNDED`] where the system knows no finite bounds.
    /// The states and parameters are in the face frame.
    ///
    /// That the bounds hold every wave is a proof that each system owes (ADR-0036, point 2). No
    /// check of a solver shows it: LLF and HLLE compare the bounds with the two states alone
    /// (`crate::riemann`, The checks on the fan).
    fn signal_speeds(
        left: Self::Primitive,
        right: Self::Primitive,
        parameters: &Self::Parameters,
    ) -> SignalSpeeds;

    /// The signed range of the signal speeds of one state along the face normal: its slowest
    /// signal speed, such as u − c for gas dynamics, and its fastest, such as u + c. The state
    /// and parameters are in the face frame. `lower` is at most `upper`, and both lie within
    /// [`EquationSystem::signal_speed_max`] of 0.
    ///
    /// A Riemann solver checks that its fan holds both sides' ranges, which catches a fan that
    /// is too narrow on one side only, as a check against [`EquationSystem::signal_speed_max`],
    /// a magnitude, cannot (`crate::riemann`).
    fn signal_range(primitive: Self::Primitive, parameters: &Self::Parameters) -> SignalSpeeds;
}

/// A variable of a state that is not admissible, for the message that refuses the state.
#[derive(Clone, Copy, Debug)]
pub struct InadmissibleVariable {
    /// The name of the variable, such as "pressure". It may be a primitive variable.
    pub name: &'static str,
    /// Its value.
    pub value: f64,
}

/// The admissible states of a system: those that are physical, such as the states of positive
/// density and pressure of gas dynamics (`TIGER_STYLE.md`, Physical admissibility).
///
/// It is a part of the equation-system extension point, beside [`WaveSpeedBounds`], for the solver
/// to refuse a state that is not admissible. No system makes a state admissible by changing it, and
/// a state that is not finite is never admissible.
pub trait AdmissibleStates: EquationSystem {
    /// True if the primitive state is admissible, in the global frame or a face frame.
    ///
    /// It is computed without a branch and asserts nothing about the state, so that a loop over a
    /// row folds it into a flag that it asserts once per row, in every build
    /// (ADR-20261215-1518).
    #[must_use]
    fn is_admissible(primitive: Self::Primitive, parameters: &Self::Parameters) -> bool;

    /// The first variable that makes the conserved state inadmissible, or `None` if the state is
    /// admissible: [`EquationSystem::primitive_from_conserved`] then gives an admissible primitive
    /// state.
    ///
    /// It is for a check that reports a wrong state as an error instead of stopping at it, as
    /// [`EquationSystem::primitive_from_conserved`] does in a checked build.
    #[must_use]
    fn inadmissible_variable(
        conserved: Self::Conserved,
        parameters: &Self::Parameters,
    ) -> Option<InadmissibleVariable>;
}

#[cfg(test)]
mod tests {
    use super::{Direction, SignalSpeeds};

    /// A vector whose components are distinct, so a permutation that moves one is seen.
    const GLOBAL: [f64; 3] = [1.5, -2.25, 0.1];

    // Goal: only the pair (−∞, ∞) is unbounded. One infinite bound, a NaN, the pair the wrong way
    // round and finite bounds, however large, are not, so that they still fail a solver's checks.
    #[test]
    fn only_two_infinite_bounds_are_unbounded() {
        assert!(SignalSpeeds::UNBOUNDED.is_unbounded(), "the constant is unbounded");
        let (infinity, nan) = (f64::INFINITY, f64::NAN);
        let bounded = [
            (-infinity, f64::MAX),
            (f64::MIN, infinity),
            (f64::MIN, f64::MAX),
            (infinity, -infinity),
            (nan, infinity),
            (-infinity, nan),
        ];
        for (lower, upper) in bounded {
            assert!(!SignalSpeeds { lower, upper }.is_unbounded(), "({lower:e}, {upper:e})");
        }
    }

    fn bits(vector: [f64; 3]) -> [u64; 3] {
        vector.map(f64::to_bits)
    }

    // Goal: the face frame starts with the component along the face normal, and the transverse
    // components follow in cyclic order: y, z for an x face; z, x for a y face; x, y for a z face.
    #[test]
    fn permutation_puts_the_normal_component_first() {
        let [along_x, along_y, along_z] = GLOBAL;
        let face_x = Direction::AlongX.to_face_frame(GLOBAL);
        let face_y = Direction::AlongY.to_face_frame(GLOBAL);
        let face_z = Direction::AlongZ.to_face_frame(GLOBAL);
        assert_eq!(bits(face_x), bits([along_x, along_y, along_z]), "x face: x, then y, z");
        assert_eq!(bits(face_y), bits([along_y, along_z, along_x]), "y face: y, then z, x");
        assert_eq!(bits(face_z), bits([along_z, along_x, along_y]), "z face: z, then x, y");
    }

    // Goal: the permutation is exact. Into the face frame and back gives the same bits in every
    // direction, and so does the reverse order, including for signed zero and the extremes.
    #[test]
    fn permutation_round_trips_exactly() {
        let vectors = [GLOBAL, [-0.0, f64::MIN_POSITIVE, f64::MAX], [1.0e-310, -1.0e300, 3.0]];
        for direction in Direction::ALL {
            for vector in vectors {
                let face = direction.to_face_frame(vector);
                let global = direction.to_global_frame(vector);
                assert_eq!(
                    bits(direction.to_global_frame(face)),
                    bits(vector),
                    "global to face and back, {direction:?}",
                );
                assert_eq!(
                    bits(direction.to_face_frame(global)),
                    bits(vector),
                    "face to global and back, {direction:?}",
                );
            }
        }
    }

    // Goal: the rotation that maps x to y and y to z maps the face frame of an x face onto that
    // of a y face, and so on cyclically, which is what makes a rotated problem give the same
    // bits (`docs/ARCHITECTURE.md`, § 7.4).
    #[test]
    fn cyclic_rotation_of_the_axes_keeps_the_face_frame() {
        let [along_x, along_y, along_z] = GLOBAL;
        let face_x = Direction::AlongX.to_face_frame(GLOBAL);
        let rotated = [along_z, along_x, along_y];
        let face_y = Direction::AlongY.to_face_frame(rotated);
        assert_eq!(bits(face_y), bits(face_x), "x rotated onto y");
        let rotated_twice = [along_y, along_z, along_x];
        let face_z = Direction::AlongZ.to_face_frame(rotated_twice);
        assert_eq!(bits(face_z), bits(face_x), "x rotated onto z");
    }
}
