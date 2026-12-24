//! `axol lsp`: a language server that shows, while the user types, the errors
//! `axol check` would show. It gives diagnostics and nothing else.

pub mod analyze;
pub mod json;
pub mod position;
pub mod server;
pub mod transport;
pub mod uri;

pub use server::serve;
