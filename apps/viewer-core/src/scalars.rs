//! The scalars of a run over time, such as the drift of the totals, dt and activations, for the
//! scalars view (ADR-20261217-0004, point 10).
//!
//! [`read`] takes any file in the format of a `scalars` output (ADR-20261217-0003, point 8): JSON
//! Lines, where each line holds one step's number, time, time step, totals and activation counts.
//! It ignores keys that it does not know. [`Scalars::columns`] then gives the numbers that the
//! view plots, against the step or the time, and [`envelope`] bounds the points of a long file's
//! line without hiding an extreme.

use std::fs;
use std::path::Path;

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use task_model::json::{self, Value};

use crate::scene::Sample;

/// What a scalars view can plot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quantity {
    /// The drift of each total from its first value.
    Drift,
    /// The time step.
    TimeStep,
    /// The activation count of each positivity mechanism or floor.
    Activations,
}

/// What a scalars view plots its quantity against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Against {
    /// The step's number.
    Step,
    /// The time at the end of the step.
    Time,
}

/// The records of a scalars file, all with the same totals and mechanisms.
#[derive(Clone, Debug, PartialEq)]
pub struct Scalars {
    /// The names of the totals, at least one, in the file's order.
    pub total_names: Box<[Box<str>]>,
    /// The names of the positivity mechanisms and floors, in the file's order; there may be none.
    pub mechanism_names: Box<[Box<str>]>,
    /// The records, at least one, in the file's order.
    pub records: Box<[Record]>,
}

/// One line of a scalars file.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// The step's number.
    pub step: u64,
    /// The time at the end of the step.
    pub time: f64,
    /// The length of the step.
    pub time_step: f64,
    /// Each total, in the order of [`Scalars::total_names`].
    pub totals: Box<[f64]>,
    /// Each activation count, in the order of [`Scalars::mechanism_names`].
    pub activations: Box<[u64]>,
}

/// A named series of numbers, one for each record.
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    /// What the numbers are.
    pub name: String,
    /// The numbers, all finite.
    pub values: Box<[f64]>,
}

/// One line of a scalars file, with the names that it gives.
#[derive(Clone, Debug)]
struct Line {
    /// The names of its totals.
    total_names: Box<[Box<str>]>,
    /// The names of its mechanisms.
    mechanism_names: Box<[Box<str>]>,
    /// Its numbers.
    record: Record,
}

/// The members of an object of a line, each a number under a name.
#[derive(Clone, Debug)]
struct Entries<Number> {
    /// The names, in the line's order.
    names: Box<[Box<str>]>,
    /// The number under each name.
    values: Box<[Number]>,
}

/// The scalars in the file `path`.
///
/// # Errors
///
/// A file that cannot be read, or text that [`parse`] refuses; the message names the file.
pub fn read(path: &Path) -> Result<Scalars> {
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    parse(&text).with_context(|| format!("no scalars in {}", path.display()))
}

/// The scalars that `text`, JSON Lines, holds.
///
/// # Errors
///
/// - no line;
/// - a line that is not one JSON object, that lacks a key, or that holds another kind of value
///   there, a number out of range, or a name that is empty or has a control character, named by its
///   number;
/// - a line without a total, or with other totals or mechanisms than the first line;
/// - a line whose step is not after the line before's, or whose time is before it.
pub fn parse(text: &str) -> Result<Scalars> {
    let mut lines = text.lines().zip(1_u64..).map(|(content, number)| {
        line(content).with_context(|| format!("line {number} is no record of scalars"))
    });
    let first = lines.next().context("it is empty: a run writes a line after a step")??;
    let Line { total_names, mechanism_names, record } = first;
    let mut records = vec![record];
    for (next, number) in lines.zip(2_u64..) {
        let found = next?;
        ensure!(
            found.total_names == total_names && found.mechanism_names == mechanism_names,
            "line {number} has other totals or activations than line 1: they are {:?} and {:?}, \
             not {total_names:?} and {mechanism_names:?}",
            found.total_names,
            found.mechanism_names
        );
        let before = records.last().expect("the first record is there");
        ensure!(
            found.record.step > before.step && found.record.time >= before.time,
            "line {number} is not after the line before it: step {} at {:?} follows step {} at \
             {:?}, and a run's records are in order",
            found.record.step,
            found.record.time,
            before.step,
            before.time
        );
        records.push(found.record);
    }
    assert_eq!(records.len(), text.lines().count(), "a record for each line");
    Ok(Scalars { total_names, mechanism_names, records: records.into() })
}

