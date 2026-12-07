//! The shapes of the unit's API as typed objects (SDK-DESIGN.md, 3.1).
//!
//! Reading is lenient: a field that is missing, null or of another type reads as `None` (or as an empty list), and an
//! object that lacks one of the few fields it cannot do without is a `decode` error. Every object keeps the JSON it was
//! read from, unknown fields included; `to_value()` gives a copy of it.
//!
//! The API's `from` and `to` are `start` and `end` here.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde_json::Value;

use crate::error::{OutdoorsError, Result};
use crate::json::{Json, Object, Reader, numbers};
use crate::text::{self, Names};
use crate::times::DateTime;

/// The JSON object a model was read from. Models are equal when what was read is equal.
#[derive(Clone, Default)]
pub(crate) struct Raw(pub(crate) Object);

impl PartialEq for Raw {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl fmt::Debug for Raw {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("..")
    }
}

/// What zones and gates are called, which a model keeps to describe itself. Models are equal whatever it says.
#[derive(Clone, Debug)]
pub(crate) struct Named(pub(crate) Arc<Names>);

impl PartialEq for Named {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// A model: its fields, and how each is read.
macro_rules! model {
    ($(#[$doc:meta])* $name:ident($r:ident) {
        $($(#[$field_doc:meta])* $field:ident: $type:ty = $read:expr,)*
    }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq)]
        #[non_exhaustive]
        pub struct $name {
            $($(#[$field_doc])* pub $field: $type,)*
            pub(crate) raw: Raw,
        }

        impl $name {
            pub(crate) fn read(data: &Json) -> Result<Self> {
                let $r = Reader::new(data, stringify!($name))?;
                Ok(Self { $($field: $read,)* raw: Raw($r.o) })
            }

            /// Reads it from JSON as the API sends it.
            pub fn from_value(value: &serde_json::Value) -> Result<Self> {
                Self::read(&Json::from(value))
            }

            /// A copy of the JSON object as the unit sent it.
            pub fn to_value(&self) -> serde_json::Value {
                self.raw.0.to_value()
            }
        }
    };
}

pub(crate) use model;

// ---- small parts ----------------------------------------------------------------------------------------------------
model! {
    /// The neural network that reads the pictures.
    ModelInfo(r) {
        /// Its name.
        name: Option<String> = r.text("name"),
        /// Its version.
        version: Option<String> = r.text("version"),
    }
}

model! {
    /// Where a stream's times come from.
    Clock(r) {
        /// Where from, in a word.
        source: Option<String> = r.text("source"),
        /// `false`: the times are nominal (a recording whose true start time is not known).
        verified: Option<bool> = r.flag("verified"),
    }
}

model! {
    /// How well a place's cameras are tied together, in short.
    AlignmentBrief(r) {
        /// As [`Alignment::state`].
        state: Option<String> = r.text("state"),
        /// The unit's own words.
        text: Option<String> = r.text("text"),
    }
}

model! {
    /// What a vehicle carries in the bed, as seen.
    Load(r) {
        /// `loaded`, `empty`, `covered` (under a sheet), `hidden` (out of sight), or none (not established).
        state: Option<String> = r.text("state"),
        /// How full, in percent: lowest and highest.
        band: Option<[f64; 2]> = r.nums("band"),
        /// How sure the unit is, 0 to 1.
        sure: Option<f64> = r.num("sure"),
        /// The unit's own words.
        text: Option<String> = r.text("text"),
        /// Of a rig of two trailers whose load is established: each trailer's load, front first; else empty.
        per_trailer: Vec<TrailerLoad> = r.many("per_trailer", TrailerLoad::read),
    }
}

model! {
    /// The load of one trailer of a rig of two ([`Load::per_trailer`]).
    TrailerLoad(r) {
        /// `front` or `rear`.
        position: String = r.need_text("position")?,
        /// `loaded`, `empty`, `covered`, `hidden` (out of sight), or none (not established).
        state: Option<String> = r.text("state"),
        /// How full, in percent: lowest and highest.
        band: Option<[f64; 2]> = r.nums("band"),
        /// The unit's own words, such as `loaded, about 75-100 % full`.
        text: Option<String> = r.text("text"),
    }
}

model! {
    /// What kind of cargo it is, and how many block trays when it is those.
    Cargo(r) {
        /// `block_trays`, `bulk`, `empty_bed`, `covered`, `closed_body`, `other_cargo` or `no_cargo_area`.
        kind: Option<String> = r.text("kind"),
        /// How many.
        count: Option<i64> = r.whole("count"),
        /// Whether the count is settled for the visit.
        fixed: bool = r.flag("fixed").unwrap_or(false),
        /// The unit's own words.
        text: Option<String> = r.text("text"),
    }
}

// ---- streams and places ---------------------------------------------------------------------------------------------
model! {
    /// One camera's view over time: a live camera, or a recording gathered earlier.
    Stream(r) {
        /// Its id, such as `cam-a`.
        id: String = r.need_text("id")?,
        /// What it is called.
        name: Option<String> = r.text("name"),
        /// The place it sees.
        place: Option<String> = r.text("place"),
        /// `camera` or `recording`.
        kind: Option<String> = r.text("kind"),
        /// `live`, `connecting`, `no_signal`, `offline`, `idle`, `replaying` or `stored`.
        state: Option<String> = r.text("state"),
        /// Since when.
        state_since: Option<DateTime> = r.time("state_since"),
        /// Frames a second, measured over the last 10 s.
        fps: Option<f64> = r.num("fps"),
        /// The width of its pictures.
        width: Option<i64> = r.whole("width"),
        /// The height of its pictures.
        height: Option<i64> = r.whole("height"),
        /// The first data there is (the API's `from`).
        start: Option<DateTime> = r.time("from"),
        /// The newest data there is (the API's `to`).
        end: Option<DateTime> = r.time("to"),
        /// How long its data is.
        duration_s: Option<f64> = r.num("duration_s"),
        /// Where its times come from.
        clock: Option<Clock> = r.one("clock", Clock::read)?,
        /// Whether the camera's place in the yard was measured.
        calibrated: Option<bool> = r.flag("calibrated"),
        /// Whether there are pictures of it.
        picture: bool = r.flag("picture").unwrap_or(false),
        /// How many visits it saw.
        visits: Option<i64> = r.whole("visits"),
        /// The name of the neural network that reads its pictures.
        model: Option<String> = model_name(&r)?,
    }
}

impl Stream {
    /// One line of plain English.
    pub fn describe(&self) -> String {
        text::describe_stream(self)
    }
}

model! {
    /// A marked area of a place, such as the scale.
    Zone(r) {
        /// Its id.
        id: String = r.need_text("id")?,
        /// What it is called.
        name: Option<String> = r.text("name"),
        /// Its corners, in the place's coordinates.
        polygon: Vec<[f64; 2]> = points(&r, "polygon"),
    }
}

model! {
    /// A marked line of a place, such as a barrier.
    Gate(r) {
        /// Its id.
        id: String = r.need_text("id")?,
        /// What it is called.
        name: Option<String> = r.text("name"),
        /// Its ends, in the place's coordinates.
        line: Vec<[f64; 2]> = points(&r, "line"),
    }
}

model! {
    /// Where a camera stands and where it looks, in the place's coordinates.
    PlaceCamera(r) {
        /// Its stream.
        stream: String = r.need_text("stream")?,
        /// Where it stands.
        x: Option<f64> = r.num("x"),
        /// Where it stands.
        y: Option<f64> = r.num("y"),
        /// How high it hangs.
        height: Option<f64> = r.num("height"),
        /// How wide it sees, in degrees.
        fov_deg: Option<f64> = r.num("fov_deg"),
        /// The direction it looks, in degrees.
        looks_deg: Option<f64> = r.num("looks_deg"),
    }
}

model! {
    /// One location of the yard, seen by one or more streams.
    Place(r) {
        /// Its id, such as `weighbridge`.
        id: String = r.need_text("id")?,
        /// What it is called.
        name: Option<String> = r.text("name"),
        /// `m`, `relative`, or none.
        units: Option<String> = r.text("units"),
        /// The ids of its streams.
        streams: Vec<String> = r.texts("streams"),
        /// Whether a stream of it is live.
        live: Option<bool> = r.flag("live"),
        /// The first data there is.
        start: Option<DateTime> = r.time("from"),
        /// The newest data there is.
        end: Option<DateTime> = r.time("to"),
        /// Its marked areas.
        zones: Vec<Zone> = r.many("zones", Zone::read),
        /// Its marked lines.
        gates: Vec<Gate> = r.many("gates", Gate::read),
        /// Where its cameras stand.
        cameras: Vec<PlaceCamera> = r.many("cameras", PlaceCamera::read),
        /// How well its cameras are tied together.
        alignment: Option<AlignmentBrief> = r.one("alignment", AlignmentBrief::read)?,
    }
}

impl Place {
    /// One line of plain English.
    pub fn describe(&self) -> String {
        text::describe_place(self)
    }
}

// ---- now ------------------------------------------------------------------------------------------------------------
model! {
    /// A vehicle or a person at a place (the API's `Object`).
    YardObject(r) {
        /// Its id.
        id: String = r.need_text("id")?,
        /// The visit it belongs to.
        visit: Option<String> = r.text("visit"),
        /// `vehicle` or `person`.
        kind: Option<String> = r.text("kind"),
        /// Its type, such as `semi_trailer`.
        type_: Option<String> = r.text("type"),
        /// The type in words.
        label: Option<String> = r.text("label"),
        /// How sure the type is, 0 to 1.
        type_sure: Option<f64> = r.num("type_sure"),
        /// What it looks like, in words.
        description: Option<String> = r.text("description"),
        /// Where it is, in the place's coordinates. Both as a pair: [`YardObject::position`].
        x: Option<f64> = r.sub("position").num("x"),
        /// Where it is, in the place's coordinates.
        y: Option<f64> = r.sub("position").num("y"),
        /// Where it points, in degrees.
        heading_deg: Option<f64> = r.num("heading_deg"),
        /// Length, width, height.
        size_m: Option<[f64; 3]> = r.nums("size_m"),
        /// How fast it moves.
        speed_mps: Option<f64> = r.num("speed_mps"),
        /// `moving`, `standing` or `unknown`.
        state: Option<String> = r.text("state"),
        /// When its present state (moving, standing) began.
        since: Option<DateTime> = r.time("since"),
        /// When it was last seen.
        seen: Option<DateTime> = r.time("seen"),
        /// The streams that see it now.
        cameras: Vec<String> = r.texts("cameras"),
        /// What each stream calls it.
        tracks: BTreeMap<String, String> = tracks(&r),
        /// Its box in each stream's picture: left, top, right, bottom, as shares of the picture (0 to 1).
        boxes: BTreeMap<String, [f64; 4]> = boxes(&r),
        /// The zones it is in.
        zones: Vec<String> = r.texts("zones"),
        /// Its load.
        load: Option<Load> = r.one("load", Load::read)?,
        /// Its cargo.
        cargo: Option<Cargo> = r.one("cargo", Cargo::read)?,
    }
}

impl YardObject {
    /// Where it is, as a pair (x, y); none when that is not known.
    pub fn position(&self) -> Option<(f64, f64)> {
        self.x.zip(self.y)
    }
}

/// What is at a place at one time.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Now {
    /// The place.
    pub place: String,
    /// The time; none when the place has no data yet.
    pub time: Option<DateTime>,
    /// `false`: what the history holds for that time.
    pub live: bool,
    /// How old a live picture of the place is.
    pub age_s: Option<f64>,
    /// How many vehicles.
    pub vehicles: i64,
    /// How many people.
    pub people: i64,
    /// Everything that is there.
    pub objects: Vec<YardObject>,
    /// How well the place's cameras are tied together.
    pub alignment: Option<AlignmentBrief>,
    pub(crate) names: Named,
    pub(crate) raw: Raw,
}

impl Now {
    pub(crate) fn read(data: &Json, names: &Arc<Names>) -> Result<Self> {
        let r = Reader::new(data, "Now")?;
        let objects = r.many("objects", YardObject::read);
        Ok(Self {
            place: r.need_text("place")?,
            time: r.time("time"),
            live: r.flag("live").unwrap_or(false),
            age_s: r.num("age_s"),
            vehicles: r.whole("vehicles").unwrap_or_else(|| count_kind(&objects, "vehicle")),
            people: r.whole("people").unwrap_or_else(|| count_kind(&objects, "person")),
            objects,
            alignment: r.one("alignment", AlignmentBrief::read)?,
            names: Named(Arc::clone(names)),
            raw: Raw(r.o),
        })
    }

    /// Reads it from JSON as the API sends it.
    pub fn from_value(value: &Value) -> Result<Self> {
        Self::read(&Json::from(value), &Names::none())
    }

    /// The JSON object as the unit sent it. Of a narrowed one, with the objects that are left.
    pub fn to_value(&self) -> Value {
        self.raw.0.to_value()
    }

    /// Plain English: a line for the place and one for everything there.
    pub fn describe(&self) -> String {
        text::describe_now(self, &self.names.0)
    }
}

/// How many objects of a kind there are.
pub(crate) fn count_kind(objects: &[YardObject], kind: &str) -> i64 {
    objects.iter().filter(|o| o.kind.as_deref() == Some(kind)).count() as i64
}

// ---- visits ---------------------------------------------------------------------------------------------------------
model! {
    /// The colours of a vehicle.
    Colors(r) {
        /// Of the cab.
        cab: Option<String> = r.text("cab"),
        /// Of the body.
        body: Option<String> = r.text("body"),
    }
}

model! {
    /// How something came or left: when, and whether that was seen.
    Sighting(r) {
        /// When.
        time: Option<DateTime> = r.time("time"),
        /// Whether it was seen coming (or leaving) at an edge of a view.
        seen: Option<bool> = r.flag("seen"),
        /// At which edge.
        edge: Option<String> = r.text("edge"),
        /// By which stream.
        stream: Option<String> = r.text("stream"),
        /// With which load.
        load: Option<Load> = r.one("load", Load::read)?,
    }
}

model! {
    /// A stretch of standing still.
    Stop(r) {
        /// Its beginning.
        start: DateTime = r.need_time("start")?,
        /// Its end; none while it goes on.
        end: Option<DateTime> = r.time("end"),
        /// How long it is.
        duration_s: Option<f64> = duration(&r),
        /// The zone it was in.
        zone: Option<String> = r.text("zone"),
    }
}

model! {
    /// A stretch inside a zone.
    ZoneStay(r) {
        /// The zone.
        zone: String = r.need_text("zone")?,
        /// Its beginning.
        start: DateTime = r.need_time("start")?,
        /// Its end; none while it goes on.
        end: Option<DateTime> = r.time("end"),
        /// How long it is.
        duration_s: Option<f64> = duration(&r),
        /// Whether the whole vehicle was inside.
        whole: Option<bool> = r.flag("whole"),
    }
}

model! {
    /// A line that was crossed.
    GateCrossing(r) {
        /// When.
        time: DateTime = r.need_time("time")?,
        /// The place's gate; none: the line drawn in a camera's own picture.
        gate: Option<String> = r.text("gate"),
        /// `left_to_right` or `right_to_left`.
        direction: Option<String> = r.text("direction"),
    }
}

model! {
    /// One camera's part in a visit.
    CameraView(r) {
        /// Its stream.
        stream: String = r.need_text("stream")?,
        /// When it first saw it.
        start: Option<DateTime> = r.time("start"),
        /// When it last saw it.
        end: Option<DateTime> = r.time("end"),
        /// What it called it.
        tracks: Vec<String> = r.texts("tracks"),
        /// The share of the visit this camera saw, 0 to 1.
        share: Option<f64> = r.num("share"),
    }
}

model! {
    /// Something about a visit that is not sure, or a note about it.
    Doubt(r) {
        /// What, as a code.
        code: String = r.need_text("code")?,
        /// What, in words.
        text: Option<String> = r.text("text"),
    }
}

model! {
    /// What a person wears and does.
    Person(r) {
        /// Whether a high-visibility vest is worn; none when that is not known.
        hi_vis: Option<bool> = worn(&r, "hi_vis"),
        /// Whether a hard hat is worn; none when that is not known.
        hard_hat: Option<bool> = worn(&r, "hard_hat"),
        /// How it stands or sits.
        posture: Option<String> = r.text("posture"),
    }
}

model! {
    /// One vehicle's or person's stay at a place, from first to last seen.
    Visit(r) {
        /// Its id, such as `weighbridge-V000017`.
        id: String = r.need_text("id")?,
        /// The place.
        place: Option<String> = r.text("place"),
        /// `vehicle` or `person`.
        kind: Option<String> = r.text("kind"),
        /// `open`, `closed` or `merged` (it turned out to be part of [`Visit::merged_into`]).
        state: String = r.need_text("state")?,
        /// The visit it is part of.
        merged_into: Option<String> = r.text("merged_into"),
        /// Its beginning.
        start: DateTime = r.need_time("start")?,
        /// Its end.
        end: Option<DateTime> = r.time("end"),
        /// How long it is (so far).
        duration_s: Option<f64> = duration(&r),
        /// Its type, such as `semi_trailer`.
        type_: Option<String> = r.text("type"),
        /// The type in words.
        label: Option<String> = r.text("label"),
        /// How sure the type is, 0 to 1.
        type_sure: Option<f64> = r.num("type_sure"),
        /// What it looks like, in words.
        description: Option<String> = r.text("description"),
        /// Its colours.
        colors: Option<Colors> = r.one("colors", Colors::read)?,
        /// How many trailers.
        trailers: Option<i64> = r.whole("trailers"),
        /// How it came.
        arrived: Option<Sighting> = r.one("arrived", Sighting::read)?,
        /// How it left.
        left: Option<Sighting> = r.one("left", Sighting::read)?,
        /// Its load.
        load: Option<Load> = r.one("load", Load::read)?,
        /// What happened to the load here: `loaded_here`, `unloaded_here`, `none`, or none (not known).
        load_change: Option<String> = r.text("load_change"),
        /// Its cargo.
        cargo: Option<Cargo> = r.one("cargo", Cargo::read)?,
        /// Where and when it stood still.
        stops: Vec<Stop> = r.many("stops", Stop::read),
        /// When it was in which zone.
        zones: Vec<ZoneStay> = r.many("zones", ZoneStay::read),
        /// The lines it crossed.
        gates: Vec<GateCrossing> = r.many("gates", GateCrossing::read),
        /// The cameras that saw it.
        cameras: Vec<CameraView> = r.many("cameras", CameraView::read),
        /// The length of its way.
        path_m: Option<f64> = r.num("path_m"),
        /// Its highest speed.
        top_speed_mps: Option<f64> = r.num("top_speed_mps"),
        /// Closed, and nothing in doubt (notes do not count).
        complete: bool = r.flag("complete").unwrap_or_else(|| nothing_in_doubt(&r)),
        /// What is not sure about it. (`one_camera`, `stitched`, `merged`, `pieces` and `camera_id_reused` count as notes.)
        doubts: Vec<Doubt> = r.many("doubts", Doubt::read),
        /// What else to know about it.
        notes: Vec<Doubt> = r.many("notes", Doubt::read),
        /// Of a person: what it wears and does.
        person: Option<Person> = r.one("person", Person::read)?,
        /// `unit`, or `precomputed` (imported from a day analysed earlier).
        source: Option<String> = r.text("source"),
        /// The name of the neural network that read the pictures.
        model: Option<String> = model_name(&r)?,
        /// Whether there are pictures of it.
        picture: bool = r.flag("picture").unwrap_or(false),
        /// Goes up with every change of the visit.
        rev: Option<i64> = r.whole("rev"),
    }
}

impl Visit {
    /// Plain English, with the ids of zones and gates: a line for the visit, then what happened in it.
    pub fn describe(&self) -> String {
        text::describe_visit(self, &Names::default())
    }
}

/// Something that happened at a time.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Event {
    /// When.
    pub time: DateTime,
    /// `arrived`, `left`, `moving`, `stopped`, `reversing`, `entered`, `exited`, `crossed`, `load`, `type`, `cargo`,
    /// `stream_up`, `stream_down`, `aligned` or `alignment_weak`.
    pub kind: String,
    /// Its id.
    pub id: Option<String>,
    /// Where.
    pub place: Option<String>,
    /// The visit it belongs to.
    pub visit: Option<String>,
    /// The object it happened to.
    pub object: Option<String>,
    /// The zone it happened in.
    pub zone: Option<String>,
    /// The gate that was crossed.
    pub gate: Option<String>,
    /// The stream that saw it.
    pub stream: Option<String>,
    /// The unit's own words.
    pub text: Option<String>,
    /// Of `arrived` and `left`: whether it was seen coming (or leaving) at an edge of a view.
    pub seen: Option<bool>,
    /// Of `left` the stay, of `exited` the time in the zone, of `moving` the stop that ended.
    pub duration_s: Option<f64>,
    /// Of `crossed`.
    pub direction: Option<String>,
    /// Of `type`.
    pub type_: Option<String>,
    /// Of `load`: the load that was made out.
    pub load: Option<Load>,
    /// Of `load`: `loaded_here` or `unloaded_here`.
    pub load_change: Option<String>,
    /// Of `cargo`.
    pub cargo: Option<Cargo>,
    /// Of `aligned` and `alignment_weak`: the alignment's state.
    pub state: Option<String>,
    /// Of `stream_up` and `stream_down`: why, in words.
    pub reason: Option<String>,
    data: Raw,
    names: Named,
    pub(crate) raw: Raw,
}

impl Event {
    pub(crate) fn read(data: &Json, names: &Arc<Names>) -> Result<Self> {
        let r = Reader::new(data, "Event")?;
        let more = r.sub("data");
        let kind = r.need_text("kind")?;
        Ok(Self {
            time: r.need_time("time")?,
            id: r.whole("id").map(|id| id.to_string()).or_else(|| r.text("id")),
            place: r.text("place"),
            visit: r.text("visit"),
            object: r.text("object"),
            zone: r.text("zone"),
            gate: r.text("gate"),
            stream: r.text("stream"),
            text: r.text("text"),
            seen: more.flag("seen"),
            duration_s: more.num(if kind == "moving" { "stopped_s" } else { "duration_s" }),
            direction: more.text("direction"),
            type_: more.text("type"),
            load: more.one("load", Load::read)?,
            load_change: more.text("load_change"),
            cargo: more.one("cargo", Cargo::read)?,
            state: more.text("state"),
            reason: more.text("reason"),
            kind,
            data: Raw(more.o),
            names: Named(Arc::clone(names)),
            raw: Raw(r.o),
        })
    }

