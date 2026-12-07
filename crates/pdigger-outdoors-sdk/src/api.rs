//! Every operation of the unit's API as one method (SDK-DESIGN.md, 3.3): typed results, `OutdoorsError` on failure.
//!
//! The methods are named like the operations of the API document and take the API's own parameters (`from` is `from_`).
//! Each sends one request. Their results know ids only: the client's own methods (`client.live`, `client.visits`, ...) also
//! know what zones and gates are called, go through all pages, and connect again when a stream ends.

use std::fmt;
use std::sync::Arc;

use serde_json::Value;

use crate::calls::{self, Fetch, Metrics, Open, Picture};
use crate::core::Core;
use crate::error::Result;
use crate::live::{EventStream, OneConnection, export_lines, read_frame, read_plain_event};
use crate::messages::Message;
use crate::models::{Alignment, Counts, Event, Frame, Health, Now, Page, Path, Place, Root, Stream, Visit};
use crate::queries::{Kinds, query};
use crate::sse::SseEvent;
use crate::stream::AsyncStream;
use crate::text::Names;
use crate::times::When;

query! {
    /// What [`Api::list_streams`] is asked.
    ListStreams {
        /// Only of this place.
        place: String,
        /// `camera` or `recording`.
        kind: String,
    }
}

query! {
    /// What [`Api::list_stream_frames`] is asked.
    ListStreamFrames {
        /// From this time on.
        from_: When,
        /// Up to this time.
        to: When,
        /// At most so many on this page.
        limit: usize,
        /// The page before says where this one begins.
        cursor: String,
        /// What a frame has: `clean`, `raw`.
        layers: Kinds,
        /// At least so many seconds between two frames.
        every: f64,
    }
}

query! {
    /// Which frame [`Api::get_frame`] gives: a number is enough, and `()` is the newest.
    GetFrame {
        /// The frame's number.
        g: i64,
        /// What a frame has: `clean`, `raw`.
        layers: Kinds,
    }
}

impl From<i64> for GetFrame {
    fn from(g: i64) -> Self {
        Self::new().g(g)
    }
}

query! {
    /// What [`Api::stream_frames`] is asked.
    StreamFrames {
        /// What a frame has: `clean`, `raw`.
        layers: Kinds,
        /// The unit ends the connection after so many seconds.
        max_s: u64,
    }
}

query! {
    /// Which picture [`Api::get_stream_picture`] gives: a time is enough, and `()` is the newest.
    GetStreamPicture {
        /// The one nearest to this time.
        at: When,
    }
}

impl From<&str> for GetStreamPicture {
    fn from(at: &str) -> Self {
        Self::new().at(at)
    }
}

query! {
    /// What [`Api::get_now`] is asked.
    GetNow {
        /// At this time, not now.
        at: When,
        /// `vehicle` or `person`.
        kind: String,
    }
}

query! {
    /// What [`Api::list_visits`] is asked.
    ListVisits {
        /// Only of this place.
        place: String,
        /// Only those this camera saw.
        stream: String,
        /// `vehicle` or `person`.
        kind: String,
        /// Only this type, such as `semi_trailer` (`none`: not known).
        type_: String,
        /// Only with this load: `loaded`, `empty`, `covered`, `hidden`, or `none` (not known).
        load: String,
        /// Only `open`, `closed` or `merged` ones; without it, all but the merged ones.
        state: String,
        /// Only those that were in this zone of the place.
        zone: String,
        /// Only complete ones, or only the others.
        complete: bool,
        /// Only those at least that many seconds long.
        min_s: f64,
        /// From this time on.
        from_: When,
        /// Up to this time.
        to: When,
        /// `asc` (oldest first, the default) or `desc`.
        order: String,
        /// At most so many on this page.
        limit: usize,
        /// The page before says where this one begins.
        cursor: String,
    }
}

query! {
    /// What [`Api::get_visit_path`] is asked.
    GetVisitPath {
        /// At least so many seconds between two points.
        step: f64,
    }
}

