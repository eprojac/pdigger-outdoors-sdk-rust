//! Tests without a unit: [`FakeUnit`] answers the unit's API inside your process, from a recording or from what you give
//! (feature `testing`).
//!
//! ```
//! # #[tokio::main(flavor = "current_thread")]
//! # async fn main() -> pdigger_outdoors_sdk::Result<()> {
//! use pdigger_outdoors_sdk::Yard;
//! use pdigger_outdoors_sdk::testing::{FakeUnit, json, make_visit};
//!
//! let fake = FakeUnit::new();
//! fake.close_visit(make_visit(json!({"type": "car"})));
//! let yard = Yard::new(fake.options())?;
//! assert_eq!(yard.visits(()).await?[0].type_(), Some("car"));
//! # Ok(())
//! # }
//! ```
//!
//! It answers all 22 operations, checks parameters as the unit does, and can misbehave on request: refuse
//! ([`fail`](FakeUnit::fail)), drop connections ([`disconnect`](FakeUnit::disconnect),
//! [`break_after`](FakeUnit::break_after)), end streams ([`bye_after`](FakeUnit::bye_after)), send nonsense
//! ([`inject`](FakeUnit::inject)), forget old messages ([`forget`](FakeUnit::forget)) and start anew
//! ([`restart`](FakeUnit::restart)).
//!
//! A live stream never ends by itself. When it has nothing left to send, the fake calls what [`FakeUnit::on_idle`] was
//! given; unless that brings something new, the stream ends with an error that [`is_exhausted`] knows.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use futures::future::BoxFuture;
pub use serde_json::json;
use serde_json::{Map, Value};

use crate::calls::{BASE, PAGE};
use crate::defaults::{self, Defaults};
use crate::error::{ErrorCode, OutdoorsError, Result};
use crate::history::{CountAsk, EventAsk, History, VisitAsk, last_ms};
use crate::json::{Json, Object, object};
use crate::messages::{LOGGED, Message, line};
use crate::models::{Frame, Raw, Visit};
use crate::queries::query;
use crate::recording::{Recording, RecordingHeader, SCHEMA};
use crate::settings::ClientOptions;
use crate::stream::{AsyncStream, Emitter};
use crate::text::{NOUNS, Names, doubt_text, is_note};
use crate::times::{DateTime, half_up};
use crate::transport::{Body, Headers, Request, Response, Transport};

/// The fake's only picture: 16 x 9 grey pixels.
const PICTURE: &[u8] = include_bytes!("picture.jpg");
/// A picture is of at most this long before or after the data there is.
const PICTURE_MS: i64 = 10_000;
/// The code of the error that ends a stream which has nothing left to send.
const EXHAUSTED: &str = "fake_exhausted";
/// The most seconds that the parameters `min_s`, `every` and `step` may be.
const MOST_MIN_S: f64 = 1e8;
const MOST_EVERY: f64 = 86_400.0;
const MOST_STEP: f64 = 3600.0;
const KINDS: [&str; 2] = ["vehicle", "person"];
const MESSAGE_KINDS: [&str; 5] = ["visit", "event", "alignment", "stream", "now"];
const EVENT_KINDS: [&str; 15] = [
    "arrived",
    "left",
    "moving",
    "stopped",
    "reversing",
    "entered",
    "exited",
    "crossed",
    "load",
    "type",
    "cargo",
    "stream_up",
    "stream_down",
    "aligned",
    "alignment_weak",
];

/// Every operation: its path and its parameters.
const OPERATIONS: [(&str, &str, &[&str]); 22] = [
    ("getRoot", "/", &[]),
    ("getOpenApi", "/openapi.json", &[]),
    ("getHealth", "/health", &[]),
    ("getMetrics", "/metrics", &[]),
    ("listStreams", "/streams", &["place", "kind"]),
    ("getStream", "/streams/{stream}", &[]),
    ("listStreamFrames", "/streams/{stream}/frames", &["from", "to", "limit", "cursor", "layers", "every"]),
    ("getFrame", "/streams/{stream}/frames/{g}", &["layers"]),
    ("streamFrames", "/streams/{stream}/live", &["layers", "max_s"]),
    ("getStreamPicture", "/streams/{stream}/picture", &["at"]),
    ("listPlaces", "/places", &[]),
    ("getPlace", "/places/{place}", &[]),
    ("getNow", "/places/{place}/now", &["at", "kind"]),
    ("getAlignment", "/places/{place}/alignment", &[]),
    (
        "listVisits",
        "/visits",
        &[
            "place", "stream", "kind", "type", "load", "state", "zone", "complete", "min_s", "from", "to", "order",
            "limit", "cursor",
        ],
    ),
    ("getVisit", "/visits/{visit}", &[]),
    ("getVisitPath", "/visits/{visit}/path", &["step"]),
    ("getVisitPicture", "/visits/{visit}/picture", &["when"]),
    ("listEvents", "/events", &["place", "stream", "visit", "kind", "from", "to", "order", "limit", "cursor"]),
    ("getCounts", "/counts", &["place", "kind", "zone", "min_s", "from", "to", "bucket"]),
    ("live", "/live", &["place", "stream", "kinds", "since", "max_s"]),
    ("exportLog", "/export", &["place", "from", "to", "kinds"]),
];

/// Whether this is the error that ends a live stream of a [`FakeUnit`] which has nothing left to send.
pub fn is_exhausted(error: &OutdoorsError) -> bool {
    error.code == EXHAUSTED
}

/// All that a stream gives until the [`FakeUnit`] has nothing left to send (or the stream ends by itself).
pub async fn read_all<T: Send + 'static>(mut stream: AsyncStream<T>) -> Result<Vec<T>> {
    let mut items = Vec::new();
    while let Some(item) = stream.next().await {
        match item {
            Ok(item) => items.push(item),
            Err(error) if is_exhausted(&error) => break,
            Err(error) => return Err(error),
        }
    }
    Ok(items)
}

/// As long as it lives, every `Yard`, `OutdoorsClient` and `Replay` that this thread makes without a transport uses the
/// fake: for code that makes its own, such as a whole program.
///
/// ```
/// use pdigger_outdoors_sdk::testing::{FakeUnit, use_fake};
/// use pdigger_outdoors_sdk::blocking::Yard;
///
/// let fake = FakeUnit::new();
/// let _using = use_fake(&fake);
/// assert_eq!(Yard::new(())?.about()?.unit_id.as_deref(), Some("yard-unit"));
/// # Ok::<(), pdigger_outdoors_sdk::OutdoorsError>(())
/// ```
pub fn use_fake(fake: &FakeUnit) -> UsingFake {
    let sleeper = fake.clone();
    let defaults = Defaults {
        transport: Arc::new(fake.clone()),
        sleep: Arc::new(move |wait| Box::pin(sleeper.slept_for(wait))),
        seed: 0,
    };
    UsingFake { before: defaults::install(Some(defaults)), this_thread: PhantomData }
}

/// See [`use_fake`]: when it is dropped, what was used before is used again.
#[must_use = "the fake is used for as long as this lives"]
pub struct UsingFake {
    before: Option<Defaults>,
    this_thread: PhantomData<Rc<()>>,
}

impl Drop for UsingFake {
    fn drop(&mut self) {
        defaults::install(self.before.take());
    }
}