    /// Reads it from JSON as the API sends it.
    pub fn from_value(value: &Value) -> Result<Self> {
        Self::read(&Json::from(value), &Names::none())
    }

    /// A copy of the JSON object as the unit sent it.
    pub fn to_value(&self) -> Value {
        self.raw.0.to_value()
    }

    /// What belongs to the kind, as the unit sent it; the fields above are read from it.
    pub fn data(&self) -> Value {
        self.data.0.to_value()
    }

    /// One line of plain English.
    pub fn describe(&self) -> String {
        text::describe_event(self, &self.names.0)
    }
}

model! {
    /// Where a visit's object was at a time.
    Point(r) {
        /// When.
        time: DateTime = r.need_time("time")?,
        /// Where, in the place's coordinates.
        x: Option<f64> = r.num("x"),
        /// Where, in the place's coordinates.
        y: Option<f64> = r.num("y"),
        /// Where it pointed, in degrees.
        heading_deg: Option<f64> = r.num("heading_deg"),
        /// How fast it moved.
        speed_mps: Option<f64> = r.num("speed_mps"),
        /// The streams that saw it.
        cameras: Vec<String> = r.texts("cameras"),
        /// `observed`, or `held` (nobody saw it in that moment).
        mode: Option<String> = r.text("mode"),
    }
}

model! {
    /// The way a visit's object took.
    Path(r) {
        /// The visit.
        visit: String = r.need_text("visit")?,
        /// `m`, or what else the coordinates are in.
        units: Option<String> = r.text("units"),
        /// Where it was, in the order of time.
        points: Vec<Point> = r.many("points", Point::read),
    }
}

// ---- alignment ------------------------------------------------------------------------------------------------------
model! {
    /// How far apart two cameras place the same objects.
    Disagreement(r) {
        /// The middle value before the correction.
        before: Option<f64> = r.num("before"),
        /// The middle value after the correction.
        after: Option<f64> = r.num("after"),
        /// The distance nine in ten stay under.
        p90: Option<f64> = r.num("p90"),
    }
}

model! {
    /// How one stream is tied to the place.
    AlignmentStream(r) {
        /// The stream.
        stream: String = r.need_text("stream")?,
        /// `reference` or `member`.
        role: Option<String> = r.text("role"),
        /// As [`Alignment::state`].
        state: Option<String> = r.text("state"),
        /// `calibrated`, `learned` or none.
        method: Option<String> = r.text("method"),
        /// Why it is not aligned, as a code.
        reason: Option<String> = r.text("reason"),
        /// What its clock is ahead.
        clock_offset_s: Option<f64> = r.num("clock_offset_s"),
        /// `fixed`, `measured` or `not_identifiable`.
        clock_state: Option<String> = r.text("clock_state"),
        /// What its distances are multiplied with.
        range_scale: Option<f64> = r.num("range_scale"),
        /// What it is moved by.
        shift_m: Option<[f64; 2]> = r.nums("shift_m"),
        /// What it is turned by, in degrees.
        rotation_deg: Option<f64> = r.num("rotation_deg"),
        /// How far apart it places what others see too (the API's `disagreement_m`).
        disagreement: Option<Disagreement> = r.one("disagreement_m", Disagreement::read)?,
        /// How many objects it saw together with another camera.
        shared_objects: Option<i64> = r.whole("shared_objects"),
        /// For how long.
        shared_s: Option<f64> = r.num("shared_s"),
    }
}

model! {
    /// How well two streams agree.
    AlignmentPair(r) {
        /// One stream.
        a: String = r.need_text("a")?,
        /// The other one.
        b: String = r.need_text("b")?,
        /// How many objects both saw.
        shared_objects: Option<i64> = r.whole("shared_objects"),
        /// For how long.
        shared_s: Option<f64> = r.num("shared_s"),
        /// The middle distance between where they place the same object.
        median_m: Option<f64> = r.num("median_m"),
        /// The distance nine in ten stay under.
        p90_m: Option<f64> = r.num("p90_m"),
        /// As [`Alignment::state`].
        state: Option<String> = r.text("state"),
    }
}

model! {
    /// How a place's streams are tied together in time and space.
    Alignment(r) {
        /// The place.
        place: String = r.need_text("place")?,
        /// `single`, `learning`, `aligned`, `weak`, `failed` or `off`.
        state: String = r.need_text("state")?,
        /// The stream the others are measured against.
        reference: Option<String> = r.text("reference"),
        /// `m`, `relative`, or none.
        units: Option<String> = r.text("units"),
        /// When it last changed.
        updated: Option<DateTime> = r.time("updated"),
        /// The unit's own words.
        text: Option<String> = r.text("text"),
        /// Every stream of the place.
        streams: Vec<AlignmentStream> = r.many("streams", AlignmentStream::read),
        /// Every two streams that see the same.
        pairs: Vec<AlignmentPair> = r.many("pairs", AlignmentPair::read),
    }
}

impl Alignment {
    /// Plain English: a line for the place and one for every camera tied to its reference.
    pub fn describe(&self) -> String {
        text::describe_alignment(self)
    }
}

// ---- frames ---------------------------------------------------------------------------------------------------------
model! {
    /// One object as one stream sees it in one frame.
    FrameObject(r) {
        /// What the stream calls it.
        id: String = r.need_text("id")?,
        /// The id of the place's object it belongs to.
        object: Option<String> = r.text("object"),
        /// `vehicle` or `person`.
        kind: Option<String> = r.text("kind"),
        /// Its type, such as `semi_trailer`.
        type_: Option<String> = r.text("type"),
        /// The type in words.
        label: Option<String> = r.text("label"),
        /// Left, top, right, bottom, as shares of the picture (0 to 1).
        box_: Option<[f64; 4]> = r.nums("box"),
        /// How the box was found, in a word.
        mode: Option<String> = r.text("mode"),
        /// How sure the detection is, 0 to 1.
        score: Option<f64> = r.num("score"),
        /// Where it is, in the place's coordinates. Both as a pair: [`FrameObject::position`].
        x: Option<f64> = r.sub("position").num("x"),
        /// Where it is, in the place's coordinates.
        y: Option<f64> = r.sub("position").num("y"),
        /// Where it points, in degrees.
        heading_deg: Option<f64> = r.num("heading_deg"),
        /// Length, width, height.
        size_m: Option<[f64; 3]> = r.nums("size_m"),
        /// What it does, in a word.
        action: Option<String> = r.text("action"),
    }
}

impl FrameObject {
    /// Where it is, as a pair (x, y); none when that is not known.
    pub fn position(&self) -> Option<(f64, f64)> {
        self.x.zip(self.y)
    }

