//! What a recording says, on one page: the hub compares the SDKs of the four languages with it (SDK-DESIGN.md, 9.6).
//! A test tool, not part of the package.
//!
//! ```text
//! cargo run --example parity -- describe <recording>
//! ```

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

#[allow(dead_code)] // the tests need the data files too
#[path = "../tests/all/goldens.rs"]
mod goldens;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [command, recording] = args.as_slice() else { return usage() };
    if command != "describe" {
        return usage();
    }
    let (said, status) = match goldens::page(Path::new(recording)) {
        Ok(page) => (page, ExitCode::SUCCESS),
        Err(error) => (format!("error {}\n", error.code), ExitCode::FAILURE),
    };
    match std::io::stdout().write_all(said.as_bytes()) {
        Ok(()) => status,
        Err(_) => ExitCode::FAILURE,
    }
}

fn usage() -> ExitCode {
    eprintln!("usage: parity describe <recording>");
    ExitCode::from(2)
}