impl From<f64> for GetVisitPath {
    fn from(step: f64) -> Self {
        Self::new().step(step)
    }
}

query! {
    /// Which picture [`Api::get_visit_picture`] gives.
    GetVisitPicture {
        /// `best` (the default), `arrived` or `left`.
        when: String,
    }
}

impl From<&str> for GetVisitPicture {
    fn from(when: &str) -> Self {
        Self::new().when(when)
    }
}

query! {
    /// What [`Api::list_events`] is asked.
    ListEvents {
        /// Only of this place.
        place: String,
        /// Only of this camera.
        stream: String,
        /// Only of this visit.
        visit: String,
        /// Only this kind of event, such as `stopped`.
        kind: String,
        /// From this time on.
        from_: When,
        /// Up to this time.
        to: When,
        /// `asc` (oldest first, the default) or `desc`.
        order: String,
        /// At most so many on this page.
        limit: usize,
        /// The page before says where this one begins.
        cursor: String,
    }
}

query! {
    /// What [`Api::get_counts`] is asked.
    GetCounts {
        /// Only this place.
        place: String,
        /// `vehicle` or `person`.
        kind: String,
        /// Only those that were in this zone of the place.
        zone: String,
        /// Only those at least that many seconds long.
        min_s: f64,
        /// From this time on.
        from_: When,
        /// Up to this time.
        to: When,
        /// `hour` or `day`.
        bucket: String,
    }
}

query! {
    /// What [`Api::live`] is asked.
    Live {
        /// Only of this place.
        place: String,
        /// Only of this camera.
        stream: String,
        /// Only these kinds of messages.
        kinds: Kinds,
        /// The stored ones from this time on come first.
        since: When,
        /// The unit ends the connection after so many seconds.
        max_s: u64,
        /// The number of the last message you have: what is newer comes first.
        last_event_id: i64,
    }
}

query! {
    /// What [`Api::export_log`] is asked.
    ExportLog {
        /// Only of this place.
        place: String,
        /// From this time on.
        from_: When,
        /// Up to this time.
        to: When,
        /// Only these kinds of messages.
        kinds: Kinds,
    }
}

/// The 22 operations: `client.api`.
#[derive(Clone)]
pub struct Api {
    core: Arc<Core>,
}

impl fmt::Debug for Api {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Api({})", self.core.url)
    }
}

impl Api {
    pub(crate) fn new(core: &Arc<Core>) -> Self {
        Self { core: Arc::clone(core) }
    }