    /// What the model itself says about the load, as it was sent (not the [`Load`] of a visit).
    pub fn load(&self) -> Option<Value> {
        self.raw.0.get("load")?.object().map(Object::to_value)
    }
}

model! {
    /// One interpreted picture of one stream.
    Frame(r) {
        /// The stream.
        stream: String = r.need_text("stream")?,
        /// The frame's number.
        g: i64 = r.need_whole("g")?,
        /// The stream's unbroken stretch it belongs to (0 when the unit does not say).
        run: i64 = r.whole("run").unwrap_or(0),
        /// When it was taken.
        time: DateTime = r.need_time("time")?,
        /// Seconds from the stream's start.
        t: Option<f64> = r.num("t"),
        /// Everything the stream sees.
        objects: Vec<FrameObject> = r.many("objects", FrameObject::read),
    }
}

impl Frame {
    /// The model's raw packet (the API's `raw`), when it was asked for.
    pub fn packet(&self) -> Option<Value> {
        self.raw.0.get("raw")?.object().map(Object::to_value)
    }
}

// ---- counts ---------------------------------------------------------------------------------------------------------
model! {
    /// What came and left in a stretch of time.
    CountBucket(r) {
        /// Its beginning.
        start: Option<DateTime> = r.time("start"),
        /// Its end.
        end: Option<DateTime> = r.time("end"),
        /// How many came.
        arrived: i64 = r.whole("arrived").unwrap_or(0),
        /// How many left.
        left: i64 = r.whole("left").unwrap_or(0),
        /// Those that came, by type.
        by_type: BTreeMap<String, i64> = whole_numbers(&r, "by_type"),
        /// Those that came and can carry a load, by the state of the load.
        by_load: BTreeMap<String, i64> = whole_numbers(&r, "by_load"),
        /// The longest stay of those that left.
        longest_s: Option<f64> = r.num("longest_s"),
        /// The average stay of those that left.
        mean_s: Option<f64> = r.num("mean_s"),
    }
}

model! {
    /// How many came and left, in all and by the hour or day.
    Counts(r) {
        /// The place; none: all places.
        place: Option<String> = r.text("place"),
        /// `vehicle`, `person`, or none: both.
        kind: Option<String> = r.text("kind"),
        /// From when on.
        start: Option<DateTime> = r.time("from"),
        /// Until when.
        end: Option<DateTime> = r.time("to"),
        /// `hour` or `day`.
        bucket: Option<String> = r.text("bucket"),
        /// Hour by hour, or day by day.
        buckets: Vec<CountBucket> = r.many("buckets", CountBucket::read),
        /// In all.
        total: CountBucket = CountBucket::read(&r.sub("total").o.into())?,
    }
}

impl Counts {
    /// Plain English: a line with the totals, the types and loads, and a line for every busy stretch.
    pub fn describe(&self) -> String {
        text::describe_counts(self)
    }
}

// ---- the unit itself ------------------------------------------------------------------------------------------------
model! {
    /// What the unit is.
    Root(r) {
        /// The name of its program.
        api: Option<String> = r.text("api"),
        /// The version of its program.
        version: Option<String> = r.text("version"),
        /// The unit's id.
        unit_id: Option<String> = r.sub("unit").text("id"),
        /// What the unit is called.
        unit_name: Option<String> = r.sub("unit").text("name"),
        /// Changes whenever the unit starts.
        boot: Option<String> = r.text("boot"),
        /// The unit's time.
        time: Option<DateTime> = r.time("time"),
        /// The neural network that reads the pictures.
        model: Option<ModelInfo> = r.one("model", ModelInfo::read)?,
    }
}

impl Root {
    /// One line of plain English.
    pub fn describe(&self) -> String {
        text::describe_root(self)
    }