// ---- building blocks ------------------------------------------------------------------------------------------------
/// A visit as the unit sends it: say what matters to your test as a JSON object, the rest is filled in (a vehicle is a
/// semi-trailer, a person has the type `human`). Without an `end` (`"end": null`) it is still open. `cameras` may be the
/// streams' names, `doubts` the codes.
///
/// ```
/// use pdigger_outdoors_sdk::Visit;
/// use pdigger_outdoors_sdk::testing::{json, make_visit};
///
/// let visit = Visit::from_value(&make_visit(json!({"type": "car", "cameras": ["cam-a", "cam-b"]})))?;
/// assert_eq!((visit.state.as_str(), visit.complete, visit.cameras.len()), ("closed", true, 2));
/// # Ok::<(), pdigger_outdoors_sdk::OutdoorsError>(())
/// ```
pub fn make_visit(given: Value) -> Value {
    let given = fields(given);
    let text = |key: &str, default: &str| match given.get(key) {
        None => Some(default.to_owned()),
        Some(value) => value.as_str().map(str::to_owned),
    };
    let start = text("start", "2026-12-03T05:31:20.000Z").unwrap_or_default();
    let end = text("end", "2026-12-03T05:34:02.000Z");
    let person = given.get("kind").and_then(Value::as_str) == Some("person");
    let type_ = text("type", if person { "human" } else { "semi_trailer" });
    let open = if end.is_none() { "open" } else { "closed" };
    let state = given.get("state").and_then(Value::as_str).unwrap_or(open).to_owned();
    let listed = |key: &str, default: Value| match given.get(key) {
        Some(value) => value.as_array().cloned().unwrap_or_default(),
        None => vec![default],
    };
    let mut doubts = listed("doubts", Value::Null);
    doubts.retain(|doubt| !doubt.is_null());
    if state == "open" {
        doubts.push("still_here".into());
    }
    let notes = doubts.iter().all(|doubt| doubt.as_str().is_some_and(is_note));
    let doubt = |doubt: Value| match doubt.as_str() {
        Some(code) => json!({"code": code, "text": doubt_text(code)}),
        None => doubt,
    };
    let doubts: Vec<Value> = doubts.into_iter().map(doubt).collect();
    let (first, last) = (DateTime::parse(&start), DateTime::parse(end.as_deref().unwrap_or(&start)));
    let stay = first.zip(last).map(|(first, last)| last.seconds_since(first));
    let so_far = half_up(given.get("duration_s").and_then(Value::as_f64).unwrap_or(0.0) * 1000.0);
    let seen = end.clone().or(first.map(|first| first.plus_ms(so_far).to_string())).unwrap_or(start.clone());
    let cameras = listed("cameras", "cam-a".into());
    let view = |camera: &Value| match camera.as_str() {
        Some(stream) => json!({"stream": stream, "start": start, "end": seen, "tracks": ["v1"], "share": 1.0}),
        None => camera.clone(),
    };
    let views: Vec<Value> = cameras.iter().map(view).collect();
    let came = json!({"time": start, "seen": true, "edge": "left", "stream": cameras.first(), "load": null});
    let left = json!({"time": end, "seen": true, "edge": "right", "stream": cameras.last(), "load": null});
    let known = NOUNS.iter().find(|(known, _, _)| Some(*known) == type_.as_deref());
    let label = known.map_or("Vehicle".to_owned(), |(_, word, _)| capital(word));
    let mut visit = fields(json!({
        "id": "weighbridge-V000001",
        "place": "weighbridge",
        "kind": "vehicle",
        "merged_into": null,
        "start": start,
        "duration_s": stay,
        "label": label,
        "type": type_,
        "type_sure": type_.as_ref().map(|_| 0.95),
        "description": null,
        "colors": {"cab": null, "body": null},
        "trailers": null,
        "arrived": came,
        "left": end.as_ref().map(|_| left),
        "end": end,
        "load": null,
    }));
    visit.extend(fields(json!({
        "load_change": null,
        "cargo": null,
        "stops": [],
        "zones": [],
        "gates": [],
        "path_m": null,
        "top_speed_mps": null,
        "complete": state == "closed" && notes,
        "person": null,
        "source": "unit",
        "model": null,
        "picture": false,
        "rev": 1,
    })));
    visit.extend(given);
    visit.extend(fields(json!({"state": state, "doubts": doubts, "cameras": views})));
    Value::Object(visit)
}

/// An event as the unit sends it: its kind, and what else matters to your test as a JSON object; the rest is filled in.
///
/// ```
/// use pdigger_outdoors_sdk::testing::{json, make_event};
///
/// assert_eq!(make_event("stopped", json!({"zone": "scale"}))["zone"], "scale");
/// ```
pub fn make_event(kind: &str, given: Value) -> Value {
    let given = fields(given);
    let text = |key: &str, default: &str| match given.get(key) {
        None => Some(default.to_owned()),
        Some(value) => value.as_str().map(str::to_owned),
    };
    let (time, visit) = (text("time", "2026-12-03T05:32:00.000Z"), text("visit", "weighbridge-V000001"));
    let place = text("place", "weighbridge");
    let about = visit.as_ref().or(place.as_ref()).map_or("", String::as_str);
    let id = format!("{about}-{kind}-{}", time.as_deref().unwrap_or_default());
    let mut event = fields(json!({
        "id": id,
        "time": time,
        "place": place,
        "visit": visit,
        "object": visit,
        "kind": kind,
        "zone": null,
        "gate": null,
        "stream": null,
        "text": kind.replace('_', " "),
        "data": {},
    }));
    event.extend(given);
    Value::Object(event)
}

fn fields(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(fields) => fields,
        _ => Map::new(),
    }
}

/// With its first letter large, the others small.
fn capital(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars.flat_map(char::to_lowercase)).collect())
        .unwrap_or_default()
}

/// One place with two cameras, one zone and one gate.
fn default_header() -> RecordingHeader {
    let camera = |(id, name): (&str, &str)| {
        json!({
            "id": id, "name": name, "place": "weighbridge", "kind": "camera", "state": "live", "fps": 5.0,
            "clock": {"source": "received", "verified": true}, "calibrated": true, "picture": true, "model": "fake-model",
        })
    };
    let place = json!({
        "id": "weighbridge", "name": "Weighbridge", "units": "m", "streams": ["cam-a", "cam-b"], "live": true,
        "zones": [{"id": "scale", "name": "Scale", "polygon": [[4.0, -1.5], [19.0, -1.5], [19.0, 1.5], [4.0, 1.5]]}],
        "gates": [{"id": "barrier", "name": "Barrier", "line": [[20.0, -3.0], [20.0, 3.0]]}],
        "cameras": [],
        "alignment": {"state": "aligned", "text": "2 cameras agree within 0.6 m."},
    });
    let streams = [("cam-a", "Gatehouse"), ("cam-b", "Scale house")].map(camera);
    let unit = json!({"id": "yard-unit", "name": "Yard unit"});
    let header = json!({"schema": SCHEMA, "unit": unit, "places": [place], "streams": streams});
    RecordingHeader::from_value(&header).expect("it has a schema")
}

/// A request that came.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Seen {
    /// Its operation, such as `listVisits`; empty when the API has none like it.
    pub operation: String,
    /// The path, decoded.
    pub path: String,
    /// The parameters, decoded.
    pub params: BTreeMap<String, String>,
    /// The headers.
    pub headers: Headers,
}

query! {
    /// How [`FakeUnit::fail`] refuses: HTTP 503 `not_ready`, unless it says otherwise.
    Failure {
        /// The HTTP status.
        status: u16,
        /// The error code.
        code: String,
        /// What it says.
        message: String,
        /// How long it asks to wait.
        retry_ms: u64,
        /// How many requests it refuses (one when not given).
        times: usize,
    }
}

/// An error reply.
struct Problem {
    status: u16,
    code: String,
    message: String,
    field: Option<String>,
    retry_ms: Option<u64>,
}

impl Problem {
    fn new(status: u16, code: &str, message: impl Into<String>) -> Self {
        Self { status, code: code.to_owned(), message: message.into(), field: None, retry_ms: None }
    }

    fn reply(self) -> Response {
        let error = json!({"code": self.code, "message": self.message, "field": self.field, "retry_ms": self.retry_ms});
        let mut reply = data(&json!({"error": error}));
        reply.status = self.status;
        if let Some(ms) = self.retry_ms {
            reply.headers.set("Retry-After", &ms.div_ceil(1000).max(1).to_string());
        }
        reply
    }
}

impl From<OutdoorsError> for Problem {
    fn from(error: OutdoorsError) -> Self {
        let usual = if error.code == ErrorCode::NoData { 404 } else { 400 };
        let problem = Self::new(error.status.unwrap_or(usual), error.code.as_str(), error.message);
        Self { field: error.field, ..problem }
    }
}

/// What the fake answers, or why not.
type Answered<T> = std::result::Result<T, Problem>;

fn bad(field: &str, message: impl Into<String>) -> Problem {
    Problem { field: Some(field.to_owned()), ..Problem::new(400, "invalid_param", message) }
}

/// What the next request of an operation gets.
enum Planned {
    Reply(Response),
    NoUnit,
}

/// Where a stream stops: after so many events, with which last event (none: the connection breaks).
struct StopAfter {
    events: usize,
    bye: Option<Bytes>,
}

/// What goes wrong with the next requests of an operation.
#[derive(Default)]
struct Faults {
    replies: VecDeque<Planned>,
    stops: VecDeque<StopAfter>,
    /// After how many events, and what is sent then.
    extra: Vec<(usize, Bytes)>,
}

/// The frames of a stream, and how many of them are stored.
#[derive(Default)]
struct Frames {
    items: Vec<Object>,
    head: usize,
}

/// A message of the unit's log.
struct Logged {
    id: i64,
    time: DateTime,
    kind: String,
    data: Object,
}

/// What a [`FakeUnit`] is made of: see [`FakeUnit::builder`].
#[derive(Debug, Clone, Default)]
pub struct FakeBuilder {
    recording: Recording,
    stored: Option<usize>,
    frames: BTreeMap<String, Vec<Object>>,
    stored_frames: Option<usize>,
    paths: BTreeMap<String, Vec<Object>>,
    chunk: Option<usize>,
}

impl FakeBuilder {
    /// A recording that says what there is.
    pub fn recording(mut self, recording: Recording) -> Self {
        self.recording = recording;
        self
    }

