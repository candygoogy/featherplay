//! Every integration test of `lyrics` in one test program, one module per
//! former test file, so the crate links one test executable instead of 2.
//! Run them with `cargo nextest run` (one process per test); see `.config/nextest.toml`.
#![allow(
    clippy::print_stderr,
    clippy::print_stdout,
    reason = "tests report skips and measurements"
)]

mod bad_answers;
mod live;
mod lrclib;
mod tap;
mod word_timed;
