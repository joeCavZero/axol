//! `axol lsp`: a language server that shows, while the user types, the errors
//! `axol check` would show, what each name is, and what can be written next.
//!
//! The errors come from the compiler (`analyze`). What the names are does not:
//! a file being edited rarely compiles, so that comes from its tokens (`index`
//! for one file, `resolve` between them; `features`, `complete` and `arguments`
//! for the answers). The std
//! is native, so it is described in files of its own (`std_files`).

pub mod analyze;
pub mod arguments;
pub mod complete;
pub mod features;
pub mod index;
pub mod json;
pub mod position;
pub mod resolve;
pub mod server;
pub mod std_files;
pub mod transport;
pub mod uri;

pub use server::serve;