    /// How many of the recording's messages the unit has already when the test begins; the others come live, one by one, as
    /// streams read on. Without it, all.
    pub fn stored(mut self, messages: usize) -> Self {
        self.stored = Some(messages);
        self
    }

    /// The frames of a stream, as the API sends them.
    pub fn frames(mut self, stream: &str, frames: &[Value]) -> Self {
        self.frames.insert(stream.to_owned(), objects(frames));
        self
    }

    /// How many frames of each stream are stored already; the others come live. Without it, all.
    pub fn stored_frames(mut self, frames: usize) -> Self {
        self.stored_frames = Some(frames);
        self
    }

    /// The points of a visit's path, as the API sends them.
    pub fn path(mut self, visit: &str, points: &[Value]) -> Self {
        self.paths.insert(visit.to_owned(), objects(points));
        self
    }

    /// Streams come in pieces of so many bytes (to test readers).
    pub fn chunk(mut self, bytes: usize) -> Self {
        self.chunk = Some(bytes);
        self
    }

    /// The fake unit.
    pub fn build(self) -> FakeUnit {
        let header = self.recording.header.unwrap_or_else(default_header);
        let head = |items: &Vec<Object>| self.stored_frames.unwrap_or(usize::MAX).min(items.len());
        let frames = self.frames.into_iter().map(|(stream, items)| (stream, Frames { head: head(&items), items }));
        let mut unit = Unit {
            boot: header.boot.clone().unwrap_or("fake-boot-1".to_owned()),
            history: History::new(Some(&header), false),
            header,
            log: Vec::new(),
            last_id: 0,
            low: 0,
            nows: Vec::new(),
            future: self.recording.messages.into(),
            frames: frames.collect(),
            paths: self.paths,
            faults: BTreeMap::new(),
            requests: Vec::new(),
            chunk: self.chunk,
            slept: Vec::new(),
            open_streams: 0,
        };
        for _ in 0..self.stored.unwrap_or(usize::MAX).min(unit.future.len()) {
            unit.advance();
        }
        FakeUnit { unit: Arc::new(Mutex::new(unit)), idle: Arc::default() }
    }
}

fn objects(values: &[Value]) -> Vec<Object> {
    values.iter().filter_map(|value| Json::from(value).object().cloned()).collect()
}

/// What a stream that has nothing left to send calls.
type Idle = Box<dyn FnMut(&FakeUnit) -> Result<()> + Send>;

/// A unit inside your process. Clones are the same unit.
///
/// It is a [`Transport`]: give [`options`](Self::options) to a `Yard` or a client, or use [`use_fake`].
#[derive(Clone)]
pub struct FakeUnit {
    unit: Arc<Mutex<Unit>>,
    idle: Arc<Mutex<Option<Idle>>>,
}

impl fmt::Debug for FakeUnit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FakeUnit({})", self.boot())
    }
}

impl Default for FakeUnit {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeUnit {
    /// A unit that has seen nothing yet, with the place `weighbridge` (zone `scale`, gate `barrier`) and the cameras `cam-a`
    /// and `cam-b`.
    pub fn new() -> Self {
        Self::builder().build()
    }

    /// A unit that has seen all that is in a recording.
    pub fn of(recording: Recording) -> Self {
        Self::builder().recording(recording).build()
    }

    /// For a unit with frames, paths, or messages that are still to come.
    pub fn builder() -> FakeBuilder {
        FakeBuilder::default()
    }

    fn unit(&self) -> MutexGuard<'_, Unit> {
        self.unit.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// For `Yard::new` and `OutdoorsClient::new`: requests go to this unit, waits take no time, and the random part of the
    /// waits is always the same.
    pub fn options(&self) -> ClientOptions {
        let sleeper = self.clone();
        let options = ClientOptions::new().url("http://fake").transport(self.clone()).seed(0);
        options.sleep(move |wait| sleeper.slept_for(wait))
    }

    fn slept_for(&self, wait: Duration) -> impl Future<Output = ()> + Send + use<> {
        self.unit().slept.push(wait);
        tokio::task::yield_now()
    }

    // ---- what came --------------------------------------------------------------------------------------------------
    /// Every request that came.
    pub fn requests(&self) -> Vec<Seen> {
        self.unit().requests.clone()
    }

    /// Every wait of the code under test; they take no time.
    pub fn slept(&self) -> Vec<Duration> {
        self.unit().slept.clone()
    }

    /// How many live streams are open now.
    pub fn open_streams(&self) -> usize {
        self.unit().open_streams
    }

    /// Changes whenever the unit starts.
    pub fn boot(&self) -> String {
        self.unit().boot.clone()
    }

    /// Called when a live stream has nothing left to send; it may let something happen. Its error ends the stream.
    pub fn on_idle(&self, idle: impl FnMut(&FakeUnit) -> Result<()> + Send + 'static) {
        *self.idle.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(idle));
    }

    // ---- what the unit comes to know --------------------------------------------------------------------------------
    /// The next of the recording's messages comes; false when there is none left.
    pub fn advance(&self) -> bool {
        self.unit().advance()
    }

    /// A message comes: into the log and to the live streams. Its number in the log (none for a `now`).
    ///
    /// # Panics
    ///
    /// When the data is not what its kind needs.
    pub fn publish(&self, kind: &str, data: Value) -> Option<i64> {
        self.unit().publish(kind, &Json::from(&data), None)
    }

    /// The same for a message that was logged at this time.
    ///
    /// # Panics
    ///
    /// When the data is not what its kind needs.
    pub fn publish_at(&self, time: DateTime, kind: &str, data: Value) -> Option<i64> {
        self.unit().publish(kind, &Json::from(&data), Some(time))
    }

    /// A visit closes (a `visit` message in the log).
    ///
    /// # Panics
    ///
    /// When it lacks what a visit needs.
    pub fn close_visit(&self, visit: Value) -> Option<i64> {
        self.publish("visit", json!({"change": "closed", "visit": visit}))
    }

    /// A visit the unit has in its history but not in its log, as it has those of imported days.
    ///
    /// # Panics
    ///
    /// When it lacks what a visit needs.
    pub fn add_visit(&self, visit: Value) {
        let visit = Visit::from_value(&visit).unwrap_or_else(|error| panic!("{error}"));
        self.unit().history.add_visit(&Arc::new(visit));
    }

    /// A frame comes, as the API sends it.
    pub fn add_frame(&self, stream: &str, frame: Value) {
        let mut unit = self.unit();
        let frames = unit.frames.entry(stream.to_owned()).or_default();
        for frame in objects(&[frame]) {
            frames.items.insert(frames.head, frame);
            frames.head += 1;
        }
    }

    // ---- what goes wrong --------------------------------------------------------------------------------------------
    /// The next request of an operation (such as `listVisits`) is refused: with HTTP 503 `not_ready`, unless the failure says
    /// otherwise.
    ///
    /// # Panics
    ///
    /// When there is no such operation; so do the other calls that take one.
    pub fn fail(&self, operation: &str, failure: impl Into<Failure>) {
        let Failure { status, code, message, retry_ms, times } = failure.into();
        for _ in 0..times.unwrap_or(1) {
            let (code, message) = (code.as_deref().unwrap_or("not_ready"), message.as_deref());
            let problem = Problem::new(status.unwrap_or(503), code, message.unwrap_or("the unit is starting"));
            self.reply(operation, Problem { retry_ms, ..problem }.reply());
        }
    }

    /// The next request of an operation gets this reply.
    pub fn reply(&self, operation: &str, reply: Response) {
        self.unit().faults(operation).replies.push_back(Planned::Reply(reply));
    }

    /// The next so many requests of an operation find no unit.
    pub fn disconnect(&self, operation: &str, times: usize) {
        let refused = (0..times).map(|_| Planned::NoUnit);
        self.unit().faults(operation).replies.extend(refused);
    }

    /// The next so many streams of an operation (`live` or `streamFrames`) break after so many events.
    pub fn break_after(&self, operation: &str, events: usize, times: usize) {
        self.stop_after(operation, events, times, None);
    }

    /// The unit ends the next so many streams of an operation after so many events, and says why.
    pub fn bye_after(&self, operation: &str, events: usize, times: usize, reason: &str) {
        self.stop_after(operation, events, times, Some(sse("bye", &object([("reason", reason.into())]), None)));
    }

    fn stop_after(&self, operation: &str, events: usize, times: usize, bye: Option<Bytes>) {
        let stops = (0..times).map(|_| StopAfter { events, bye: bye.clone() });
        self.unit().faults(operation).stops.extend(stops);
    }

    /// The next stream of an operation sends this text (in the event-stream format) after so many events.
    pub fn inject(&self, operation: &str, after: usize, text: &str) {
        self.unit().faults(operation).extra.push((after, Bytes::copy_from_slice(text.as_bytes())));
    }

