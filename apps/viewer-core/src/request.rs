//! Requests and their answers, the core's API in plain values (ADR-20261217-0004, points 2 and
//! 7).
//!
//! A request names a run, an output, a time, a variable and a view with the samples it needs;
//! the answer is a typed array with its coordinates, the precision it came from, and a JSON form
//! with a hash of its data.
//!
//! It holds only this doc until the task of the plan `viewer` that builds it.