/// The record that `content`, one line, holds.
fn line(content: &str) -> Result<Line> {
    let document = json::parse(content).map_err(|error| anyhow!(error.message))?;
    ensure!(document.as_object().is_some(), "it is {}, not an object", document.kind());
    let Entries { names: total_names, values: totals } = entries(&document, "totals", finite)?;
    let Entries { names: mechanism_names, values: activations } =
        entries(&document, "activations", whole)?;
    ensure!(!totals.is_empty(), "`totals` is empty: a system conserves at least one variable");
    let number = |key: &str| {
        let value = document.get(key).with_context(|| format!("it has no `{key}`"))?;
        finite(value).with_context(|| format!("`{key}`"))
    };
    let step = whole(document.get("step").context("it has no `step`")?).context("`step`")?;
    let record = Record {
        step,
        time: number("time")?,
        time_step: number("time_step")?,
        totals,
        activations,
    };
    assert_eq!(record.totals.len(), total_names.len(), "a name for each total");
    assert_eq!(record.activations.len(), mechanism_names.len(), "a name for each count");
    Ok(Line { total_names, mechanism_names, record })
}

/// The names and the values, each read by `convert`, of the object that `document` holds under
/// `key`.
fn entries<Number, Convert>(
    document: &Value,
    key: &str,
    convert: Convert,
) -> Result<Entries<Number>>
where
    Convert: Fn(&Value) -> Result<Number>,
{
    let held = document.get(key).with_context(|| format!("it has no `{key}`"))?;
    let members =
        held.as_object().with_context(|| format!("`{key}` is {}, not an object", held.kind()))?;
    let mut names: Vec<Box<str>> = Vec::new();
    let mut values = Vec::new();
    for (name, value) in members {
        let printable = !name.is_empty() && !name.contains(char::is_control);
        ensure!(printable, "`{key}` holds the name {name:?}, which cannot be shown");
        names.push(name.as_str().into());
        values.push(convert(value).with_context(|| format!("`{name}` of `{key}`"))?);
    }
    assert_eq!(names.len(), values.len(), "a name for each value");
    Ok(Entries { names: names.into(), values: values.into() })
}

/// `value` as a finite `f64`.
fn finite(value: &Value) -> Result<f64> {
    let Value::Number(digits) = value else {
        bail!("is {}, not a number", value.kind());
    };
    let number: f64 = digits.parse().with_context(|| format!("is {digits}, not a number"))?;
    ensure!(number.is_finite(), "is {digits}, which is too large for an f64");
    Ok(number)
}

/// `value` as a `u64`.
fn whole(value: &Value) -> Result<u64> {
    let Value::Number(digits) = value else {
        bail!("is {}, not a number", value.kind());
    };
    digits.parse().with_context(|| format!("is {digits}, not a whole number that fits in 64 bits"))
}

impl Quantity {
    /// Every quantity.
    pub const ALL: [Self; 3] = [Self::Drift, Self::TimeStep, Self::Activations];

    /// The quantity's name, as a script and the viewer's JSON write it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Drift => "drift",
            Self::TimeStep => "time_step",
            Self::Activations => "activations",
        }
    }

    /// The quantity called `name`.
    ///
    /// # Errors
    ///
    /// No quantity has that name; the message lists those there are.
    pub fn from_name(name: &str) -> Result<Self> {
        let known = Self::ALL.map(Self::name).join(", ");
        let found = Self::ALL.into_iter().find(|quantity| quantity.name() == name);
        found.with_context(|| format!("unknown quantity {name:?}; the quantities are: {known}"))
    }
}

