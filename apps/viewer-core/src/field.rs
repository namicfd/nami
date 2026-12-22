//! Fields of an output: a stored variable, or else a derivation the viewer knows for the run's
//! equation system, or else unavailable, naming the missing inputs (ADR-20261217-0004, point 4).
//!
//! The viewer knows no derivation yet: advection, the only system so far, has none. So a field
//! that is not stored is unavailable, and its one missing input is the variable of its name.

use core::{error, fmt};

use ndf::index::{Description, VariableNumber};

/// A field that an output neither stores nor lets the viewer derive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unavailable {
    /// The field asked for.
    pub field: Box<str>,
    /// The run's equation system, for which the viewer knows no derivation of the field.
    pub system: Box<str>,
    /// The variables that the output would have to store for the field to be available.
    pub missing: Box<[Box<str>]>,
    /// The variables that the output does store.
    pub stored: Box<[Box<str>]>,
}

/// The stored variable that gives the field `name` of the output that `description` describes.
///
/// # Errors
///
/// [`Unavailable`], with the missing inputs, when the output stores no variable of that name.
pub fn find(description: &Description, name: &str) -> Result<VariableNumber, Unavailable> {
    assert!(!description.variables.is_empty(), "an output stores a variable");
    if let Some(variable) = description.variable(name) {
        return Ok(variable);
    }
    let stored: Box<[Box<str>]> =
        description.variables.iter().map(|variable| variable.name.clone()).collect();
    assert!(stored.iter().all(|other| &**other != name), "a stored variable is found first");
    Err(Unavailable {
        field: name.into(),
        system: description.problem.system.clone(),
        missing: Box::new([name.into()]),
        stored,
    })
}

impl fmt::Display for Unavailable {
    /// Writes one line: the field, its missing inputs, what the output stores, and the fix.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { field, system, missing, stored } = self;
        assert!(!missing.is_empty(), "an unavailable field misses an input");
        assert!(!stored.is_empty(), "an output stores a variable");
        write!(
            f,
            "the field `{field}` is unavailable: the viewer knows no derivation of it for the \
             system `{system}`, and the output does not store `{}`, only `{}`: open a checkpoint, \
             or ask for a stored variable",
            missing.join("`, `"),
            stored.join("`, `")
        )
    }
}

impl error::Error for Unavailable {}

#[cfg(test)]
mod tests {
    use ndf::index::Variable;
    use ndf::write::Values;

    use super::*;
    use crate::run::support::{Written, description};

    /// A description of an output of four cells that stores `density` and `speed`.
    fn two_variables() -> Description {
        let values = Values::F64(&[0.0; 4]);
        let written = Written { cells: [4, 1, 1], block_cells: [4, 1, 1], ..Written::new(values) };
        let mut described = description(&written);
        let density = described.variables.first().expect("the output's variable").clone();
        let speed = Variable { name: "speed".into(), ..density.clone() };
        described.variables = Box::new([density, speed]);
        assert_eq!(described.variables.len(), 2, "two variables");
        described
    }

    // Goal: a field whose name a stored variable has is that variable, at its own position.
    #[test]
    fn a_stored_variable_is_found_first() {
        let described = two_variables();
        assert_eq!(find(&described, "density"), Ok(VariableNumber::new(0)));
        assert_eq!(find(&described, "speed"), Ok(VariableNumber::new(1)));
    }

    // Goal: a field that is not stored and has no derivation is refused, and the refusal names
    // the field, the system, the missing input and what the output stores instead.
    #[test]
    fn a_missing_field_names_the_missing_inputs() {
        let refusal = find(&two_variables(), "pressure").expect_err("no `pressure` is stored");
        assert_eq!(&*refusal.missing, &["pressure".into()], "the missing input");
        assert_eq!(&*refusal.stored, &["density".into(), "speed".into()], "the stored ones");
        let message = refusal.to_string();
        for part in ["`pressure` is unavailable", "`advection`", "not store `pressure`"] {
            assert!(message.contains(part), "the message says {part}: {message}");
        }
        assert!(message.contains("only `density`, `speed`"), "what is stored: {message}");
    }
}