    async fn fetch<T: 'static>(&self, call: Fetch<T>) -> Result<T> {
        self.core.fetch(&call).await
    }

    /// What comes over one connection.
    fn connect<T: Send + 'static>(&self, call: Result<Open>, read: fn(&SseEvent) -> Option<T>) -> AsyncStream<T> {
        let core = Arc::clone(&self.core);
        AsyncStream::new(|out| async move {
            let mut reader = OneConnection { call: call?, read, out };
            EventStream::messages(Some(false), None).read(&core, &mut reader).await
        })
    }

    // ---- the unit ---------------------------------------------------------------------------------------------------
    /// What the unit is.
    pub async fn get_root(&self) -> Result<Root> {
        self.fetch(calls::get_root()).await
    }

    /// The API's own description (OpenAPI).
    pub async fn get_open_api(&self) -> Result<Value> {
        self.fetch(calls::get_open_api()).await
    }

    /// Whether the unit works.
    pub async fn get_health(&self) -> Result<Health> {
        self.fetch(calls::get_health()).await
    }

    /// The unit's numbers for a monitoring system.
    pub async fn get_metrics(&self) -> Result<Metrics> {
        self.fetch(calls::get_metrics()).await
    }

    // ---- streams ----------------------------------------------------------------------------------------------------
    /// The cameras and recordings.
    pub async fn list_streams(&self, query: impl Into<ListStreams>) -> Result<Vec<Stream>> {
        self.fetch(calls::list_streams(query.into())).await
    }

    /// One stream.
    pub async fn get_stream(&self, stream: &str) -> Result<Stream> {
        self.fetch(calls::get_stream(stream)).await
    }

    /// A page of a stream's stored frames.
    pub async fn list_stream_frames(&self, stream: &str, query: impl Into<ListStreamFrames>) -> Result<Page<Frame>> {
        self.fetch(calls::list_stream_frames(stream, query.into())?).await
    }

    /// One frame.
    pub async fn get_frame(&self, stream: &str, query: impl Into<GetFrame>) -> Result<Frame> {
        self.fetch(calls::get_frame(stream, query.into())).await
    }

    /// A stream's frames as they are interpreted, over one connection. `client.streams.frames(...)` connects again and
    /// fills the holes.
    pub fn stream_frames(&self, stream: &str, query: impl Into<StreamFrames>) -> AsyncStream<Frame> {
        self.connect(Ok(calls::stream_frames(stream, query.into())), read_frame)
    }

    /// A picture of a stream: the newest, or the one nearest to a time.
    pub async fn get_stream_picture(&self, stream: &str, query: impl Into<GetStreamPicture>) -> Result<Picture> {
        self.fetch(calls::get_stream_picture(stream, query.into().at)?).await
    }

    // ---- places -----------------------------------------------------------------------------------------------------
    /// The places.
    pub async fn list_places(&self) -> Result<Vec<Place>> {
        self.fetch(calls::list_places()).await
    }

    /// One place.
    pub async fn get_place(&self, place: &str) -> Result<Place> {
        self.fetch(calls::get_place(place)).await
    }

    /// What is at a place, now or at a time.
    pub async fn get_now(&self, place: &str, query: impl Into<GetNow>) -> Result<Now> {
        self.fetch(calls::get_now(place, query.into(), Names::none())?).await
    }

    /// How a place's cameras are tied together.
    pub async fn get_alignment(&self, place: &str) -> Result<Alignment> {
        self.fetch(calls::get_alignment(place)).await
    }

    // ---- history ----------------------------------------------------------------------------------------------------
    /// A page of visits. `client.visits(...)` reads all pages.
    pub async fn list_visits(&self, query: impl Into<ListVisits>) -> Result<Page<Visit>> {
        self.fetch(calls::list_visits(query.into())?).await
    }

    /// One visit.
    pub async fn get_visit(&self, visit: &str) -> Result<Visit> {
        self.fetch(calls::get_visit(visit)).await
    }

    /// The way a visit's object took.
    pub async fn get_visit_path(&self, visit: &str, query: impl Into<GetVisitPath>) -> Result<Path> {
        self.fetch(calls::get_visit_path(visit, query.into().step)).await
    }

    /// A picture of a visit.
    pub async fn get_visit_picture(&self, visit: &str, query: impl Into<GetVisitPicture>) -> Result<Picture> {
        self.fetch(calls::get_visit_picture(visit, query.into().when)).await
    }

    /// A page of events. `client.events(...)` reads all pages.
    pub async fn list_events(&self, query: impl Into<ListEvents>) -> Result<Page<Event>> {
        self.fetch(calls::list_events(query.into(), Names::none())?).await
    }

    /// How many came and left.
    pub async fn get_counts(&self, query: impl Into<GetCounts>) -> Result<Counts> {
        self.fetch(calls::get_counts(query.into())?).await
    }

    // ---- live -------------------------------------------------------------------------------------------------------
    /// The unit's messages as they come, over one connection, `hello` and `bye` too. `client.live(...)` connects again and
    /// gives every message once.
    pub fn live(&self, query: impl Into<Live>) -> AsyncStream<Message> {
        self.connect(calls::live(query.into()), read_plain_event)
    }

    /// The lines of the unit's own recording (`om3-record-1`).
    pub fn export_log(&self, query: impl Into<ExportLog>) -> AsyncStream<String> {
        let (core, call) = (Arc::clone(&self.core), calls::export_log(query.into()));
        AsyncStream::new(|mut out| async move { export_lines(&core, &call?, &mut out).await })
    }
}
