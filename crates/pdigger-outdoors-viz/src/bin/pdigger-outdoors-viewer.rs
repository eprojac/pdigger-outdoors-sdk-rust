//! `pdigger-outdoors-viewer [yard.ndjson.gz | recording URL | unit URL] [--place P] [--camera S] [--at T] [--visit V]
//! [--blocks N]`: plays a recording, or an hour of a unit's history, or follows a live place (without an input: the unit at
//! `PDIGGER_OUTDOORS_URL`, else at `http://outdoors-orin.local:8130`), in a window.
//!
//! Excluded from coverage with `native.rs` (it only opens the window): reading the arguments is [`ViewerOptions::parse`],
//! opening them [`ViewerApp::open`] and the views [`ViewerApp`], all tested headless.

use std::process::ExitCode;

use pdigger_outdoors_viz::{USAGE, ViewerApp, ViewerOptions};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    let opened = ViewerOptions::parse(&args).and_then(|options| ViewerApp::open(&options).map_err(|e| e.to_string()));
    let app = match opened {
        Ok(app) => app,
        Err(error) => {
            eprintln!("pdigger-outdoors-viewer: {error}\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    match pdigger_outdoors_viz::native::run(&format!("pDigger Outdoors viewer: {}", app.title()), app) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("pdigger-outdoors-viewer: {error}");
            ExitCode::FAILURE
        }
    }
}