impl Against {
    /// Both.
    pub const ALL: [Self; 2] = [Self::Step, Self::Time];

    /// Its name, as a script and the viewer's JSON write it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Step => "step",
            Self::Time => "time",
        }
    }

    /// The one called `name`.
    ///
    /// # Errors
    ///
    /// Neither has that name; the message lists both.
    pub fn from_name(name: &str) -> Result<Self> {
        let known = Self::ALL.map(Self::name).join(", ");
        let found = Self::ALL.into_iter().find(|against| against.name() == name);
        found.with_context(|| format!("cannot plot against {name:?}, only against: {known}"))
    }
}

impl Scalars {
    /// The step or the time of each record.
    #[must_use]
    pub fn abscissae(&self, against: Against) -> Box<[f64]> {
        assert!(!self.records.is_empty(), "scalars hold a record");
        let of_record = |record: &Record| match against {
            Against::Step => nearest(record.step),
            Against::Time => record.time,
        };
        self.records.iter().map(of_record).collect()
    }

    /// The numbers of `quantity`: a column for each total or each mechanism, or the one of the
    /// time step.
    ///
    /// The drift of a total is its difference from its value in the file's first record over that
    /// value's magnitude, so it is positive where the total grew. A total that starts at zero
    /// has no such ratio: its column is the difference itself, and its name ends in `
    /// (absolute)`.
    ///
    /// # Errors
    ///
    /// A drift too large for an `f64`, or the activations of a run without mechanisms.
    pub fn columns(&self, quantity: Quantity) -> Result<Box<[Column]>> {
        let columns: Box<[Column]> = match quantity {
            Quantity::Drift => (0..)
                .zip(&self.total_names)
                .map(|(place, name)| self.drift(place, name))
                .collect::<Result<_>>()?,
            Quantity::TimeStep => {
                let values = self.records.iter().map(|record| record.time_step).collect();
                Box::new([Column { name: "time step".to_owned(), values }])
            }
            Quantity::Activations => (0..)
                .zip(&self.mechanism_names)
                .map(|(place, name)| self.counts(place, name))
                .collect(),
        };
        ensure!(!columns.is_empty(), "the run counts no activations: its system has no mechanism");
        // #[gamma::skip(iter.all_to_any, reason = "each column is made from all the records")]
        let whole = columns.iter().all(|column| column.values.len() == self.records.len());
        assert!(whole, "a column has a number for each record");
        Ok(columns)
    }

    /// The drift of the total at `place`, called `name`.
    fn drift(&self, place: usize, name: &str) -> Result<Column> {
        let total = |record: &Record| *record.totals.get(place).expect("a record has every total");
        let first = total(self.records.first().expect("scalars hold a record"));
        assert!(first.is_finite(), "a total that was read is finite");
        let relative = first != 0.0;
        let scale = if relative { first.abs() } else { 1.0 };
        let differences = self.records.iter().map(|record| (total(record) - first) / scale);
        let values: Box<[f64]> = differences.collect();
        ensure!(
            values.iter().all(|drift| drift.is_finite()),
            "the drift of `{name}` from its first value {first:e} is too large for an f64"
        );
        let label = if relative { name.to_owned() } else { format!("{name} (absolute)") };
        Ok(Column { name: label, values })
    }

    /// The activation counts of the mechanism at `place`, called `name`.
    fn counts(&self, place: usize, name: &str) -> Column {
        assert!(!name.is_empty(), "a mechanism has a name");
        let count = |record: &Record| {
            nearest(*record.activations.get(place).expect("a record has every count"))
        };
        Column { name: name.to_owned(), values: self.records.iter().map(count).collect() }
    }
}

