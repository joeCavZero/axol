//! Sets the stack of the program on Windows.

use std::env;

const WINDOWS_STACK: usize = 8 * 1024 * 1024;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");

    // Windows gives the main thread 1 MB, and the limits of recursion of Axol
    // need the 8 MB of the other systems.
    if env::var("CARGO_CFG_WINDOWS").is_ok() {
        let option = match env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            Ok("msvc") => format!("/STACK:{WINDOWS_STACK}"),
            _ => format!("-Wl,--stack,{WINDOWS_STACK}"),
        };

        println!("cargo::rustc-link-arg-bins={option}");
    }
}
