//! Rust SDK of the pDigger yard unit: ask it what is in the yard now, and what was there before.
//!
//! **Simple mode**: a [`Yard`] for a unit, a [`Replay`] for a recording, the same calls for both. Results describe
//! themselves.
//!
//! ```no_run
//! # async fn example() -> pdigger_outdoors_sdk::Result<()> {
//! use pdigger_outdoors_sdk::{VisitsQuery, Yard};
//!
//! let yard = Yard::new(())?;
//! println!("{}", yard.now("weighbridge").await?.describe());
//! println!("{}", yard.visits(VisitsQuery::new().last("2h")).await?.describe());
//! # Ok(())
//! # }
//! ```
//!
//! Without async the same calls are in [`blocking`].
//!
//! **Advanced mode**: [`OutdoorsClient`] with one method for every operation of the API ([`Api`]), live messages that resume
//! where they were, frames and raw packets ([`Streams`]), exports, and a recorder.
//!
//! **Tests without a unit**: the module `testing` (feature `testing`) has a fake unit that runs inside your process.
//!
//! What goes on without end (follow, watch, live) is an [`AsyncStream`], a [`futures::Stream`]. It stops, and its connection
//! closes, when it is dropped. Every call that fails gives an [`OutdoorsError`]; decide on its [`code`](OutdoorsError::code).

pub mod api;
#[cfg(feature = "blocking")]
pub mod blocking;
mod calls;
mod client;
mod core;
mod defaults;
mod error;
mod history;
mod json;
mod live;
mod messages;
pub mod models;
mod queries;
mod recording;
mod replay;
mod report;
mod save;
mod settings;
mod sse;
mod stream;
mod streams;
#[cfg(feature = "testing")]
pub mod testing;
pub mod text;
pub mod times;
pub mod transport;
mod yard;

pub use api::Api;
pub use calls::{Metrics, Picture};
pub use client::{OutdoorsClient, What};
pub use error::{ErrorCode, OutdoorsError, Result};
pub use messages::{
    AlignmentMessage, ByeMessage, EventMessage, GapMessage, HelloMessage, Message, NowMessage, OtherMessage,
    StreamMessage, VisitMessage,
};
pub use models::{
    Alignment, AlignmentBrief, AlignmentPair, AlignmentStream, CameraView, Cargo, Clock, Colors, CountBucket, Counts,
    Disagreement, Doubt, Event, Frame, FrameObject, Gate, GateCrossing, Health, Load, Metric, ModelInfo, Now, Page,
    Path, Person, Place, PlaceCamera, Point, Root, Sighting, Stop, Stream, TrailerLoad, Visit, YardObject, Zone,
    ZoneStay,
};
pub use queries::{
    CountsQuery, EventPages, EventsQuery, ExportQuery, FollowQuery, FrameHistory, FramesQuery, Kinds, LiveQuery,
    NowQuery, PacketsQuery, PictureQuery, RecordQuery, SaveQuery, VisitPages, VisitsQuery, WaitQuery, WatchQuery,
};
pub use recording::{Recording, RecordingHeader, read_recording, read_recording_async};
pub use replay::{Replay, Replayed};
pub use report::{Described, Results, Summary, VisitReport, Visits, summarize};
pub use save::Saved;
pub use serde_json;
pub use settings::ClientOptions;
pub use stream::AsyncStream;
pub use streams::Streams;
pub use text::Names;
pub use times::{DateTime, When};
pub use yard::Yard;

/// The version of this SDK.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The fixtures of the repository, for the tests of the modules.
#[cfg(test)]
mod fixtures {
    use serde_json::Value;

    /// A file.
    pub(crate) fn read(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/../../fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    /// A JSON file.
    pub(crate) fn load(name: &str) -> Value {
        serde_json::from_slice(&read(name)).unwrap()
    }

    /// The same with every number as a floating-point one, so that equal means equal in value.
    pub(crate) fn by_value(value: &Value) -> Value {
        match value {
            Value::Number(number) => number.as_f64().into(),
            Value::Array(items) => items.iter().map(by_value).collect(),
            Value::Object(fields) => fields.iter().map(|(key, value)| (key.clone(), by_value(value))).collect(),
            other => other.clone(),
        }
    }
}
