//! The example problem `burgers`: inviscid Burgers' equation along one axis of the unit cube
//! (ADR-0037, ADR-0041).
//!
//! The scalar u obeys ∂u/∂t + ∂(½u²)/∂x = 0 along the one active axis, with periodic boundaries,
//! from one of two initial profiles of the M1 plan
//! (`docs/exec-plans/active/m1-burgers/plan.md`, The references), which `burgers.profile` names:
//!
//! - `smooth`: u₀(x) = c + b · 16 x² (1 − x)², with c = `burgers.offset` and b = `burgers.bump`;
//! - `riemann`: `burgers.state_a` on [0, ½) and `burgers.state_b` on [½, 1), a Riemann problem at ½
//!   and another across the periodic wrap.
//!
//! Each cell starts from the average of the profile over the cell. No key has a default, so a
//! configuration of one profile gives the values of the other too. Each of the four values
//! lies within [`STATE_MAX`] of zero, and the solver refuses a state that is zero everywhere, whose
//! time step is unbounded.
//!
//! The problem lives here, not in `crates/solver/examples/burgers.rs`, so that the tests in
//! `crates/solver/tests/burgers_example.rs` run the example's own problem: a test cannot import
//! an example. The example's `main` hands [`Combinations`] to `crate::cli::main_compiled`.

use core::marker::PhantomData;

use base::index::{CellIndex, CellSliceMut};
use base::rows::{AxisExtent, Extents, RowPosition, VariableIndex};
use kernels::burgers::{Burgers, BurgersParameters};
use mesh::block::{AxisGeometry, BlockMut};

use crate::cli::{
    self, Compiled, KEY_INTEGRATOR, KEY_OUTPUTS, KEY_RECONSTRUCTION, KEY_RIEMANN_SOLVER, Offer,
};
use crate::config::{Config, Key, Kind};
use crate::problem::{
    BurgersDonorCellExact, BurgersDonorCellHlle, BurgersDonorCellLlf, BurgersPlmMcExactSspRk2,
    BurgersPlmMcExactSspRk3, BurgersPlmMcHlleSspRk2, BurgersPlmMcHlleSspRk3, BurgersPlmMcLlfSspRk2,
    BurgersPlmMcLlfSspRk3, BurgersPlmMinmodExactSspRk2, BurgersPlmMinmodExactSspRk3,
    BurgersPlmMinmodHlleSspRk2, BurgersPlmMinmodHlleSspRk3, BurgersPlmMinmodLlfSspRk2,
    BurgersPlmMinmodLlfSspRk3, BurgersPlmVanLeerExactSspRk2, BurgersPlmVanLeerExactSspRk3,
    BurgersPlmVanLeerHlleSspRk2, BurgersPlmVanLeerHlleSspRk3, BurgersPlmVanLeerLlfSspRk2,
    BurgersPlmVanLeerLlfSspRk3, COMBINATIONS, Combination, Problem,
};
use crate::time_loop::{
    InitError, InitReason, KEY_BOUNDARY, KEY_BUDGET, KEY_CELLS_X, KEY_CELLS_Y, KEY_CELLS_Z,
    KEY_COURANT, KEY_END, KEY_RUN_DIRECTORY,
};

/// The initial profile: `smooth` or `riemann`.
pub const KEY_PROFILE: Key = Key {
    name: "burgers.profile",
    kind: Kind::Text,
    meaning: "the initial profile, `smooth` or `riemann`",
    defines_problem: true,
};

/// The offset c of the smooth profile.
pub const KEY_OFFSET: Key = Key {
    name: "burgers.offset",
    kind: Kind::Float,
    meaning: "the offset c of the smooth profile",
    defines_problem: true,
};

/// The bump b of the smooth profile.
pub const KEY_BUMP: Key = Key {
    name: "burgers.bump",
    kind: Kind::Float,
    meaning: "the height b of the smooth profile's bump",
    defines_problem: true,
};

/// The state `u_A` of the Riemann problem, on [0, ½).
pub const KEY_STATE_A: Key = Key {
    name: "burgers.state_a",
    kind: Kind::Float,
    meaning: "the state on [0, 1/2) of the Riemann problem",
    defines_problem: true,
};

/// The state `u_B` of the Riemann problem, on [½, 1).
pub const KEY_STATE_B: Key = Key {
    name: "burgers.state_b",
    kind: Kind::Float,
    meaning: "the state on [1/2, 1) of the Riemann problem",
    defines_problem: true,
};