/// The line through `samples`, whose abscissae do not decrease, in at most `4 * (columns + 1)`
/// points.
///
/// No more samples than that are all kept. Of more, the range of the abscissae is divided into
/// `columns` equal columns, its upper end counting as one more, and each column keeps its first and
/// its last sample and those of the lowest and the highest ordinate, in their order. So in each
/// column the line reaches the heights that the full one's samples there do, and a spike of one
/// sample still shows. From one column to the next, also across a gap, it is the full line itself.
#[must_use]
pub fn envelope(samples: &[Sample], columns: u32) -> Box<[Sample]> {
    assert!(columns > 0, "an envelope has a column");
    let ordered = samples.is_sorted_by(|one, next| one.abscissa <= next.abscissa);
    assert!(ordered, "a run's records are in order");
    let limit = 4 * (u64::from(columns) + 1);
    let count = |held: &[Sample]| u64::try_from(held.len()).expect("a length fits in 64 bits");
    if count(samples) <= limit {
        return samples.into();
    }
    let (first, last) = (samples.first(), samples.last());
    let low = first.expect("more samples than the limit").abscissa;
    let span = last.expect("more samples than the limit").abscissa - low;
    let column = |sample: &Sample| {
        // #[gamma::skip(cond.always_true, relational.gt_to_ge, reason = "0 / 0 is one column too")]
        if span > 0.0 {
            ((sample.abscissa - low) / span * f64::from(columns)).floor()
        } else {
            // #[gamma::skip(literal.float_to_one, reason = "any one number is one column")]
            0.0
        }
    };
    let kept: Box<[Sample]> = samples
        .chunk_by(|one, next| column(one).total_cmp(&column(next)).is_eq())
        .flat_map(extremes)
        .collect();
    assert!(count(&kept) <= limit, "at most four samples a column");
    kept
}

/// The first and the last sample of `column`, which has at least one, and those with the lowest and
/// the highest ordinate, each once and in their order.
fn extremes(column: &[Sample]) -> impl Iterator<Item = Sample> {
    let by_ordinate =
        |one: &(u64, &Sample), other: &(u64, &Sample)| one.1.ordinate.total_cmp(&other.1.ordinate);
    let numbered = || (0_u64..).zip(column);
    let (last, _) = numbered().last().expect("a column has a sample");
    let (lowest, _) = numbered().min_by(by_ordinate).expect("a column has a sample");
    let (highest, _) = numbered().max_by(by_ordinate).expect("a column has a sample");
    // #[gamma::skip(collection.reverse_array, reason = "only asked what it contains")]
    let kept = [0, lowest, highest, last];
    numbered().filter(move |(place, _)| kept.contains(place)).map(|(_, sample)| *sample)
}

/// The `f64` nearest to `count`: `count` itself up to 2⁵³.
fn nearest(count: u64) -> f64 {
    /// 2³², the weight of a `u64`'s upper half.
    const UPPER_WEIGHT: f64 = 4_294_967_296.0;
    let half = |bits: u64| f64::from(u32::try_from(bits).expect("half of a u64 fits in u32"));
    // Both halves are exact, so only the sum rounds.
    let upper = half(count >> 32) * UPPER_WEIGHT;
    let number = upper + half(count & u64::from(u32::MAX));
    assert!(number >= upper, "the lower half only adds");
    assert!(number <= upper + UPPER_WEIGHT, "the lower half is below 2^32");
    number
}

#[cfg(test)]
mod tests {
    use std::{env, fs, process};

    use task_model::json::Value;

    use super::{
        Against, Column, Quantity, Record, Scalars, envelope, finite, nearest, parse, read,
    };
    use crate::scene::Sample;

