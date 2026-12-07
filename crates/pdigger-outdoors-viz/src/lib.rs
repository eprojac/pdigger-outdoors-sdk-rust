//! egui views for the pDigger Outdoors SDK, in the Craft look of storytold's TextureCraft (vendored in [`craft`]). They
//! draw what the SDK gives: the answers of a [`Yard`](pdigger_outdoors_sdk::Yard) or a
//! [`Replay`](pdigger_outdoors_sdk::Replay) (`now()` and `at()` with every object's position in metres, its heading and
//! size; visits; events), and the frames, ways and pictures of an [`OutdoorsClient`](pdigger_outdoors_sdk::OutdoorsClient).
//!
//! - [`CameraView`]: a camera's picture with a box for everything the unit found in it: thin for all, bold for chosen
//!   visits, with a short label of the visit's facts.
//! - [`MapView`]: the place from above: zones as named polygons, each camera as a dot with its view in its own colour,
//!   vehicles in the unit's own shapes (rectangles pointing where they head; octagons when the heading is not known),
//!   never two on one spot ([`apart`]), people as dots, and the ways of chosen visits.
//! - [`SceneView`]: the place in 3-D through an [`Orbit`]: the ground, the zones, the cameras on their posts, vehicles
//!   and people as boxes, the ways; painted with egui's painter (no GPU).
//! - [`EventFeed`]: what happened, newest first: visits coming and leaving, and the other events.
//! - [`VisitCard`]: a visit's report as a card.
//! - [`ViewerApp`]: all of them in one window, playing a recording or an hour of a unit's history, or following a live
//!   place; the `pdigger-outdoors-viewer` binary opens it.
//! - [`picture`]: the unit's JPEG pictures as egui images, and in blocks that hide plates and faces.
//! - [`raster`]: headless rendering to RGBA and PNG (the tests and the pictures in `docs/img`).
//!
//! ```
//! use pdigger_outdoors_sdk::Replay;
//! use pdigger_outdoors_viz::{ViewerApp, ViewerOptions};
//!
//! # let recording = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/recordings/yard-synthetic.ndjson");
//! let options = ViewerOptions { at: Some("2026-12-03T06:57:00Z".into()), ..ViewerOptions::default() };
//! let mut app = ViewerApp::of_replay("yard", Replay::open(recording)?, &options)?;
//! assert_eq!(app.moment().unwrap().now.as_ref().unwrap().vehicles, 2);
//! let size = egui::vec2(1280.0, 720.0);
//! let shot = pdigger_outdoors_viz::raster::render(&egui::Context::default(), size, 1.0, 3, |ui| app.ui(ui));
//! assert!(shot.to_png().starts_with(b"\x89PNG"));
//! # Ok::<(), pdigger_outdoors_sdk::OutdoorsError>(())
//! ```

pub mod apart;
pub mod app;
pub mod camera;
pub mod cards;
pub mod craft;
pub mod feed;
pub mod look;
pub mod map;
pub mod picture;
pub mod raster;
pub mod scene;

pub mod native;

pub use apart::{APART_STEP_M, ApartRow, CROSS_M, OVERLAP, Placed, cross_depth, kept_apart, overlap_share, placed};
pub use app::{
    BoxSource, CameraPreset, Moment, SPEEDS, STEP_S, USAGE, ViewLayout, ViewerApp, ViewerInput, ViewerOptions,
    WINDOW_S, Way, live, live_until,
};
pub use camera::{CameraBox, CameraResponse, CameraView};
pub use cards::VisitCard;
pub use feed::{EventFeed, FeedLine};
pub use look::{Chosen, PALETTE, facts, object_facts, trailer_facts};
pub use map::{
    Layers, MapArea, MapResponse, MapTransform, MapView, OTHER_SIZE, TYPE_SIZES, Trail, VEHICLE_SIZE, footprint,
    size_of,
};
pub use scene::{Orbit, SceneView};