/// The keys of the solver, of the command line, of the scheme, and of the problem.
const SCHEMA: [Key; 17] = [
    KEY_CELLS_X,
    KEY_CELLS_Y,
    KEY_CELLS_Z,
    KEY_BOUNDARY,
    KEY_COURANT,
    KEY_END,
    KEY_BUDGET,
    KEY_RUN_DIRECTORY,
    KEY_OUTPUTS,
    KEY_RECONSTRUCTION,
    KEY_RIEMANN_SOLVER,
    KEY_INTEGRATOR,
    KEY_PROFILE,
    KEY_OFFSET,
    KEY_BUMP,
    KEY_STATE_A,
    KEY_STATE_B,
];

/// The largest magnitude of c, b, `u_A` and `u_B`.
///
/// The flux ½u² overflows in `f64` for |u| from about 10¹⁵⁴, which the kernels assert against. The
/// states of a profile are at most twice this bound, so it leaves a wide margin, and a value
/// above it is an operating error, which the problem refuses.
pub const STATE_MAX: f64 = 1.0e100;

/// The position of the jump of the Riemann problem inside the domain.
const MIDDLE: f64 = 0.5;

/// The one variable of Burgers' equation: the scalar u.
const SCALAR: VariableIndex = VariableIndex::new(0);

/// The edges of a cell along the active axis: it covers [`low`, `high`).
#[derive(Clone, Copy, Debug)]
struct Edges {
    /// The lower edge.
    low: f64,
    /// The upper edge, above the lower.
    high: f64,
}

/// An initial profile on [0, 1), extended with period 1.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Profile {
    /// The polynomial u₀(x) = c + b · 16 x² (1 − x)².
    Smooth {
        /// The offset c.
        offset: f64,
        /// The height b of the bump, its value at ½ above the offset.
        bump: f64,
    },
    /// Two constant states, which meet at ½ and across the periodic wrap.
    Riemann {
        /// The state `u_A` on [0, ½).
        state_a: f64,
        /// The state `u_B` on [½, 1).
        state_b: f64,
    },
}

/// Burgers' equation along the active axis with the combination `C`, from the profile that the
/// configuration chooses.
#[derive(Debug)]
struct Chosen<C>(PhantomData<C>);

/// Every Burgers combination of `crate::problem::COMBINATIONS`, of which the configuration
/// chooses one, with the example's problem.
#[derive(Clone, Copy, Debug)]
pub struct Combinations;

impl Compiled for Combinations {
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn offer_each<O: Offer>(&self, offer: &mut O) {
        // The offers below are one per Burgers entry of COMBINATIONS, whose type names start
        // with `Burgers`: a new one needs one here too.
        let burgers = COMBINATIONS.iter().filter(|name| name.starts_with("Burgers")).count();
        assert_eq!(burgers, 21, "the example offers every Burgers combination of the solver");
        assert!(cli::schema_holds_scheme_keys(&SCHEMA), "the configuration chooses the scheme");
        offer.offer(Chosen::<BurgersDonorCellLlf>(PhantomData));
        offer.offer(Chosen::<BurgersDonorCellHlle>(PhantomData));
        offer.offer(Chosen::<BurgersDonorCellExact>(PhantomData));
        offer.offer(Chosen::<BurgersPlmMinmodLlfSspRk2>(PhantomData));
        offer.offer(Chosen::<BurgersPlmMinmodLlfSspRk3>(PhantomData));
        offer.offer(Chosen::<BurgersPlmMinmodHlleSspRk2>(PhantomData));
        offer.offer(Chosen::<BurgersPlmMinmodHlleSspRk3>(PhantomData));
        offer.offer(Chosen::<BurgersPlmMinmodExactSspRk2>(PhantomData));
        offer.offer(Chosen::<BurgersPlmMinmodExactSspRk3>(PhantomData));
        offer.offer(Chosen::<BurgersPlmVanLeerLlfSspRk2>(PhantomData));
        offer.offer(Chosen::<BurgersPlmVanLeerLlfSspRk3>(PhantomData));
        offer.offer(Chosen::<BurgersPlmVanLeerHlleSspRk2>(PhantomData));
        offer.offer(Chosen::<BurgersPlmVanLeerHlleSspRk3>(PhantomData));
        offer.offer(Chosen::<BurgersPlmVanLeerExactSspRk2>(PhantomData));
        offer.offer(Chosen::<BurgersPlmVanLeerExactSspRk3>(PhantomData));
        offer.offer(Chosen::<BurgersPlmMcLlfSspRk2>(PhantomData));
        offer.offer(Chosen::<BurgersPlmMcLlfSspRk3>(PhantomData));
        offer.offer(Chosen::<BurgersPlmMcHlleSspRk2>(PhantomData));
        offer.offer(Chosen::<BurgersPlmMcHlleSspRk3>(PhantomData));
        offer.offer(Chosen::<BurgersPlmMcExactSspRk2>(PhantomData));
        offer.offer(Chosen::<BurgersPlmMcExactSspRk3>(PhantomData));
    }
}

