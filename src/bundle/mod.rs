//! `.axol` files: a program or library compiled by `axol build`, in one file,
//! with the libraries it uses and the files of both. `axol run game.axol` runs
//! a program without the source code, and `{ path = "libs/vec2.axol" }` in
//! `[dependencies]` is a library without it.
//!
//! - `build`: makes one from a project.
//! - `code`: a compiled file of Fire code as bytes, and back.
//! - `index`: the header and the index of the file.
//! - `bundle`: an open `.axol`, where a run finds its modules.
//! - `extract`: the temporary folder of `package:path`.

pub mod build;
pub mod bundle;
pub mod bytes;
pub mod code;
pub mod extract;
pub mod files;
pub mod index;

pub use build::*;
pub use bundle::*;
pub use index::{AXOL_EXTENSION, AxolBundleKind, FORMAT};