    /// The addresses the unit names.
    pub fn links(&self) -> Value {
        self.part("links")
    }

    /// The limits the unit names.
    pub fn limits(&self) -> Value {
        self.part("limits")
    }

    fn part(&self, key: &str) -> Value {
        self.raw.0.get(key).and_then(Json::object).cloned().unwrap_or_default().to_value()
    }
}

model! {
    /// Whether the unit works. The rest of what it says about itself is in `to_value()`.
    Health(r) {
        /// `ok`, `starting`, or what is wrong, in a word.
        status: Option<String> = r.text("status"),
        /// Changes whenever the unit starts.
        boot: Option<String> = r.text("boot"),
        /// The unit's time.
        time: Option<DateTime> = r.time("time"),
        /// For how long it has been running.
        uptime_s: Option<f64> = r.num("uptime_s"),
    }
}

/// One line of the unit's metrics.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Metric {
    /// Its name.
    pub name: String,
    /// Its labels.
    pub labels: BTreeMap<String, String>,
    /// Its value (may be infinite, or not a number).
    pub value: f64,
}

// ---- pages ----------------------------------------------------------------------------------------------------------
/// One page of a list.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Page<T> {
    /// What is on it.
    pub items: Vec<T>,
    /// The cursor of the next page; none on the last one.
    pub next: Option<String>,
    /// From when on the list is.
    pub start: Option<DateTime>,
    /// Until when the list is.
    pub end: Option<DateTime>,
    raw: Raw,
}