impl Profile {
    /// The profile that `config` chooses, with its values.
    ///
    /// # Errors
    ///
    /// [`InitReason::Configuration`], naming the key, for a value whose magnitude is above
    /// [`STATE_MAX`], of either profile, or a name that is not a profile's.
    fn read(config: &Config) -> Result<Self, InitError> {
        let [offset, bump, state_a, state_b] = [
            state_read(config, KEY_OFFSET)?,
            state_read(config, KEY_BUMP)?,
            state_read(config, KEY_STATE_A)?,
            state_read(config, KEY_STATE_B)?,
        ];
        // #[gamma::skip(iter.all_to_any, collection.reverse_array, reason = "each is bounded")]
        let bounded = [offset, bump, state_a, state_b].iter().all(|value| value.abs() <= STATE_MAX);
        assert!(bounded, "`state_read` refuses a value above STATE_MAX");
        match config.text(KEY_PROFILE.name) {
            "smooth" => Ok(Self::Smooth { offset, bump }),
            "riemann" => Ok(Self::Riemann { state_a, state_b }),
            other => Err(refused(format!(
                "{} = {other:?} is not a profile; set it to \"smooth\" or \"riemann\"",
                KEY_PROFILE.name
            ))),
        }
    }

    /// The average of the profile over `cell`.
    fn average(self, cell: Edges) -> f64 {
        let Edges { low, high } = cell;
        assert!(low >= 0.0, "a cell of the unit cube starts at 0 or above: {low}");
        assert!(high > low, "a cell has a positive width: [{low}, {high})");
        assert!(high <= 1.0, "a cell of the unit cube ends at 1 or below: {high}");
        let average = match self {
            // The antiderivative of 16 x² (1 − x)² is 16 x³ (1/3 − x/2 + x²/5).
            Self::Smooth { offset, bump } => {
                let antiderivative = |point: f64| {
                    16.0 * point * point * point * (1.0 / 3.0 - point / 2.0 + point * point / 5.0)
                };
                offset + bump * ((antiderivative(high) - antiderivative(low)) / (high - low))
            }
            Self::Riemann { state_a, .. } if high <= MIDDLE => state_a,
            Self::Riemann { state_b, .. } if low >= MIDDLE => state_b,
            // The middle cell of an odd count holds the jump. For some even counts, such as 98,
            // the edge at ½ is rounded to just below it, and the cell above it holds that sliver.
            Self::Riemann { state_a, state_b } => {
                (state_a * (MIDDLE - low) + state_b * (high - MIDDLE)) / (high - low)
            }
        };
        assert!(average.is_finite(), "an average of a bounded profile is finite");
        average
    }
}

/// The error for a value of the configuration that the problem cannot use.
fn refused(message: String) -> InitError {
    assert!(!message.is_empty(), "the message says what is wrong and how to fix it");
    assert!(!message.contains('\n'), "an error is one line: {message}");
    InitError { reason: InitReason::Configuration, message: message.into() }
}

/// The value of `key`, one of the four that set the states of a profile.
///
/// # Errors
///
/// [`InitReason::Configuration`], naming the key, when its magnitude is above [`STATE_MAX`].
fn state_read(config: &Config, key: Key) -> Result<f64, InitError> {
    let value = config.float(key.name);
    assert!(value.is_finite(), "the configuration checked that {} is finite", key.name);
    if value.abs() > STATE_MAX {
        return Err(refused(format!(
            "{} = {value:e} is too large: the flux is quadratic; set it from -{STATE_MAX:e} \
             to {STATE_MAX:e}",
            key.name
        )));
    }
    assert!((value * value).is_finite(), "the flux of an accepted value is finite");
    Ok(value)
}