    /// The log loses so many of its oldest messages.
    pub fn forget(&self, messages: usize) {
        let mut unit = self.unit();
        let lost = messages.min(unit.log.len());
        unit.low = unit.log[..lost].last().map_or(0, |message| message.id).max(unit.low);
        unit.log.drain(..lost);
    }

    /// The unit starts anew, with another `boot`. When it was wiped, it has also lost its log and its history, and numbers
    /// start over.
    pub fn restart(&self, wiped: bool) {
        let mut unit = self.unit();
        let next =
            unit.boot.rsplit_once('-').and_then(|(name, n)| Some(format!("{name}-{}", n.parse::<u32>().ok()? + 1)));
        unit.boot = next.unwrap_or_else(|| format!("{}-2", unit.boot));
        if wiped {
            unit.log.clear();
            (unit.last_id, unit.low) = (0, 0);
            unit.history = History::new(Some(&unit.header), false);
        }
    }

    // ---- answering --------------------------------------------------------------------------------------------------
    fn answer(&self, request: &Request) -> Result<Response> {
        let (path, query) = target(&request.url);
        let mut unit = self.unit();
        let mut seen = Seen {
            operation: String::new(),
            path: decoded(path),
            params: BTreeMap::new(),
            headers: request.headers.clone(),
        };
        let found = route(path).and_then(|(operation, args)| Ok((operation, args, read_params(query, operation)?)));
        let (operation, args, params) = match found {
            Ok(found) => found,
            Err(problem) => {
                unit.requests.push(seen);
                return Ok(unit.signed(problem.reply()));
            }
        };
        (seen.operation, seen.params) = (operation.0.to_owned(), params.clone());
        unit.requests.push(seen);
        match unit.faults.get_mut(operation.0).and_then(|faults| faults.replies.pop_front()) {
            Some(Planned::NoUnit) => return Err(OutdoorsError::new(ErrorCode::Transport, "connection refused")),
            Some(Planned::Reply(reply)) => return Ok(unit.signed(reply)),
            None => {}
        }
        let last = request.headers.get("Last-Event-ID");
        let reply = match unit.answer(operation.0, &args, &Params(params), last) {
            Ok(Answer::Whole(reply)) => reply,
            Ok(Answer::Events(events)) => self.event_stream(&mut unit, operation.0, events),
            Err(problem) => problem.reply(),
        };
        Ok(unit.signed(reply))
    }

    fn event_stream(&self, unit: &mut Unit, operation: &'static str, mut events: Events) -> Response {
        let faults = unit.faults.entry(operation).or_default();
        let (stop, extra) = (faults.stops.pop_front(), std::mem::take(&mut faults.extra));
        let (fake, chunk) = (self.clone(), unit.chunk);
        let body = AsyncStream::new(|out| async move {
            let _open = OpenStream::of(&fake);
            let mut sent = 0;
            send(&out, b"retry: 3000\n\n", chunk).await;
            loop {
                for (_, text) in extra.iter().filter(|(after, _)| *after == sent) {
                    send(&out, text, chunk).await;
                }
                match &stop {
                    Some(StopAfter { events, bye: None }) if sent >= *events => {
                        return Err(OutdoorsError::new(ErrorCode::Transport, "the connection broke"));
                    }
                    Some(StopAfter { events, bye: Some(bye) }) if sent >= *events => {
                        send(&out, bye, chunk).await;
                        return Ok(());
                    }
                    _ => {}
                }
                send(&out, &events.next(&fake)?, chunk).await;
                sent += 1;
            }
        });
        reply("text/event-stream", Body::of_pieces(body))
    }

    /// Nothing is left to send: what `on_idle` was given may change that.
    fn wait_for_more(&self, what: &str) -> Result<()> {
        let before = self.unit().progress();
        // neither the unit nor the closure is locked while it runs: it may use the fake
        let idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(mut idle) = idle {
            let done = idle(self);
            self.idle.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(idle);
            done?;
        }
        if self.unit().progress() == before {
            let words = format!("{what} has nothing left to send");
            return Err(OutdoorsError::new(ErrorCode::Other(EXHAUSTED.to_owned()), words));
        }
        Ok(())
    }
}

impl Transport for FakeUnit {
    fn send(&self, request: Request) -> BoxFuture<'static, Result<Response>> {
        let fake = self.clone();
        Box::pin(async move {
            tokio::task::yield_now().await;
            fake.answer(&request)
        })
    }
}

/// Sends a text in pieces. Other tasks come in between.
async fn send(out: &Emitter<Bytes>, text: &[u8], chunk: Option<usize>) {
    for piece in text.chunks(chunk.unwrap_or(text.len()).max(1)) {
        tokio::task::yield_now().await;
        out.emit(Bytes::copy_from_slice(piece)).await;
    }
}

/// A stream that is being read.
struct OpenStream(FakeUnit);

impl OpenStream {
    fn of(fake: &FakeUnit) -> Self {
        fake.unit().open_streams += 1;
        Self(fake.clone())
    }
}

impl Drop for OpenStream {
    fn drop(&mut self) {
        self.0.unit().open_streams -= 1;
    }
}

/// What an operation gives.
enum Answer {
    Whole(Response),
    Events(Events),
}

/// What the unit knows, and what it is to do wrong.
struct Unit {
    header: RecordingHeader,
    boot: String,
    history: History,
    log: Vec<Logged>,
    last_id: i64,
    /// The newest message that the log has lost.
    low: i64,
    nows: Vec<Object>,
    /// The messages of the recording that are still to come.
    future: VecDeque<Message>,
    frames: BTreeMap<String, Frames>,
    paths: BTreeMap<String, Vec<Object>>,
    faults: BTreeMap<&'static str, Faults>,
    requests: Vec<Seen>,
    chunk: Option<usize>,
    slept: Vec<Duration>,
    open_streams: usize,
}

impl Unit {
    fn advance(&mut self) -> bool {
        let Some(message) = self.future.pop_front() else { return false };
        self.publish(message.kind(), &Json::from(message.json().clone()), message.time());
        true
    }

    fn publish(&mut self, kind: &str, data: &Json, time: Option<DateTime>) -> Option<i64> {
        let message = Message::read(kind, data, None, None, &Names::none()).unwrap_or_else(|error| panic!("{error}"));
        self.history.add(&message);
        let data = message.json().clone();
        if matches!(message, Message::Now(_)) {
            self.nows.push(data);
            return None;
        }
        if !LOGGED.contains(&kind) {
            return None;
        }
        self.last_id += 1;
        let time = time.unwrap_or(self.newest());
        self.log.push(Logged { id: self.last_id, time, kind: kind.to_owned(), data });
        Some(self.last_id)
    }

    fn faults(&mut self, operation: &str) -> &mut Faults {
        let known = OPERATIONS.iter().map(|known| known.0).find(|known| *known == operation);
        let known = known.unwrap_or_else(|| panic!("no operation '{operation}'"));
        self.faults.entry(known).or_default()
    }

    /// How much there is: it changes when something new comes.
    fn progress(&self) -> (i64, usize, usize, usize) {
        let frames = self.frames.values().map(|frames| frames.head).sum();
        (self.last_id, self.nows.len(), frames, self.future.len())
    }

    /// The unit's time: that of its newest data.
    fn newest(&self) -> DateTime {
        let before_any = self.header.time.or(self.header.end).unwrap_or(DateTime::from_ms(1_796_275_800_000));
        self.history.bounds(None, None).map_or(before_any, |bounds| bounds.1)
    }

    fn signed(&self, mut reply: Response) -> Response {
        reply.headers.set("X-OM3-Boot", &self.boot);
        reply
    }

    /// The id and the name of the unit.
    fn named(&self) -> Value {
        let (id, name) = (self.header.unit_id.as_deref(), self.header.unit_name.as_deref());
        json!({"id": id.unwrap_or("yard-unit"), "name": name.unwrap_or("Yard unit")})
    }

    fn answer(&self, operation: &str, args: &[String], q: &Params, last: Option<&str>) -> Answered<Answer> {
        let id = args.first().map_or("", String::as_str);
        Ok(Answer::Whole(match operation {
            "getRoot" => self.root(),
            "getOpenApi" => open_api(),
            "getHealth" => self.health(),
            "getMetrics" => self.metrics(),
            "listStreams" => self.streams(q)?,
            "getStream" => given(&self.history.stream(id)?.raw),
            "listStreamFrames" => self.stored_frames(id, q)?,
            "getFrame" => self.frame(id, args.last().map_or("", String::as_str), q)?,
            "streamFrames" => return self.live_frames(id, q).map(Answer::Events),
            "getStreamPicture" => self.stream_picture(id, q)?,
            "listPlaces" => list(self.history.places().iter().map(|p| &p.raw)),
            "getPlace" => given(&self.history.place(id)?.raw),
            "getNow" => self.now(id, q)?,
            "getAlignment" => given(&self.history.alignment(id)?.raw),
            "listVisits" => self.visits(q)?,
            "getVisit" => given(&self.history.visit(id)?.raw),
            "getVisitPath" => self.visit_path(id, q)?,
            "getVisitPicture" => self.visit_picture(id, q)?,
            "listEvents" => self.events(q)?,
            "getCounts" => self.counts(q)?,
            "live" => return self.live(q, last).map(Answer::Events),
            _ => self.export(q)?,
        }))
    }