impl<T> Page<T> {
    pub(crate) fn read(data: &Json, read: impl Fn(&Json) -> Result<T>) -> Result<Self> {
        let r = Reader::new(data, "Page")?;
        let items = match r.o.get("items") {
            Some(Json::List(_)) => r.many("items", read),
            _ => return Err(OutdoorsError::decode("Page: no list 'items'")),
        };
        Ok(Self { items, next: r.text("next"), start: r.time("from"), end: r.time("to"), raw: Raw(r.o) })
    }

    /// A copy of the JSON object as the unit sent it.
    pub fn to_value(&self) -> Value {
        self.raw.0.to_value()
    }
}

// ---- how some fields are read ---------------------------------------------------------------------------------------
/// The `[x, y]` pairs of an array (anything else in it is left out).
fn points(r: &Reader, key: &str) -> Vec<[f64; 2]> {
    r.items(key).iter().filter_map(|point| numbers(point.items())).collect()
}

/// `duration_s`, else the time from start to end; never below 0.
fn duration(r: &Reader) -> Option<f64> {
    let measured = || Some(r.time("end")?.seconds_since(r.time("start")?));
    r.num("duration_s").or_else(measured).map(|seconds| seconds.max(0.0))
}

/// The model's name: a string, or an object's `name`.
fn model_name(r: &Reader) -> Result<Option<String>> {
    Ok(r.one("model", ModelInfo::read)?.map_or_else(|| r.text("model"), |info| info.name))
}