/// The edges of interior cell `cell` along `axis`.
fn edges(axis: AxisGeometry, cell: u32) -> Edges {
    assert!(axis.origin >= 0.0, "a block of the unit cube starts at 0 or above");
    assert!(axis.spacing > 0.0, "an axis's cells have a positive spacing: {}", axis.spacing);
    let low = axis.origin + f64::from(cell) * axis.spacing;
    let high = axis.origin + f64::from(cell + 1) * axis.spacing;
    assert!(high > low, "a cell has a positive width");
    Edges { low, high }
}

/// The positions of the interior cells of an axis.
fn interior(extent: AxisExtent) -> impl Iterator<Item = CellIndex> + Clone {
    let start = extent.ghosts.value();
    let span = start..start + extent.interior.value();
    assert!(!span.is_empty(), "an axis has interior cells");
    assert!(
        extent.ghosts <= extent.interior,
        "an axis has at least as many interior cells as ghosts"
    );
    span.map(CellIndex::new)
}

/// The interior cells of a 1D block with `extents`, each as its row and its position along the
/// row, in order along the block's active axis.
fn interior_cells(extents: Extents) -> impl Iterator<Item = (RowPosition, CellIndex)> {
    // #[gamma::skip(collection.reverse_array, reason = "a count ignores the order")]
    let axes = [extents.row, extents.along_y, extents.along_z];
    let active = axes.iter().filter(|extent| extent.interior.value() > 1).count();
    assert_eq!(active, 1, "the solver checked that one axis is active");
    let (columns, cells) = (interior(extents.along_y), interior(extents.row));
    interior(extents.along_z)
        .flat_map(move |along_z| {
            columns.clone().map(move |along_y| RowPosition { along_y, along_z })
        })
        .flat_map(move |position| cells.clone().map(move |cell| (position, cell)))
}

impl<C: Combination<System = Burgers>> Problem for Chosen<C> {
    type Combination = C;
    type Settings = Profile;

    const NAME: &'static str = "burgers";
    const SCHEMA: &'static [Key] = &SCHEMA;

    fn parameters(&self, config: &Config) -> Result<(BurgersParameters, Profile), InitError> {
        Ok((BurgersParameters, Profile::read(config)?))
    }

    fn initial_conditions(
        &self,
        _parameters: &BurgersParameters,
        settings: &Profile,
        block: &mut BlockMut<'_>,
    ) {
        assert_eq!(block.layout().variables().value(), 1, "Burgers' equation has one variable");
        let extents = block.layout().shape().extents();
        let geometry = block.geometry();
        // #[gamma::skip(collection.reverse_array, reason = "only one axis is active")]
        let axes = [
            (extents.row, geometry.row),
            (extents.along_y, geometry.along_y),
            (extents.along_z, geometry.along_z),
        ];
        let active = axes.into_iter().find(|(extent, _)| extent.interior.value() > 1);
        let (extent, axis) = active.expect("the solver checked that one axis is active");
        let mut averages =
            (0..extent.interior.value()).map(|cell| settings.average(edges(axis, cell)));
        let state = block.state_mut();
        for (position, cell) in interior_cells(extents) {
            let mut row = CellSliceMut::new(state.row_mut(SCALAR, position));
            row[cell] = averages.next().expect("an average per interior cell");
        }
        assert!(averages.next().is_none(), "every interior cell is set");
    }
}

#[cfg(test)]
mod tests {
    use core::any;
    use core::marker::PhantomData;

    use base::index::CellCount;
    use base::rows::VariableCount;
    use kernels::burgers::BurgersParameters;
    use mesh::block::{AxisGeometry, BlockLayout, BlockMut, Geometry, InteriorCells};

    use super::{
        Chosen, Combinations, Edges, KEY_BUMP, KEY_OFFSET, KEY_STATE_A, KEY_STATE_B, Profile,
        STATE_MAX,
    };
    use crate::cli::{Compiled as _, Offer, VariableNames};
    use crate::config::{Config, Input};
    use crate::problem::{BurgersDonorCellExact, COMBINATIONS, Problem, Selectable, SystemOf};
    use crate::time_loop::{InitError, InitReason};