    // ---- the unit ---------------------------------------------------------------------------------------------------
    fn root(&self) -> Response {
        let model = self.history.streams().into_iter().find_map(|s| s.model);
        data(&json!({
            "api": "pdigger-outdoors",
            "version": "3.0.0",
            "unit": self.named(),
            "boot": self.boot,
            "time": self.newest().to_string(),
            "model": model.map(|model| json!({"name": model, "version": model})),
            "links": {"self": BASE, "visits": format!("{BASE}/visits"), "live": format!("{BASE}/live")},
            "limits": {"page": PAGE, "page_default": 50, "live_s": 3600},
        }))
    }

    fn health(&self) -> Response {
        let stream = |s: &crate::models::Stream| (s.id.clone(), json!({"state": s.state, "reason": ""}));
        let streams: Map<String, Value> = self.history.streams().iter().map(stream).collect();
        let place = |p: &crate::models::Place| {
            (p.id.clone(), json!({"alignment": p.alignment.as_ref().and_then(|a| a.state.as_deref())}))
        };
        let places: Map<String, Value> = self.history.places().iter().map(place).collect();
        data(&json!({
            "status": "ok",
            "boot": self.boot,
            "time": self.newest().to_string(),
            "uptime_s": 60.0,
            "gather": {"connected": true, "model": null},
            "streams": streams,
            "places": places,
        }))
    }

    fn metrics(&self) -> Response {
        let visits = self.history.all_visits().filter(|v| v.state != "merged").count();
        let mut text = format!("# TYPE outdoors_visits gauge\noutdoors_visits {visits}\n");
        for s in self.history.streams() {
            let live = i32::from(s.state.as_deref() == Some("live"));
            text += &format!("outdoors_stream_live{{stream=\"{}\"}} {live}\n", s.id);
        }
        reply("text/plain", Body::of_bytes(text))
    }

    // ---- streams ----------------------------------------------------------------------------------------------------
    fn streams(&self, q: &Params) -> Answered<Response> {
        let (place, kind) = (self.place(q)?, q.choice("kind", &["camera", "recording"])?);
        let mut found = self.history.streams();
        found.retain(|s| {
            (place.is_none() || s.place.as_deref() == place) && (kind.is_none() || s.kind.as_deref() == kind)
        });
        Ok(list(found.iter().map(|s| &s.raw)))
    }

    fn stored(&self, stream: &str) -> &[Object] {
        self.frames.get(stream).map_or(&[], |frames| &frames.items[..frames.head])
    }

    fn stored_frames(&self, stream: &str, q: &Params) -> Answered<Response> {
        self.history.stream(stream)?;
        let (limit, every, layers) = (q.whole("limit", 50, PAGE)?, q.seconds("every", MOST_EVERY)?, q.layers()?);
        let page = self.page("listStreamFrames", Some(stream), q, None, Some(stream))?;
        let mut last = page.after.as_ref().map(|after| after.0);
        let mut found = Vec::new();
        let mut more = false;
        for frame in self.stored(stream) {
            let frame = Frame::read(&frame.clone().into())?;
            let ms = frame.time.ms();
            let before = page.after.as_ref().is_some_and(|after| ms <= after.0);
            let soon = every.zip(last).is_some_and(|(every, last)| ((ms - last) as f64) < every * 1000.0 - 1.0);
            if before || soon || !page.between(frame.time) {
                continue;
            }
            if found.len() == limit {
                more = true;
                break;
            }
            last = Some(ms);
            found.push(with_layers(&frame.raw.0, &layers));
        }
        Ok(self.page_of(&page, found, last.filter(|_| more).map(|last| (last, String::new()))))
    }

    fn frame(&self, stream: &str, g: &str, q: &Params) -> Answered<Response> {
        self.history.stream(stream)?;
        let layers = q.layers()?;
        let mut stored = self.stored(stream).iter();
        let found = match g {
            "latest" => stored.next_back(),
            _ => {
                let number = digits(g, 15).ok_or_else(|| bad("g", "g is a frame number or latest"))?;
                stored.rfind(|frame| frame.get("g").and_then(Json::whole) == Some(number))
            }
        };
        let none = || Problem::new(404, "no_data", format!("frame {g} of '{stream}' is not kept"));
        Ok(data(&with_layers(found.ok_or_else(none)?, &layers)))
    }

    fn live_frames(&self, stream: &str, q: &Params) -> Answered<Events> {
        let (about, layers) = (self.history.stream(stream)?.raw.0, q.layers()?);
        q.whole("max_s", 900, 3600)?;
        Ok(Events::Frames { stream: stream.to_owned(), about: Some(about), layers, at: 0 })
    }

    fn stream_picture(&self, stream: &str, q: &Params) -> Answered<Response> {
        self.history.stream(stream)?;
        let (first, newest) = self.history.bounds(None, Some(stream))?;
        let at = self.time(q, "at", None, Some(stream))?.unwrap_or(newest);
        if !(first.plus_ms(-PICTURE_MS)..=newest.plus_ms(PICTURE_MS)).contains(&at) {
            let words = format!("stream '{stream}' has no picture within 10 s of {at}");
            return Err(Problem::new(404, "no_data", words));
        }
        let mut picture = reply("image/jpeg", Body::of_bytes(PICTURE));
        picture.headers.set("X-OM3-Time", &at.clamp(first, newest).to_string());
        Ok(picture)
    }

    // ---- places -----------------------------------------------------------------------------------------------------
    fn now(&self, place: &str, q: &Params) -> Answered<Response> {
        let kind = q.choice("kind", &KINDS)?;
        self.history.place(place)?;
        Ok(match self.time(q, "at", Some(place), None)? {
            Some(at) => given(&self.history.at(place, at, kind, None)?.raw),
            None => data(&self.newest_now(place, kind)),
        })
    }

    /// The newest picture of a place, live when one of its streams is.
    fn newest_now(&self, place: &str, kind: Option<&str>) -> Object {
        let nothing = || {
            let none = Vec::<Json>::new().into();
            let (time, zero) = (("time", Json::Null), Json::from(0));
            let counts = [("objects", none), ("vehicles", zero.clone()), ("people", zero)];
            object([("place", place.into()), time, ("alignment", Json::Null)]).with(counts)
        };
        let mut now = self.history.now(place, kind, None).map_or_else(|_| nothing(), |now| now.raw.0);
        let is_live =
            |s: &crate::models::Stream| s.place.as_deref() == Some(place) && s.state.as_deref() == Some("live");
        let timed = now.get("time").is_some_and(|time| *time != Json::Null);
        let live = timed && self.history.streams().iter().any(is_live);
        if let Ok(a) = self.history.alignment(place)
            && now.get("alignment").is_none_or(|brief| *brief == Json::Null)
        {
            let brief = object([("state", a.state.into()), ("text", a.text.into())]);
            now = now.with([("alignment", brief.into())]);
        }
        now.with([("live", live.into()), ("age_s", live.then_some(0.5).into())])
    }

    // ---- history ----------------------------------------------------------------------------------------------------
    /// The parameters are checked in the unit's order: the filters, the order, the page's length, then the times.
    fn visits(&self, q: &Params) -> Answered<Response> {
        let (place, stream) = self.place_and_stream(q)?;
        let types: Vec<&str> = NOUNS.iter().map(|(known, _, _)| *known).chain(["none"]).collect();
        let (kind, type_) = (q.choice("kind", &KINDS)?, q.choice("type", &types)?);
        let load = q.choice("load", &["loaded", "empty", "covered", "hidden", "none"])?;
        let (state, zone) = (q.choice("state", &["open", "closed", "merged"])?, self.zone(q, place)?);
        let complete = q.choice("complete", &["true", "false"])?.map(|complete| complete == "true");
        let min_s = q.seconds("min_s", MOST_MIN_S)?;
        let (desc, limit) = q.order_and_limit()?;
        let page = self.page("listVisits", None, q, place, stream)?;
        let (start, end) = (page.start, page.end);
        let ask = VisitAsk { place, stream, kind, type_, load, state, zone, complete, min_s, start, end };
        let found = self.history.visits(&ask)?;
        let rows = found.iter().map(|v| Row { ms: v.start.ms(), id: v.id.clone(), data: v.raw.0.clone() });
        Ok(self.sorted_page(&page, desc, limit, rows.collect()))
    }

