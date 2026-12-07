//! Renders the viewer dashboard, perspective and north-up 3-D layouts, and the standalone perspective scene.
//!
//! Without an input, of the fixture recording `yard-synthetic` at 06:57:00, when a semi-trailer stands on the scale (visit
//! `weighbridge-V000027`) and a person walks by: the pictures of `docs/img`.
//!
//!     cargo run -p pdigger-outdoors-viz --example screenshots -- docs/img
//!
//! With a unit (or another recording) and the viewer's options, of that; a unit's camera pictures are drawn in blocks of
//! 24 pixels unless `--blocks` says otherwise, so that no plate, name or face can be read. `--size 1600x900` sets the
//! size of the pictures, `--area x0,y0,x1,y1` the part of the place shown from above and in 3-D (in metres).
//!
//!     cargo run -p pdigger-outdoors-viz --example screenshots -- out http://outdoors-orin.local:8130 --place weighbridge \
//!         --at -15m --size 1600x900 --area -40,-20,40,20
use std::path::PathBuf;
use std::time::Duration;

use egui::vec2;
use pdigger_outdoors_viz::craft::{Accent, Brightness, theme};
use pdigger_outdoors_viz::raster::render;
use pdigger_outdoors_viz::{CameraPreset, Orbit, SceneView, ViewerApp, ViewerInput, ViewerOptions};

const RECORDING: &str = "fixtures/recordings/yard-synthetic.ndjson";

fn context() -> egui::Context {
    let ctx = egui::Context::default();
    theme::apply(&ctx, Brightness::MediumDark, Accent::Copper);
    ctx
}

/// The value of an option of this example, taken out of the arguments.
fn take(args: &mut Vec<String>, name: &str) -> Option<String> {
    let at = args.iter().position(|a| a == name)?;
    args.remove(at);
    (at < args.len()).then(|| args.remove(at))
}

fn numbers(text: &str, split: char) -> Vec<f64> {
    text.split(split).filter_map(|n| n.trim().parse().ok()).collect()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let out = PathBuf::from(if args.is_empty() { "docs/img".to_owned() } else { args.remove(0) });
    let size = take(&mut args, "--size").map(|s| numbers(&s, 'x')).filter(|s| s.len() == 2);
    let size = size.map_or(vec2(1280.0, 720.0), |s| vec2(s[0] as f32, s[1] as f32));
    let blocks_given = args.iter().any(|a| a == "--blocks");
    let mut options = ViewerOptions::parse(&args)?;
    let name = match &options.input {
        None => {
            options.input = Some(ViewerInput::File(RECORDING.into()));
            options.at.get_or_insert_with(|| "2026-12-03T06:57:00Z".to_owned());
            options.visit.get_or_insert_with(|| "weighbridge-V000027".to_owned());
            "yard-synthetic".to_owned()
        }
        Some(ViewerInput::Unit(_)) => {
            options.blocks = if blocks_given { options.blocks } else { 24 };
            options.place.clone().unwrap_or_else(|| "unit".to_owned())
        }
        Some(_) => options.place.clone().unwrap_or_else(|| "recording".to_owned()),
    };
    let name = name.replace(|c: char| !c.is_ascii_alphanumeric() && !"._-".contains(c), "_");
    std::fs::create_dir_all(&out)?;
    // each picture is a window of its own, with its own textures: the viewer is opened for each
    let open = || -> pdigger_outdoors_sdk::Result<ViewerApp> {
        let mut app = ViewerApp::open(&options)?;
        // a unit answers from a thread of its own: wait for the moment shown, and the way and the report of the visit
        if !app.wait(Duration::from_secs(60)) {
            return Err(pdigger_outdoors_sdk::OutdoorsError::new(
                pdigger_outdoors_sdk::ErrorCode::Timeout,
                "the viewer did not finish loading",
            ));
        }
        Ok(app)
    };
    let write = |what: &str, shot: Vec<u8>| -> std::io::Result<()> {
        let file = out.join(format!("{what}-{name}.png"));
        std::fs::write(&file, shot)?;
        println!("{}", file.display());
        Ok(())
    };
    let mut app = open()?;
    write("viewer", render(&context(), size, 1.0, 3, |ui| app.ui(ui)).to_png())?;
    let mut three = open()?;
    three.set_three_d(true);
    write("viewer-3d", render(&context(), size, 1.0, 3, |ui| three.ui(ui)).to_png())?;
    let mut top = open()?;
    top.set_three_d(true);
    top.set_preset(CameraPreset::Top);
    write("viewer-top", render(&context(), size, 1.0, 3, |ui| top.ui(ui)).to_png())?;
    let (chosen, trails) = (app.chosen(), app.displayed_trails());
    let now = app.moment().and_then(|m| m.now.as_ref());
    // the scene alone, a little nearer than the viewer's
    let mut orbit = options.area.as_ref().map_or_else(|| Orbit::framing(app.place(), now), Orbit::of_area);
    orbit.distance *= 0.8;
    let scene = |ui: &mut egui::Ui| {
        SceneView::new(app.place(), now, &mut orbit).streams(app.streams()).chosen(&chosen).trails(&trails).show(ui);
    };
    write("scene", render(&context(), size, 1.0, 2, scene).to_png())?;
    Ok(())
}