    /// Three records as the solver's `StepWriter` writes them, with two totals and one mechanism.
    const TEXT: &str = concat!(
        r#"{"step":1,"time":2.5e-1,"time_step":2.5e-1,"totals":{"u":-2e0,"v":0e0},"#,
        r#""activations":{"floor":0}}"#,
        "\n",
        r#"{"step":2,"time":3.5e-1,"time_step":1e-1,"totals":{"u":-1e0,"v":5e-1},"#,
        r#""activations":{"floor":3}}"#,
        "\n",
        r#"{"step":4,"time":5e-1,"time_step":1.5e-1,"totals":{"u":-3e0,"v":-2.5e-1},"#,
        r#""activations":{"floor":18446744073709551615}}"#,
        "\n",
    );

    /// The scalars of [`TEXT`].
    fn scalars() -> Scalars {
        parse(TEXT).expect("the solver's own format")
    }

    /// Why `text` is refused.
    fn refusal(text: &str) -> String {
        format!("{:#}", parse(text).expect_err(text))
    }

    // Goal: every line of a file becomes a record, in order, with each number and name as
    // written, and the columns hold those numbers. A missing or an empty file is an error that
    // names it. Method: a file in the solver's own format, whose steps skip one, as a longer
    // interval's do, and whose last count is the largest.
    #[test]
    fn reads_every_record_of_a_diagnostics_file() {
        let directory = env::temp_dir().join(format!("viewer-scalars-{}", process::id()));
        fs::create_dir_all(&directory).expect("a directory for the test");
        let [full, empty] = ["diagnostics.jsonl", "empty.jsonl"].map(|name| directory.join(name));
        fs::write(&full, TEXT).expect("the file is written");
        fs::write(&empty, "").expect("the file is written");
        let found = read(&full);
        let refused = [read(&empty), read(&directory.join("missing.jsonl"))];
        fs::remove_dir_all(&directory).expect("the test's directory is removed");

        let held = found.expect("the file is read");
        assert_eq!(held.total_names, ["u", "v"].map(Box::from).into(), "the totals");
        assert_eq!(held.mechanism_names, ["floor"].map(Box::from).into(), "the mechanism");
        let record = |step, [time, time_step, first, second]: [f64; 4], count| Record {
            step,
            time,
            time_step,
            totals: Box::new([first, second]),
            activations: Box::new([count]),
        };
        let expected = [
            record(1, [0.25, 0.25, -2.0, 0.0], 0),
            record(2, [0.35, 0.1, -1.0, 0.5], 3),
            record(4, [0.5, 0.15, -3.0, -0.25], u64::MAX),
        ];
        assert_eq!(*held.records, expected, "every record, in order");

        assert_eq!(*held.abscissae(Against::Step), [1.0, 2.0, 4.0], "the steps");
        assert_eq!(*held.abscissae(Against::Time), [0.25, 0.35, 0.5], "the times");
        let steps = held.columns(Quantity::TimeStep).expect("a time step");
        let time_step = Column { name: "time step".into(), values: [0.25, 0.1, 0.15].into() };
        assert_eq!(*steps, [time_step], "the time steps");
        let counts = held.columns(Quantity::Activations).expect("one mechanism");
        // The f64 nearest to the largest count is 2^64.
        let values = [0.0, 3.0, 18_446_744_073_709_552_000.0].into();
        assert_eq!(*counts, [Column { name: "floor".into(), values }], "the mechanism's counts");
        for (error, name) in refused.into_iter().zip(["empty.jsonl", "missing.jsonl"]) {
            let message = format!("{:#}", error.expect_err(name));
            assert!(message.contains(name), "{name}: {message}");
        }
    }