    /// The points of a visit: with a `step`, the first one, each at least that long after the one kept before it, and
    /// the last one.
    fn visit_path(&self, id: &str, q: &Params) -> Answered<Response> {
        let step = q.seconds("step", MOST_STEP)?.unwrap_or(0.0);
        let visit = self.history.visit(id)?;
        let points = self.paths.get(id).cloned().unwrap_or_else(|| straight(&visit));
        let gap = (step * 1000.0).round_ties_even() as i64;
        let mut kept: Vec<usize> = Vec::new();
        for (n, point) in points.iter().enumerate() {
            let before = kept.last().and_then(|&k| time_of(&points[k]));
            if step == 0.0 || time_of(point).zip(before).is_none_or(|(at, before)| at.ms() - before.ms() >= gap) {
                kept.push(n);
            }
        }
        if let Some(last) = points.len().checked_sub(1).filter(|last| kept.last() != Some(last)) {
            kept.push(last);
        }
        let units =
            self.history.places().into_iter().find(|p| Some(&p.id) == visit.place.as_ref()).and_then(|p| p.units);
        let kept: Vec<Json> = kept.into_iter().map(|n| Json::from(points[n].clone())).collect();
        Ok(data(&object([("visit", id.into()), ("units", units.into()), ("points", kept.into())])))
    }

    fn visit_picture(&self, id: &str, q: &Params) -> Answered<Response> {
        q.choice("when", &["best", "arrived", "left"])?;
        if !self.history.visit(id)?.picture {
            return Err(Problem::new(404, "no_data", format!("visit '{id}' has no picture of that moment")));
        }
        Ok(reply("image/jpeg", Body::of_bytes(PICTURE)))
    }

    /// The parameters are checked in the unit's order: the place, the stream, the visit, the kind, the order, the
    /// page's length, then the times.
    fn events(&self, q: &Params) -> Answered<Response> {
        let (place, stream) = self.place_and_stream(q)?;
        let visit = q.get("visit");
        if let Some(visit) = visit.filter(|visit| !is_visit_id(visit)) {
            return Err(bad("visit", format!("'{visit}' is not a visit's id")));
        }
        let kind = q.choice("kind", &EVENT_KINDS)?;
        let (desc, limit) = q.order_and_limit()?;
        let page = self.page("listEvents", None, q, place, stream)?;
        let ask = EventAsk { place, stream, visit, kind, start: page.start, end: page.end };
        let found = self.history.events(&ask)?;
        let id = |id: &Option<String>| id.clone().unwrap_or_default();
        let rows = found.iter().map(|e| Row { ms: e.time.ms(), id: id(&e.id), data: e.raw.0.clone() });
        Ok(self.sorted_page(&page, desc, limit, rows.collect()))
    }

    /// As the unit does: no data, and too many buckets, are told before a wrong zone or `min_s`.
    fn counts(&self, q: &Params) -> Answered<Response> {
        let (place, kind) = (self.place(q)?, q.choice("kind", &KINDS)?);
        let bucket = q.choice("bucket", &["hour", "day"])?;
        let (start, end) = self.interval(q, place, None)?;
        let ask = CountAsk { place, stream: None, kind, zone: None, min_s: None, start, end, bucket };
        self.history.counts(&ask)?;
        let (zone, min_s) = (self.zone(q, place)?, q.seconds("min_s", MOST_MIN_S)?);
        Ok(given(&self.history.counts(&CountAsk { zone, min_s, ..ask })?.raw))
    }

    // ---- live -------------------------------------------------------------------------------------------------------
    fn live(&self, q: &Params, last: Option<&str>) -> Answered<Events> {
        let (place, stream) = self.place_and_stream(q)?;
        let kinds = q.list("kinds", &MESSAGE_KINDS)?;
        q.whole("max_s", 900, 3600)?;
        let since = self.time(q, "since", place, stream)?;
        let no_id = || bad("Last-Event-ID", "Last-Event-ID is the id of a message of this stream");
        let last = last.map(|last| digits(last, 18).ok_or_else(no_id)).transpose()?;
        let at = stream.map(|stream| self.history.stream(stream)).transpose()?.and_then(|stream| stream.place);
        let owned = |text: Option<&str>| text.map(str::to_owned);
        let wants = Wants { place: owned(place), stream: owned(stream), kinds, at };
        Ok(Events::Live { wants, since, last, read: None, ready: VecDeque::new() })
    }

    fn export(&self, q: &Params) -> Answered<Response> {
        let (place, kinds) = (self.place(q)?, q.list("kinds", &LOGGED)?);
        let (start, end) = self.interval(q, place, None)?;
        let header = json!({
            "schema": SCHEMA,
            "unit": self.named(),
            "boot": self.boot,
            "time": self.newest().to_string(),
            "place": place,
            "from": start.map(|t| t.to_string()),
            "to": end.map(|t| t.to_string()),
            "kinds": kinds,
        });
        let wants = Wants { place: place.map(str::to_owned), stream: None, kinds, at: None };
        let mut lines = vec![header.to_string()];
        for message in &self.log {
            if wants.is(&message.kind, &message.data) && between(message.time, start, end) {
                let line = line(Some(message.id), Some(message.time), &message.kind, &message.data);
                lines.push(Json::from(line).to_line());
            }
        }
        let chunk = self.chunk;
        let body = AsyncStream::new(|out| async move {
            for line in lines {
                send(&out, format!("{line}\n").as_bytes(), chunk).await;
            }
            Ok(())
        });
        Ok(reply("application/x-ndjson", Body::of_pieces(body)))
    }

    // ---- parameters and pages ---------------------------------------------------------------------------------------
    fn place<'a>(&self, q: &'a Params) -> Answered<Option<&'a str>> {
        let places = self.history.places();
        q.choice("place", &places.iter().map(|p| p.id.as_str()).collect::<Vec<_>>())
    }

    fn stream<'a>(&self, q: &'a Params) -> Answered<Option<&'a str>> {
        let streams = self.history.streams();
        q.choice("stream", &streams.iter().map(|s| s.id.as_str()).collect::<Vec<_>>())
    }

    /// The place and the stream, which must fit each other.
    fn place_and_stream<'a>(&self, q: &'a Params) -> Answered<(Option<&'a str>, Option<&'a str>)> {
        let (place, stream) = (self.place(q)?, self.stream(q)?);
        if let (Some(place), Some(stream)) = (place, stream)
            && self.history.stream(stream)?.place.is_some_and(|its| its != place)
        {
            return Err(bad("stream", format!("stream '{stream}' is not at place '{place}'")));
        }
        Ok((place, stream))
    }

    /// One of the place's zones (of any place's, when none is named).
    fn zone<'a>(&self, q: &'a Params, place: Option<&str>) -> Answered<Option<&'a str>> {
        let mut places = self.history.places();
        places.retain(|p| place.is_none_or(|place| p.id == place));
        let zones: BTreeSet<&str> = places.iter().flat_map(|p| &p.zones).map(|z| z.id.as_str()).collect();
        q.choice("zone", &zones.into_iter().collect::<Vec<_>>())
    }

    fn time(&self, q: &Params, name: &str, place: Option<&str>, stream: Option<&str>) -> Answered<Option<DateTime>> {
        Ok(q.get(name).map(|text| self.history.time(text, name, place, stream)).transpose()?)
    }

    fn interval(&self, q: &Params, place: Option<&str>, stream: Option<&str>) -> Answered<Interval> {
        let (start, end) = (self.time(q, "from", place, stream)?, self.time(q, "to", place, stream)?);
        match (start, end) {
            (Some(start), Some(end)) if start > end => Err(bad("from", format!("from ({start}) is after to ({end})"))),
            _ => Ok((start, end)),
        }
    }

    /// Which page is asked for.
    fn page(
        &self,
        operation: &str,
        arg: Option<&str>,
        q: &Params,
        place: Option<&str>,
        stream: Option<&str>,
    ) -> Answered<PageAsk> {
        let given: BTreeMap<&str, &str> = q.iter().filter(|(name, _)| !matches!(*name, "cursor" | "limit")).collect();
        let of = json!([operation, arg, given]).to_string();
        let owned = |text: Option<&str>| text.map(str::to_owned);
        let about = (owned(place), owned(arg.or(stream)));
        let Some(cursor) = q.get("cursor") else {
            let (start, end) = self.interval(q, place, stream)?;
            return Ok(PageAsk { of, about, start, end, after: None });
        };
        let (bound, start, end, ms, id) =
            read_cursor(cursor).ok_or_else(|| bad("cursor", "this is not a cursor of this unit"))?;
        if bound != of {
            return Err(bad("cursor", "this cursor belongs to another query"));
        }
        let (start, end) = (start.map(DateTime::from_ms), end.map(DateTime::from_ms));
        Ok(PageAsk { of, about, start, end, after: Some((ms, id)) })
    }

    /// A page of rows in the order of their time and id (or the other way round).
    fn sorted_page(&self, page: &PageAsk, desc: bool, limit: usize, mut rows: Vec<Row>) -> Response {
        if desc {
            rows.reverse();
            rows.retain(|row| page.after.as_ref().is_none_or(|after| row.key() < (after.0, &after.1)));
        } else {
            rows.retain(|row| page.after.as_ref().is_none_or(|after| row.key() > (after.0, &after.1)));
        }
        let more = rows.len() > limit;
        rows.truncate(limit);
        let last = rows.last().filter(|_| more).map(|row| (row.ms, row.id.clone()));
        self.page_of(page, rows.into_iter().map(|row| row.data).collect(), last)
    }

    /// A page; its `from` and `to` are the times given, else the data's, and both the one given when all the data lies
    /// beyond it.
    fn page_of(&self, page: &PageAsk, items: Vec<Object>, last: Option<(i64, String)>) -> Response {
        let ms = |t: Option<DateTime>| t.map(DateTime::ms);
        let next = last.map(|(at, id)| cursor(&(page.of.clone(), ms(page.start), ms(page.end), at, id)));
        let bounds = self.history.bounds(page.about.0.as_deref(), page.about.1.as_deref()).ok();
        let (from, to) = (page.start.or(bounds.map(|bounds| bounds.0)), page.end.or(bounds.map(|bounds| bounds.1)));
        let one =
            from.zip(to).filter(|(from, to)| from > to).map(|(from, to)| if page.start.is_some() { from } else { to });
        let (from, to) = one.map_or((from, to), |one| (Some(one), Some(one)));
        let items: Vec<Json> = items.into_iter().map(Json::from).collect();
        data(&object([("items", items.into()), ("next", next.into()), ("from", from.into()), ("to", to.into())]))
    }
}

