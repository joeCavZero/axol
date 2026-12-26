// `cli/cli.rs`-style module layout.
#![allow(clippy::module_inception)]
// `FireError` is the Fire crate's error type, returned by every Fire API.
#![allow(clippy::result_large_err)]
// Errors are handled with explicit `match` instead of `?` / `.ok()`.
#![allow(clippy::question_mark, clippy::manual_ok_err)]

pub mod bundle;
pub mod check;
pub mod cli;
pub mod debug;
pub mod execute;
pub mod libraries;
pub mod lsp;
pub mod project;
pub mod standard;
pub mod testing;