    // Goal: keys that a later version adds, of any kind and at any place, change nothing.
    #[test]
    fn unknown_keys_are_ignored() {
        let more = TEXT
            .replace(r#"{"step""#, r#"{"wall":{"seconds":[1,null]},"step""#)
            .replace(r#","totals""#, r#","note":"a \"b\"","totals""#)
            .replace("}}\n", "},\"rank\":3}\n");
        for key in ["wall", "note", "rank"] {
            assert_eq!(more.matches(key).count(), 3, "every line has {key}");
        }
        assert_eq!(parse(&more).expect("unknown keys are no error"), scalars(), "the same");
    }

    // Goal: the drift is the difference from the first total over its magnitude, so that it has
    // the sign of the change also for a negative total; a total that starts at zero gives the
    // difference, and says so. Method: values whose ratios are exact, then a total whose drift
    // overflows, which is refused, and a run without mechanisms, which has no activations.
    #[test]
    fn the_drift_is_relative_to_the_first_total() {
        let columns = scalars().columns(Quantity::Drift).expect("finite drifts");
        let over_magnitude = Column { name: "u".into(), values: [0.0, 0.5, -0.5].into() };
        let difference = Column { name: "v (absolute)".into(), values: [0.0, 0.5, -0.25].into() };
        assert_eq!(*columns, [over_magnitude, difference], "a column for each total");

        let huge = TEXT.replace("-2e0", "-1e-300").replace("-3e0", "1e300");
        let error = parse(&huge).expect("finite totals").columns(Quantity::Drift);
        let message = error.expect_err("1e600 is no f64").to_string();
        assert!(message.contains("the drift of `u`"), "{message}");
        let mut plain = scalars();
        plain.mechanism_names = Box::new([]);
        assert!(plain.columns(Quantity::Activations).is_err(), "no mechanism");
    }

    // Goal: a line that is no record is an error with its own number, not the parser's, which
    // sees one line, and with the key that is wrong. Method: spoil the second of three lines in
    // each way, and cut the last one short, as a run that was killed leaves it.
    #[test]
    fn a_malformed_line_names_its_number() {
        for (right, wrong, reason) in [
            (r#"{"step":2,"#, "", "unexpected text"),
            (r#"{"step":2"#, r#"{"steps":2"#, "it has no `step`"),
            (r#""step":2"#, r#""step":2.5"#, "`step`: is 2.5"),
            (r#""step":2"#, r#""step":-2"#, "`step`: is -2"),
            (r#""time":3.5e-1"#, r#""time":"now""#, "`time`: is a string"),
            (r#""time":3.5e-1"#, r#""time":null"#, "`time`: is null"),
            (r#""time_step":1e-1"#, r#""time_step":1e999"#, "`time_step`: is 1e999"),
            (r#"{"u":-1e0,"v":5e-1}"#, "{}", "`totals` is empty"),
            (r#"{"u":-1e0,"v":5e-1}"#, "[1]", "`totals` is an array"),
            (r#""v":5e-1"#, r#""v":true"#, "`v` of `totals`: is a boolean"),
            (r#""v":5e-1"#, r#""w":5e-1"#, "other totals"),
            (r#""v":5e-1"#, r#""":5e-1"#, "cannot be shown"),
            (r#"{"floor":3}"#, r#"{"floor":3e0}"#, "`floor` of `activations`: is 3e0"),
            (r#"{"floor":3}"#, "{}", "other totals or activations"),
            (r#""step":2"#, r#""step":1"#, "is not after the line before it"),
            (r#""time":3.5e-1"#, r#""time":2e-1"#, "is not after the line before it"),
        ] {
            assert_eq!(TEXT.matches(right).count(), 1, "{right} is on the second line");
            let message = refusal(&TEXT.replace(right, wrong));
            assert!(message.starts_with("line 2 "), "{wrong}: {message}");
            assert!(message.contains(reason), "{wrong}: {message}");
        }
        let cut = TEXT.strip_suffix("615}}\n").expect("the last count's end");
        assert!(refusal(cut).starts_with("line 3 "), "{}", refusal(cut));
        assert!(refusal("[]\n").starts_with("line 1 "), "{}", refusal("[]\n"));
        assert!(refusal(&TEXT.replacen('\n', "\n\n", 1)).starts_with("line 2 "), "a blank line");
    }

    // Goal: a text without a line, a line that lacks a key and a name with a control character are
    // errors that say so. Method: rename each key of the second of three lines in turn, but the
    // step's, and put a line break in a total's name.
    #[test]
    fn what_a_file_lacks_is_named() {
        assert_eq!(refusal(""), "it is empty: a run writes a line after a step", "no line");
        for (right, wrong, reason) in [
            (r#""time":3.5e-1"#, r#""when":3.5e-1"#, "it has no `time`"),
            (r#""time_step":1e-1"#, r#""dt":1e-1"#, "it has no `time_step`"),
            (r#""totals":{"u":-1e0"#, r#""sums":{"u":-1e0"#, "it has no `totals`"),
            (r#""activations":{"floor":3}"#, r#""counts":{"floor":3}"#, "it has no `activations`"),
            (r#""v":5e-1"#, r#""v\n":5e-1"#, r#"the name "v\n", which cannot be shown"#),
        ] {
            assert_eq!(TEXT.matches(right).count(), 1, "{right} is on the second line");
            let message = refusal(&TEXT.replace(right, wrong));
            assert!(message.starts_with("line 2 "), "{wrong}: {message}");
            assert!(message.contains(reason), "{wrong}: {message}");
        }
    }

    // Goal: a number whose digits are no number is an error that shows them, not a panic. Method:
    // the value itself, because the JSON parser makes none such.
    #[test]
    fn digits_that_are_no_number_are_an_error() {
        let refused = finite(&Value::Number("one".to_owned()));
        let message = format!("{:#}", refused.expect_err("one is not written in digits"));
        assert!(message.starts_with("is one, not a number"), "{message}");
    }

    // Goal: each mechanism's column holds its own counts. Method: two mechanisms whose counts
    // differ in every record.
    #[test]
    fn every_mechanism_has_its_own_counts() {
        let text = TEXT
            .replace(r#"{"floor":0}"#, r#"{"floor":0,"limiter":5}"#)
            .replace(r#"{"floor":3}"#, r#"{"floor":3,"limiter":6}"#)
            .replace(r#"{"floor":18446744073709551615}"#, r#"{"floor":4,"limiter":7}"#);
        let columns = parse(&text).expect("two mechanisms").columns(Quantity::Activations);
        let column =
            |name: &str, values: [f64; 3]| Column { name: name.into(), values: values.into() };
        let expected = [column("floor", [0.0, 3.0, 4.0]), column("limiter", [5.0, 6.0, 7.0])];
        assert_eq!(*columns.expect("counts"), expected, "a column for each mechanism");
    }

    // Goal: one sample more than the bound is thinned, and the columns divide the samples' own
    // range, wherever it starts and however short it is. Method: 2 columns, so at most 12 points,
    // for 13 samples of one ordinate, 1/16 apart from 49/16 on. By hand, the range of 12/16 is
    // divided after 6/16: samples 0 to 5 are one column, 6 to 11 the next, and 12 is the upper
    // end. Of equal ordinates a column keeps its first and its last.
    #[test]
    fn the_columns_divide_the_range_of_the_samples() {
        let abscissa = |place: u32| f64::from(49 + place) / 16.0;
        let samples: Vec<Sample> =
            (0..13).map(|place| Sample { abscissa: abscissa(place), ordinate: 1.0 }).collect();
        let thinned = envelope(&samples, 2);
        let kept: Vec<f64> = thinned.iter().map(|sample| sample.abscissa).collect();
        assert_eq!(kept, [0, 5, 6, 11, 12].map(abscissa), "the ends of each column");
    }

    // Goal: a long line is thinned to a bounded number of points that keep every column's extremes
    // and ends, in order, so that a spike of one sample still shows; a line within the bound stays
    // whole. Method: 10 columns, so at most 44 points, for 44 samples and for 1000 that alternate
    // between 1 and 2, with one spike each way; then 1000 at one abscissa, which are one column.
    #[test]
    fn a_long_line_keeps_the_extremes_of_every_column() {
        let line = |count: u32| -> Vec<Sample> {
            let ordinate = |place: u32| match place {
                333 => 50.0,
                777 => -50.0,
                _ => f64::from((place & 1) + 1),
            };
            let sample = |place| Sample { abscissa: f64::from(place), ordinate: ordinate(place) };
            (0..count).map(sample).collect()
        };
        let pairs = |samples: &[Sample]| -> Vec<(f64, f64)> {
            samples.iter().map(|sample| (sample.abscissa, sample.ordinate)).collect()
        };
        assert_eq!(pairs(&envelope(&line(44), 10)), pairs(&line(44)), "within the bound");
        let kept = pairs(&envelope(&line(1000), 10));
        // The lowest is the first sample and the highest the last in seven of the ten columns. The
        // two with a spike keep three, as does the tenth, which ends in a low sample. The last
        // sample is a column of its own.
        assert_eq!(kept.len(), 24, "7 x 2 + 3 x 3 + 1: {kept:?}");
        assert!(kept.is_sorted_by(|one, next| one.0 < next.0), "in order: {kept:?}");
        for spike in [(333.0, 50.0), (777.0, -50.0), (999.0, 2.0)] {
            assert!(kept.contains(&spike), "{spike:?} is kept: {kept:?}");
        }
        let mut still = line(1000);
        for sample in &mut still {
            sample.abscissa = 3.0;
        }
        let expected = [(3.0, 1.0), (3.0, 50.0), (3.0, -50.0), (3.0, 2.0)];
        assert_eq!(pairs(&envelope(&still, 10)), expected, "one column");
    }

    // Goal: thinning gives a gap wider than a column no slope that the samples do not have. Method:
    // 100 samples at 0 but for a spike of 10, all in the first of 10 columns, then two far beyond
    // it: the line leaves the first column from its last sample, at 0, not from the spike.
    #[test]
    fn a_gap_after_a_spike_stays_flat() {
        let sample = |abscissa, ordinate| Sample { abscissa, ordinate };
        let mut samples: Vec<Sample> = (0..100_u32)
            .map(|place| sample(f64::from(place) / 1000.0, if place == 1 { 10.0 } else { 0.0 }))
            .collect();
        samples.extend([sample(5.0, 0.0), sample(10.0, 0.0)]);
        let thinned = envelope(&samples, 10);
        let kept: Vec<_> = thinned.iter().map(|held| (held.abscissa, held.ordinate)).collect();
        let expected = [(0.0, 0.0), (0.001, 10.0), (0.099, 0.0), (5.0, 0.0), (10.0, 0.0)];
        assert_eq!(kept, expected, "the spike falls back before the gap");
    }

    // Goal: a count becomes the nearest f64, also where its halves carry into each other.
    // Method: against the correctly rounded reading of its digits.
    #[test]
    fn a_count_becomes_the_nearest_float() {
        let limit = 1_u64 << 53;
        for count in [0, 1, 1 << 32, limit - 1, limit + 1, limit + 3, u64::MAX - 1024, u64::MAX] {
            let expected: f64 = count.to_string().parse().expect("digits");
            assert_eq!(nearest(count).to_bits(), expected.to_bits(), "{count}");
        }
    }

    // Goal: each choice is found by its name, and another name is refused with those there are.
    #[test]
    fn choices_are_found_by_their_names() {
        for quantity in Quantity::ALL {
            assert_eq!(Quantity::from_name(quantity.name()).expect("known"), quantity);
        }
        for against in Against::ALL {
            assert_eq!(Against::from_name(against.name()).expect("known"), against);
        }
        let quantity = Quantity::from_name("mass").expect_err("no such quantity").to_string();
        assert!(quantity.ends_with("drift, time_step, activations"), "{quantity}");
        let against = Against::from_name("x").expect_err("no such axis").to_string();
        assert!(against.ends_with("step, time"), "{against}");
    }
}