type Interval = (Option<DateTime>, Option<DateTime>);

/// The page that is asked for.
struct PageAsk {
    /// What its cursors belong to: the operation and all its parameters but the cursor and the page's length.
    of: String,
    /// The place and the stream it is about.
    about: (Option<String>, Option<String>),
    start: Option<DateTime>,
    end: Option<DateTime>,
    /// After which item it begins: its time and id.
    after: Option<(i64, String)>,
}

impl PageAsk {
    fn between(&self, t: DateTime) -> bool {
        between(t, self.start, self.end)
    }
}

/// Whether a time is in an interval. Both ends belong to it, but a midnight belongs to the day after.
fn between(t: DateTime, start: Option<DateTime>, end: Option<DateTime>) -> bool {
    start.is_none_or(|start| t >= start) && end.is_none_or(|end| t.ms() <= last_ms(end))
}

/// An item of a list, and what orders it.
struct Row {
    ms: i64,
    id: String,
    data: Object,
}

impl Row {
    fn key(&self) -> (i64, &String) {
        (self.ms, &self.id)
    }
}

/// What a cursor says: what it belongs to, the stretch of time, and the last item's time and id.
type CursorFacts = (String, Option<i64>, Option<i64>, i64, String);

fn cursor(facts: &CursorFacts) -> String {
    json!(facts).to_string().bytes().map(|byte| format!("{byte:02x}")).collect()
}

fn read_cursor(text: &str) -> Option<CursorFacts> {
    let pairs = text.as_bytes().chunks(2).map(|pair| std::str::from_utf8(pair).ok().filter(|pair| pair.len() == 2));
    let bytes: Option<Vec<u8>> = pairs.map(|pair| u8::from_str_radix(pair?, 16).ok()).collect();
    serde_json::from_slice(&bytes?).ok()
}

// ---- event streams --------------------------------------------------------------------------------------------------
/// What an event stream sends.
enum Events {
    /// The frames of a stream: first what the stream is, then those that come after it was opened.
    Frames { stream: String, about: Option<Object>, layers: Vec<String>, at: usize },
    /// Messages.
    Live { wants: Wants, since: Option<DateTime>, last: Option<i64>, read: Option<Read>, ready: VecDeque<Bytes> },
}

/// How far a stream of messages has read.
struct Read {
    /// The newest message when it began.
    head: i64,
    cursor: i64,
    nows: usize,
}

impl Events {
    /// The next event; an error when there is none.
    fn next(&mut self, fake: &FakeUnit) -> Result<Bytes> {
        loop {
            let what = match self {
                Events::Frames { stream, about, layers, at } => {
                    if let Some(event) = next_frame(&mut fake.unit(), stream, about, layers, at) {
                        return Ok(event);
                    }
                    format!("the live frames of {stream}")
                }
                Events::Live { wants, since, last, read, ready } => {
                    if let Some(event) = ready.pop_front() {
                        return Ok(event);
                    }
                    if read_on(&mut fake.unit(), wants, *since, *last, read, ready) {
                        continue;
                    }
                    "the live stream".to_owned()
                }
            };
            fake.wait_for_more(&what)?;
        }
    }
}

/// The next frame of a stream.
fn next_frame(
    unit: &mut Unit,
    stream: &str,
    about: &mut Option<Object>,
    layers: &[String],
    at: &mut usize,
) -> Option<Bytes> {
    let frames = unit.frames.entry(stream.to_owned()).or_default();
    if let Some(about) = about.take() {
        *at = frames.head;
        return Some(sse("stream", &about, None));
    }
    let frame = frames.items.get(*at)?;
    *at += 1;
    frames.head = frames.head.max(*at);
    Some(sse("frame", &with_layers(frame, layers), None))
}

/// Puts what is new into `ready`; false when nothing is.
fn read_on(
    unit: &mut Unit,
    wants: &Wants,
    since: Option<DateTime>,
    last: Option<i64>,
    read: &mut Option<Read>,
    ready: &mut VecDeque<Bytes>,
) -> bool {
    let Some(read) = read else {
        *read = Some(begin(unit, wants, since, last, ready));
        return true;
    };
    let new: Vec<&Logged> = unit.log.iter().filter(|message| message.id > read.cursor).collect();
    let anything = !new.is_empty() || read.nows < unit.nows.len();
    for message in new {
        read.cursor = message.id;
        let stored = since.filter(|_| last.is_none() && message.id <= read.head);
        if wants.is(&message.kind, &message.data) && stored.is_none_or(|since| message.time >= since) {
            ready.push_back(sse(&message.kind, &message.data, Some(message.id)));
        }
    }
    let nows = unit.nows[read.nows..].iter().filter(|now| wants.is("now", now));
    ready.extend(nows.map(|now| sse("now", now, None)));
    read.nows = unit.nows.len();
    anything || unit.advance()
}

/// The first events of a stream of messages: `hello`, maybe `gap`, and what is there now.
fn begin(unit: &Unit, wants: &Wants, since: Option<DateTime>, last: Option<i64>, ready: &mut VecDeque<Bytes>) -> Read {
    let head = unit.last_id;
    let from = since.or(last.map(|_| unit.newest()));
    ready.push_back(sse(
        "hello",
        &object([
            ("boot", unit.boot.as_str().into()),
            ("id", head.into()),
            ("time", unit.newest().into()),
            ("replayed_from", from.into()),
        ]),
        None,
    ));
    let mut cursor = head;
    let mut gap = None;
    match (last, since) {
        (Some(last), _) if last > head => gap = Some(Json::Null),
        (Some(last), _) => {
            gap = (last < unit.low).then(|| (unit.low - last).into());
            cursor = last.max(unit.low);
        }
        (None, Some(since)) => {
            gap = (unit.low > 0 && unit.log.first().is_none_or(|first| first.time > since)).then_some(Json::Null);
            cursor = unit.log.iter().find(|message| message.time >= since).map_or(head, |message| message.id - 1);
        }
        (None, None) => {}
    }
    ready.extend(gap.map(|missed| sse("gap", &object([("missed", missed)]), None)));
    for place in unit.history.places() {
        let now = unit.newest_now(&place.id, None);
        if now.get("time").is_some_and(|time| *time != Json::Null) && wants.is("now", &now) {
            ready.push_back(sse("now", &now, None));
        }
    }
    Read { head, cursor, nows: unit.nows.len() }
}

/// Which messages a stream of the unit is asked for.
struct Wants {
    place: Option<String>,
    stream: Option<String>,
    kinds: Vec<String>,
    /// The place of that stream.
    at: Option<String>,
}

impl Wants {
    fn is(&self, kind: &str, data: &Object) -> bool {
        let nothing = Object::default();
        let visit = data.get("visit").and_then(Json::object).unwrap_or(&nothing);
        let about = if kind == "visit" { visit } else { data };
        let text = |object: &Object, key: &str| object.get(key).and_then(Json::text).map(str::to_owned);
        let names = |object: &Object, key: &str| {
            let items = object.get(key).map_or(&[][..], Json::items);
            items.iter().filter_map(Json::object).any(|item| text(item, "stream") == self.stream)
        };
        if !self.kinds.iter().any(|wanted| wanted == kind)
            || (self.place.is_some() && text(about, "place") != self.place)
        {
            return false;
        }
        match kind {
            _ if self.stream.is_none() => true,
            "visit" => names(about, "cameras"),
            "alignment" => names(about, "streams"),
            "now" => text(about, "place") == self.at,
            "stream" => text(about, "id") == self.stream,
            _ => text(about, "stream") == self.stream,
        }
    }
}

