//! `axol lsp`: a language server that shows, while the user types, the errors
//! `axol check` would show, what each name is, and what can be written next.
//!
//! The errors come from the compiler (`analyze`). What the names are does not:
//! a file being edited rarely compiles, so that comes from its tokens (`index`
//! for one file, `resolve` between them; `features`, `complete` and `arguments`
//! for the answers). `infer` says what a variable without a type hint has. `references` finds every use of a name in the project, which
//! `rename` changes. `warnings` finds what compiles but is surely wrong, and `fixes`
//! what can be done about each problem. `lenses` are the buttons that run things, and
//! `moves` keeps the imports right when a file gets another name. The std is native,
//! so it is described in files of its own (`std_files`). So is a library in a `.axol`,
//! which has no code: `contour` makes the text when it is built, and `library_files`
//! puts it where the editor can open it.

pub mod analyze;
pub mod arguments;
pub mod complete;
pub mod contour;
pub mod features;
pub mod fixes;
pub mod index;
pub mod infer;
pub mod json;
pub mod lenses;
pub mod library_files;
pub mod moves;
pub mod position;
pub mod references;
pub mod rename;
pub mod resolve;
pub mod server;
pub mod std_files;
pub mod transport;
pub mod uri;
pub mod warnings;

pub use server::serve;