/// Closed, and no doubts other than notes.
fn nothing_in_doubt(r: &Reader) -> bool {
    let doubts = r.many("doubts", Doubt::read);
    r.text("state").as_deref() == Some("closed") && doubts.iter().all(|d| text::is_note(&d.code))
}

/// Worn or not: a flag, or a likelihood (0.5 and more is worn).
fn worn(r: &Reader, key: &str) -> Option<bool> {
    r.num(key).map(|sure| sure >= 0.5).or_else(|| r.flag(key))
}

fn tracks(r: &Reader) -> BTreeMap<String, String> {
    let tracks = r.sub("tracks");
    tracks.o.iter().filter_map(|(stream, track)| Some((stream.to_owned(), track.text()?.to_owned()))).collect()
}

/// The boxes; those of another shape are left out.
fn boxes(r: &Reader) -> BTreeMap<String, [f64; 4]> {
    let boxes = r.sub("boxes");
    boxes.o.iter().filter_map(|(stream, sides)| Some((stream.to_owned(), numbers(sides.items())?))).collect()
}

/// The whole numbers of an object.
fn whole_numbers(r: &Reader, key: &str) -> BTreeMap<String, i64> {
    let sent = r.sub(key);
    sent.o.iter().filter_map(|(name, n)| Some((name.to_owned(), n.whole()?))).collect()
}