// ---- small parts ----------------------------------------------------------------------------------------------------
/// The path and the query of an address.
fn target(url: &str) -> (&str, &str) {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = rest.find('/').map_or("/", |at| &rest[at..]);
    path.split_once('?').unwrap_or((path, ""))
}

/// An operation: its name, its path, its parameters.
type Operation = (&'static str, &'static str, &'static [&'static str]);

/// The operation of a path, and its arguments.
fn route(path: &str) -> Answered<(Operation, Vec<String>)> {
    let path = if path == BASE { "/" } else { path.strip_prefix(BASE).unwrap_or_default() };
    let parts: Vec<&str> = path.split('/').collect();
    for operation in OPERATIONS {
        let wanted: Vec<&str> = operation.1.split('/').collect();
        let fits = |(wanted, part): (&&str, &&str)| wanted == part || (wanted.starts_with('{') && !part.is_empty());
        if wanted.len() == parts.len() && wanted.iter().zip(&parts).all(fits) {
            let args = wanted.iter().zip(&parts).filter(|(wanted, _)| wanted.starts_with('{'));
            return Ok((operation, args.map(|(_, part)| decoded(part)).collect()));
        }
    }
    Err(Problem::new(404, "not_found", "there is nothing here"))
}

fn read_params(query: &str, operation: Operation) -> Answered<BTreeMap<String, String>> {
    let mut q = BTreeMap::new();
    for param in query.split('&').filter(|param| !param.is_empty()) {
        let (name, value) = param.split_once('=').unwrap_or((param, ""));
        let (name, value) = (decoded(&name.replace('+', " ")), decoded(&value.replace('+', " ")));
        if !operation.2.contains(&name.as_str()) {
            return Err(bad(&name, format!("unknown parameter '{name}'")));
        }
        if q.contains_key(&name) {
            return Err(bad(&name, format!("{name} is given more than once")));
        }
        if value.is_empty() {
            return Err(bad(&name, format!("{name} is empty")));
        }
        q.insert(name, value);
    }
    Ok(q)
}

/// Without percent-encoding.
fn decoded(text: &str) -> String {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((byte, after)) = rest.split_first() {
        let digits = after.get(..2).filter(|digits| *byte == b'%' && digits.iter().all(u8::is_ascii_hexdigit));
        let digits = digits.and_then(|digits| std::str::from_utf8(digits).ok());
        match digits.and_then(|digits| u8::from_str_radix(digits, 16).ok()) {
            Some(encoded) => {
                out.push(encoded);
                rest = &after[2..];
            }
            None => {
                out.push(*byte);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The parameters of a request.
struct Params(BTreeMap<String, String>);

impl Params {
    fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }

    fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(name, value)| (name.as_str(), value.as_str()))
    }

    fn choice(&self, name: &str, values: &[&str]) -> Answered<Option<&str>> {
        match self.get(name) {
            Some(value) if !values.contains(&value) => {
                Err(bad(name, format!("{name} is {}, not '{value}'", values.join(", "))))
            }
            value => Ok(value),
        }
    }

    fn list(&self, name: &str, values: &[&str]) -> Answered<Vec<String>> {
        let Some(text) = self.get(name) else { return Ok(values.iter().map(|value| (*value).to_owned()).collect()) };
        let given: Vec<&str> = text.split(',').collect();
        let times = |value: &str| given.iter().filter(|other| **other == value).count();
        if given.iter().any(|value| !values.contains(value) || times(value) > 1) {
            return Err(bad(name, format!("{name} takes {}, not '{text}'", values.join(", "))));
        }
        Ok(given.into_iter().map(str::to_owned).collect())
    }

    fn layers(&self) -> Answered<Vec<String>> {
        if self.get("layers").is_none() {
            return Ok(vec!["clean".to_owned()]);
        }
        self.list("layers", &["clean", "raw"])
    }

    /// Whether the newest come first, then how many at most; checked in that order.
    fn order_and_limit(&self) -> Answered<(bool, usize)> {
        let desc = self.choice("order", &["asc", "desc"])? == Some("desc");
        Ok((desc, self.whole("limit", 50, PAGE)?))
    }

    fn whole(&self, name: &str, default: usize, most: usize) -> Answered<usize> {
        let Some(text) = self.get(name) else { return Ok(default) };
        let number = digits(text, 9).map(|number| number as usize).filter(|number| (1..=most).contains(number));
        number.ok_or_else(|| bad(name, format!("{name} is a whole number from 1 to {most}, not '{text}'")))
    }

    /// Seconds as the unit reads them: 1 to 9 digits, maybe a point and 1 to 20 more, up to `most`.
    fn seconds(&self, name: &str, most: f64) -> Answered<Option<f64>> {
        let Some(text) = self.get(name) else { return Ok(None) };
        let (whole, decimals) = text.split_once('.').unwrap_or((text, "0"));
        let number: Option<f64> =
            (all_digits(whole, 9) && all_digits(decimals, 20)).then(|| text.parse().ok()).flatten();
        let words = || format!("{name} is a number of seconds from 0 to {}, not '{text}'", shortest(most));
        number.filter(|number| *number <= most).map(Some).ok_or_else(|| bad(name, words()))
    }
}

/// A number as Python's `{:g}` writes it, as the unit does: `1e+08`, `86400`.
fn shortest(number: f64) -> String {
    if number < 1e6 {
        return number.to_string();
    }
    let power = number.log10().floor();
    format!("{}e+{:02}", number / 10f64.powf(power), power as i32)
}

/// Whether this can be the id of a visit: up to 96 letters, digits, and `_ . : @ -`, the first one a letter or a digit.
fn is_visit_id(text: &str) -> bool {
    let fine = |byte: u8| byte.is_ascii_alphanumeric() || b"_.:@-".contains(&byte);
    text.len() <= 96 && text.bytes().all(fine) && text.starts_with(|c: char| c.is_ascii_alphanumeric())
}

/// Whether a text is 1 to `most` digits.
fn all_digits(text: &str, most: usize) -> bool {
    (1..=most).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// A number of 1 to `most` digits.
fn digits(text: &str, most: usize) -> Option<i64> {
    if all_digits(text, most) { text.parse().ok() } else { None }
}

fn with_layers(frame: &Object, layers: &[String]) -> Object {
    if layers.iter().any(|layer| layer == "raw") {
        let raw = frame.get("raw").cloned().unwrap_or(Json::Null);
        return frame.with([("raw", raw)]);
    }
    frame.without("raw")
}

fn time_of(point: &Object) -> Option<DateTime> {
    DateTime::parse(point.get("time")?.text()?)
}

/// A path nobody measured: a straight line of two points.
fn straight(visit: &Visit) -> Vec<Object> {
    let cameras: Vec<&str> = visit.cameras.iter().map(|c| c.stream.as_str()).collect();
    let ends = [(visit.start, 0.0), (visit.end.unwrap_or(visit.start), 1.0)];
    let point = |(time, x): (DateTime, f64)| {
        object([
            ("time", time.into()),
            ("x", x.into()),
            ("y", 0.0.into()),
            ("heading_deg", 0.0.into()),
            ("speed_mps", Json::Null),
            ("cameras", cameras.clone().into()),
            ("mode", "observed".into()),
        ])
    };
    ends.map(point).to_vec()
}

fn open_api() -> Response {
    let path = |(operation, path, _): Operation| (path.to_owned(), json!({"get": {"operationId": operation}}));
    let paths: Map<String, Value> = OPERATIONS.into_iter().map(path).collect();
    let info = json!({"title": "pDigger Outdoors, yard unit API", "version": "3.0.0"});
    data(&json!({"openapi": "3.1.0", "info": info, "paths": paths}))
}

fn sse(event: &str, data: &Object, id: Option<i64>) -> Bytes {
    let number = id.map(|id| format!("id: {id}\n")).unwrap_or_default();
    format!("{number}event: {event}\ndata: {}\n\n", Json::from(data.clone()).to_line()).into()
}

fn reply(kind: &str, body: Body) -> Response {
    Response::new(200, [("Content-Type", kind)].into_iter().collect(), body)
}

/// A reply with JSON.
fn data(data: &impl serde::Serialize) -> Response {
    reply("application/json", Body::of_bytes(serde_json::to_vec(data).unwrap_or_default()))
}

/// A reply with a model as it was given.
fn given(raw: &Raw) -> Response {
    data(&raw.0)
}

/// A reply with a list of models.
fn list<'a>(items: impl Iterator<Item = &'a Raw>) -> Response {
    let items: Vec<Json> = items.map(|raw| raw.0.clone().into()).collect();
    data(&object([("items", items.into())]))
}