    /// The type name of each combination that it was offered, without its path, in order. The
    /// slots after the last are empty.
    struct Offered([Option<&'static str>; COMBINATIONS.len()]);

    impl Offer for Offered {
        fn offer<P>(&mut self, _problem: P)
        where
            P: Problem,
            P::Combination: Selectable,
            SystemOf<P::Combination>: VariableNames,
        {
            let path = any::type_name::<P::Combination>();
            let name = path.rsplit("::").next().expect("a type has a name");
            assert!(!name.is_empty(), "{path}: the name follows the path");
            let slot = self.0.iter_mut().find(|slot| slot.is_none());
            *slot.expect("at most as many offers as combinations") = Some(name);
        }
    }

    // Goal: the example offers each Burgers combination of the solver once, and nothing else, so
    // that a configuration can choose any of them. Method: compare the type names of the offered
    // combinations with the entries of COMBINATIONS that start with `Burgers`.
    #[test]
    fn every_burgers_combination_is_offered_once() {
        let mut slots = Offered([None; COMBINATIONS.len()]);
        Combinations.offer_each(&mut slots);
        let mut offered: Vec<&str> = slots.0.into_iter().flatten().collect();
        offered.sort_unstable();
        let is_burgers = |name: &&str| name.starts_with("Burgers");
        let mut expected: Vec<&str> = COMBINATIONS.iter().copied().filter(is_burgers).collect();
        expected.sort_unstable();
        assert!(!expected.is_empty(), "the solver has Burgers combinations");
        assert_eq!(offered, expected, "the offered combinations and those of COMBINATIONS");
    }

    /// The profile that a configuration with `values` in its table `burgers` gives.
    fn profile_of(values: &str) -> Result<Profile, InitError> {
        assert!(values.ends_with('\n'), "the values are lines");
        let text = format!(
            "[mesh]\ncells_x = 4\ncells_y = 1\ncells_z = 1\nboundary = \"periodic\"\n\
             [time]\ncourant = 0.3\nend = 0.25\n[memory]\nbudget_bytes = 1048576\n\
             [run]\ndirectory = \"run\"\n\
             [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
             [scheme]\nreconstruction = \"donor cell\"\nriemann_solver = \"exact\"\n\
             integrator = \"forward Euler\"\n[burgers]\n{values}"
        );
        let input = Input { file: "burgers.toml", text: &text, overrides: &[] };
        let config = Config::parse(input, Combinations::SCHEMA).expect("the text parses");
        Profile::read(&config)
    }

    // Goal: the averages of each profile are those of its formula. The smooth profile's over the
    // whole period is c + 8b/15, by the integral of 16 x² (1 − x)², and over each half the same,
    // by symmetry; the Riemann problem's is the state of the cell's side, and in a cell across ½
    // the two states weighted by their shares, here ¼ and ¾. Method: values that are exact in
    // binary for the Riemann problem, and a few roundings of room for the smooth one.
    #[test]
    fn the_averages_are_the_profiles() {
        let smooth = Profile::Smooth { offset: 1.0, bump: 0.5 };
        let expected = 1.0 + 0.5 * 8.0 / 15.0;
        for (low, high) in [(0.0, 1.0), (0.0, 0.5), (0.5, 1.0)] {
            let average = smooth.average(Edges { low, high });
            let distance = (average - expected).abs();
            assert!(distance <= 16.0 * f64::EPSILON, "[{low}, {high}): {average}");
        }
        let riemann = Profile::Riemann { state_a: -1.0, state_b: 3.0 };
        for (low, high, state) in
            [(0.25, 0.5, -1.0_f64), (0.5, 0.75, 3.0), (0.4375, 0.6875, 2.0), (0.0, 0.25, -1.0)]
        {
            let average = riemann.average(Edges { low, high });
            assert_eq!(average.to_bits(), state.to_bits(), "[{low}, {high}): {average}");
        }
    }

    // Goal: a configuration gives the profile it names, with that profile's own values, and the
    // problem refuses, with an error that names the key, a profile it does not have and a value
    // above `STATE_MAX` of either profile. The largest that it takes passes, of either sign.
    #[test]
    fn the_configuration_chooses_the_profile_and_its_values() {
        let given = |profile: &str, offset: f64, state_b: f64| {
            profile_of(&format!(
                "profile = \"{profile}\"\noffset = {offset:?}\nbump = 0.5\n\
                 state_a = -1.0\nstate_b = {state_b:?}\n"
            ))
        };
        let smooth = given("smooth", -STATE_MAX, 2.0).expect("the smooth profile reads");
        assert_eq!(smooth, Profile::Smooth { offset: -STATE_MAX, bump: 0.5 });
        let riemann = given("riemann", 1.0, STATE_MAX).expect("the Riemann problem reads");
        assert_eq!(riemann, Profile::Riemann { state_a: -1.0, state_b: STATE_MAX });
        for (profile, offset, state_b, key) in [
            ("pulse", 1.0, 2.0, "burgers.profile"),
            ("smooth", 1.0, -1.0e101, "burgers.state_b"),
            ("smooth", 1.0e101, 2.0, "burgers.offset"),
        ] {
            let error = given(profile, offset, state_b).expect_err("the value is refused");
            assert_eq!(error.reason, InitReason::Configuration, "{key}");
            assert!(error.message.starts_with(&format!("{key} = ")), "{key}: {}", error.message);
        }
    }

    // Goal: a cell that ends or starts at the jump holds its side's state bit for bit, not an
    // average of the two that is rounded. Method: 0.1 weighted by the width of either cell and
    // divided by it again is not 0.1.
    #[test]
    fn a_cell_beside_the_jump_holds_its_state_exactly() {
        let state = 0.1_f64;
        let riemann = Profile::Riemann { state_a: state, state_b: state };
        for (low, high) in [(0.1, 0.5), (0.5, 0.9)] {
            let width = high - low;
            let weighted = (state * width) / width;
            assert_ne!(weighted.to_bits(), state.to_bits(), "[{low}, {high}): it rounds");
            let average = riemann.average(Edges { low, high });
            assert_eq!(average.to_bits(), state.to_bits(), "[{low}, {high}): {average}");
        }
    }

    // Goal: the problem refuses each of the four values above `STATE_MAX` with an error that
    // names its key, not a panic. Method: a configuration that it takes, with one value replaced.
    #[test]
    fn the_problem_refuses_each_value_that_is_too_large() {
        let text = "[mesh]\ncells_x = 4\ncells_y = 1\ncells_z = 1\nboundary = \"periodic\"\n\
                    [time]\ncourant = 0.3\nend = 0.25\n[memory]\nbudget_bytes = 1048576\n\
                    [run]\ndirectory = \"run\"\n\
                    [output.log]\nkind = \"scalars\"\nstep_interval = 1\n\
                    [scheme]\nreconstruction = \"donor cell\"\nriemann_solver = \"exact\"\n\
                    integrator = \"forward Euler\"\n\
                    [burgers]\nprofile = \"smooth\"\noffset = 1.0\nbump = 0.5\n\
                    state_a = -1.0\nstate_b = 2.0\n";
        let settings = |overrides: &[&str]| {
            let input = Input { file: "burgers.toml", text, overrides };
            let config = Config::parse(input, Combinations::SCHEMA).expect("the text parses");
            let problem = Chosen::<BurgersDonorCellExact>(PhantomData);
            problem.parameters(&config).map(|(_, profile)| profile)
        };
        let taken = settings(&[]).expect("the problem takes the text's values");
        assert_eq!(taken, Profile::Smooth { offset: 1.0, bump: 0.5 });
        for key in [KEY_OFFSET, KEY_BUMP, KEY_STATE_A, KEY_STATE_B] {
            let name = key.name;
            let error = settings(&[&format!("{name}=1.0e101")]).expect_err("it is too large");
            assert_eq!(error.reason, InitReason::Configuration, "{name}");
            assert!(error.message.starts_with(&format!("{name} = ")), "{name}: {}", error.message);
        }
    }

    // Goal: two cells, the fewest of an active axis, are set along whichever axis is active, and
    // no ghost cell is. Method: the two halves of the Riemann problem, in a block with one ghost
    // cell on each side of them.
    #[test]
    fn two_cells_along_any_axis_take_the_two_states() {
        let profile = Profile::Riemann { state_a: -1.0, state_b: 3.0 };
        for cells in [[2, 1, 1], [1, 2, 1], [1, 1, 2]] {
            let interior = {
                let [row, along_y, along_z] = cells.map(CellCount::new);
                InteriorCells { row, along_y, along_z }
            };
            let layout = BlockLayout::new(interior, CellCount::new(1), VariableCount::new(1));
            let geometry = {
                let axis = |count| AxisGeometry { origin: 0.0, spacing: 1.0 / f64::from(count) };
                let [row, along_y, along_z] = cells.map(axis);
                Geometry { row, along_y, along_z }
            };
            let mut values = [7.0_f64; 4];
            let mut block = BlockMut::new(layout, geometry, &mut values);
            let problem = Chosen::<BurgersDonorCellExact>(PhantomData);
            problem.initial_conditions(&BurgersParameters, &profile, &mut block);
            let expected = [7.0_f64, -1.0, 3.0, 7.0].map(f64::to_bits);
            assert_eq!(values.map(f64::to_bits), expected, "{cells:?}: {values:?}");
        }
    }
}
