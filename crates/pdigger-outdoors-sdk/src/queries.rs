//! The optional arguments of calls: one struct for every call, empty by default.
//!
//! ```
//! use pdigger_outdoors_sdk::{NowQuery, VisitsQuery};
//!
//! // what was not given is not asked: these two are the same
//! let trucks = VisitsQuery::new().place("weighbridge").type_("semi_trailer").last("2h");
//! let same = VisitsQuery {
//!     place: Some("weighbridge".into()),
//!     type_: Some("semi_trailer".into()),
//!     last: Some("2h".into()),
//!     ..VisitsQuery::default()
//! };
//! assert_eq!(trucks, same);
//! // a call that is only about a place takes its name, and `()` is no argument at all
//! assert_eq!(NowQuery::from("weighbridge"), NowQuery::new().place("weighbridge"));
//! assert_eq!(NowQuery::from(()), NowQuery::default());
//! ```

use std::time::Duration;

use crate::error::{ErrorCode, OutdoorsError, Result};
use crate::times::{When, Window, window};

/// A struct of optional arguments, with a method to set each.
macro_rules! query {
    ($(#[$doc:meta])* $name:ident { $($(#[$field_doc:meta])* $field:ident: $type:ident,)* }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Default, PartialEq)]
        pub struct $name {
            $($(#[$field_doc])* pub $field: Option<$type>,)*
        }

        impl $name {
            /// No arguments.
            pub fn new() -> Self {
                Self::default()
            }

            $($crate::queries::setter! { $(#[$field_doc])* $field: $type })*
        }

        impl From<()> for $name {
            fn from(_: ()) -> Self {
                Self::default()
            }
        }
    };
}

/// The method that sets an argument: for words, times and kinds it takes all that can be made into one.
macro_rules! setter {
    (@into $(#[$doc:meta])* $field:ident: $type:ident) => {
        $(#[$doc])*
        pub fn $field(mut self, $field: impl Into<$type>) -> Self {
            self.$field = Some($field.into());
            self
        }
    };
    ($(#[$doc:meta])* $field:ident: String) => { $crate::queries::setter! { @into $(#[$doc])* $field: String } };
    ($(#[$doc:meta])* $field:ident: When) => { $crate::queries::setter! { @into $(#[$doc])* $field: When } };
    ($(#[$doc:meta])* $field:ident: Kinds) => { $crate::queries::setter! { @into $(#[$doc])* $field: Kinds } };
    ($(#[$doc:meta])* $field:ident: $type:ident) => {
        $(#[$doc])*
        pub fn $field(mut self, $field: $type) -> Self {
            self.$field = Some($field);
            self
        }
    };
}

pub(crate) use {query, setter};

/// Several kinds: `["visit", "event"]`, or one of them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Kinds(pub(crate) Vec<String>);

impl From<&str> for Kinds {
    fn from(kind: &str) -> Self {
        Self(vec![kind.to_owned()])
    }
}

impl From<Vec<String>> for Kinds {
    fn from(kinds: Vec<String>) -> Self {
        Self(kinds)
    }
}

impl<const N: usize> From<[&str; N]> for Kinds {
    fn from(kinds: [&str; N]) -> Self {
        Self(kinds.map(str::to_owned).into())
    }
}

query! {
    /// What [`Yard::now`](crate::Yard::now) is about. A place's name is enough: `yard.now("weighbridge")`.
    NowQuery {
        /// The place. Not needed when there is only one, or when the yard is narrowed.
        place: String,
        /// `vehicle`, `person` or `all` (the default).
        kind: String,
    }
}

query! {
    /// Which visits [`Yard::visits`](crate::Yard::visits) gives: `since` and `until`, or `last`, or `day`; without any of
    /// them, all there are.
    VisitsQuery {
        /// Only of this place.
        place: String,
        /// Only those this camera saw.
        stream: String,
        /// `vehicle` (the default), `person` or `all`.
        kind: String,
        /// From this time on.
        since: When,
        /// Up to this time (it counts in, unless it is midnight UTC).
        until: When,
        /// The last so many `s`, `m`, `h` or `d`, such as `2h`.
        last: String,
        /// One whole day (UTC), such as `2026-11-06`.
        day: String,
        /// Only this type, such as `semi_trailer` (`none`: not known).
        type_: String,
        /// Only with this load: `loaded`, `empty`, `covered`, `hidden`, or `none` (not known).
        load: String,
        /// Only those that were in this zone of the place (its id, such as `scale`).
        zone: String,
        /// Only `open`, `closed` or `merged` ones; without it, all but the merged ones.
        state: String,
        /// Only complete ones, or only the others.
        complete: bool,
        /// Only those at least that many seconds long.
        min_s: f64,
        /// Only the newest so many.
        limit: usize,
    }
}

query! {
    /// Which visits are followed.
    FollowQuery {
        /// Only of this place.
        place: String,
        /// Only those this camera saw.
        stream: String,
        /// `vehicle`, `person` or `all`. Without it: vehicles in simple mode, all in advanced mode.
        kind: String,
        /// Only those that were in this zone of the place (its id, such as `scale`).
        zone: String,
        /// The stored ones from this time on come first.
        since: When,
        /// Give up after so many connections in a row that brought nothing.
        max_reconnects: u32,
    }
}

query! {
    /// Which events [`Yard::events`](crate::Yard::events) gives.
    EventsQuery {
        /// Only of this place.
        place: String,
        /// Only of this camera.
        stream: String,
        /// Only of this visit.
        visit: String,
        /// Only this kind of event, such as `stopped`.
        kind: String,
        /// From this time on.
        since: When,
        /// Up to this time (it counts in, unless it is midnight UTC).
        until: When,
        /// The last so many `s`, `m`, `h` or `d`, such as `2h`.
        last: String,
        /// One whole day (UTC), such as `2026-11-06`.
        day: String,
        /// Only the newest so many.
        limit: usize,
    }
}

query! {
    /// What [`Yard::counts`](crate::Yard::counts) counts.
    CountsQuery {
        /// Only this place.
        place: String,
        /// `vehicle` (the default), `person` or `all`.
        kind: String,
        /// Only those that were in this zone of the place.
        zone: String,
        /// Only those at least that many seconds long.
        min_s: f64,
        /// From this time on.
        since: When,
        /// Up to this time (it counts in, unless it is midnight UTC).
        until: When,
        /// The last so many `s`, `m`, `h` or `d`, such as `2h`.
        last: String,
        /// One whole day (UTC), such as `2026-11-06`.
        day: String,
        /// `hour` (the default) or `day`.
        bucket: String,
    }
}

query! {
    /// Which picture [`Yard::picture`](crate::Yard::picture) gives: of a stream (its name is enough), or of a visit.
    PictureQuery {
        /// The stream.
        stream: String,
        /// Of the stream: the picture nearest to this time, not the newest.
        at: When,
        /// The visit.
        visit: String,
        /// Of the visit: `best`, `arrived` or `left`.
        when: String,
    }
}

query! {
    /// What [`Yard::save`](crate::Yard::save) writes.
    SaveQuery {
        /// Only of this place.
        place: String,
        /// From this time on.
        since: When,
        /// Up to this time.
        until: When,
        /// The last so many `s`, `m`, `h` or `d`, such as `2h`.
        last: String,
        /// One whole day (UTC), such as `2026-11-06`.
        day: String,
        /// Only these kinds of messages: `visit`, `event`, `alignment`, `stream` (all of them without it).
        kinds: Kinds,
    }
}

query! {
    /// Which visits [`OutdoorsClient::visits`](crate::OutdoorsClient::visits) gives.
    VisitPages {
        /// Only of this place.
        place: String,
        /// Only those this camera saw.
        stream: String,
        /// `vehicle`, `person` or `all` (the default).
        kind: String,
        /// Only this type, such as `semi_trailer` (`none`: not known).
        type_: String,
        /// Only with this load: `loaded`, `empty`, `covered`, `hidden`, or `none` (not known).
        load: String,
        /// Only `open`, `closed` or `merged` ones.
        state: String,
        /// Only those that were in this zone of the place.
        zone: String,
        /// Only complete ones, or only the others.
        complete: bool,
        /// Only those at least that many seconds long.
        min_s: f64,
        /// From this time on.
        since: When,
        /// Up to this time.
        until: When,
        /// `asc` (oldest first, the default) or `desc`.
        order: String,
        /// So many in all.
        limit: usize,
    }
}

query! {
    /// Which events [`OutdoorsClient::events`](crate::OutdoorsClient::events) gives.
    EventPages {
        /// Only of this place.
        place: String,
        /// Only of this camera.
        stream: String,
        /// Only of this visit.
        visit: String,
        /// Only this kind of event, such as `stopped`.
        kind: String,
        /// From this time on.
        since: When,
        /// Up to this time.
        until: When,
        /// `asc` (oldest first, the default) or `desc`.
        order: String,
        /// So many in all.
        limit: usize,
    }
}

query! {
    /// What a live stream is asked for.
    LiveQuery {
        /// Only of this place.
        place: String,
        /// Only of this camera.
        stream: String,
        /// Only these kinds of messages.
        kinds: Kinds,
        /// The stored ones from this time on come first.
        since: When,
        /// The number of the last message you have: what is newer comes first.
        last_id: i64,
        /// Whether to connect again when the connection ends (yes, when not given).
        resume: bool,
        /// Give up after so many connections in a row that brought nothing.
        max_reconnects: u32,
    }
}

query! {
    /// What [`OutdoorsClient::watch`](crate::OutdoorsClient::watch) shows of a place.
    WatchQuery {
        /// `vehicle`, `person` or `all` (the default).
        kind: String,
        /// Only what this camera sees.
        stream: String,
    }
}

query! {
    /// Where and how long [`OutdoorsClient::wait_for`](crate::OutdoorsClient::wait_for) waits.
    WaitQuery {
        /// Only of this place.
        place: String,
        /// Only of this camera.
        stream: String,
        /// Only these kinds of messages.
        kinds: Kinds,
        /// Look at the stored ones from this time on first.
        since: When,
        /// Wait no longer than this.
        timeout: Duration,
    }
}

query! {
    /// What [`OutdoorsClient::export`](crate::OutdoorsClient::export) gives.
    ExportQuery {
        /// Only of this place.
        place: String,
        /// From this time on.
        since: When,
        /// Up to this time.
        until: When,
        /// Only these kinds of messages.
        kinds: Kinds,
    }
}

query! {
    /// What [`OutdoorsClient::record`](crate::OutdoorsClient::record) writes, and how long.
    RecordQuery {
        /// For so long.
        seconds: Duration,
        /// So many messages.
        messages: usize,
        /// Only of this place.
        place: String,
        /// Only of this camera.
        stream: String,
        /// Only these kinds of messages (all of them without it).
        kinds: Kinds,
        /// The stored ones from this time on come first.
        since: When,
    }
}

query! {
    /// Which frames [`Streams::frames`](crate::Streams::frames) gives.
    FramesQuery {
        /// The stored ones from this time on come first.
        since: When,
        /// What a frame has: `clean`, `raw`.
        layers: Kinds,
        /// At least so many seconds between two frames.
        every: f64,
        /// Whether to connect again when the connection ends (yes, when not given).
        resume: bool,
        /// Give up after so many connections in a row that brought nothing.
        max_reconnects: u32,
    }
}

query! {
    /// Which stored frames [`Streams::history`](crate::Streams::history) gives.
    FrameHistory {
        /// From this time on.
        since: When,
        /// Up to this time.
        until: When,
        /// What a frame has: `clean`, `raw`.
        layers: Kinds,
        /// At least so many seconds between two frames.
        every: f64,
        /// So many in all.
        limit: usize,
    }
}

query! {
    /// Which raw packets [`Streams::packets`](crate::Streams::packets) gives.
    PacketsQuery {
        /// The stored ones from this time on come first.
        since: When,
        /// Whether to connect again when the connection ends (yes, when not given).
        resume: bool,
        /// Give up after so many connections in a row that brought nothing.
        max_reconnects: u32,
    }
}

/// A query that is only about a place, or a stream, takes its name.
macro_rules! named {
    ($($name:ident.$field:ident),*) => {
        $(impl From<&str> for $name {
            fn from(name: &str) -> Self {
                Self::new().$field(name)
            }
        })*
    };
}

named!(
    NowQuery.place,
    VisitsQuery.place,
    FollowQuery.place,
    EventsQuery.place,
    CountsQuery.place,
    PictureQuery.stream,
    SaveQuery.place,
    VisitPages.place,
    EventPages.place,
    LiveQuery.place
);

/// The `from` and `to` of calls that take a window.
macro_rules! windowed {
    ($($name:ident),*) => {
        $(impl $name {
            pub(crate) fn window(&self) -> Result<Window> {
                window(self.since.as_ref(), self.until.as_ref(), self.last.as_deref(), self.day.as_deref())
            }
        })*
    };
}

windowed!(VisitsQuery, EventsQuery, CountsQuery, SaveQuery);

impl PictureQuery {
    /// A picture is of a stream, or of a visit: an error for arguments of both.
    pub(crate) fn check(&self) -> Result<()> {
        if self.visit.is_some() && self.stream.is_some() {
            return Err(OutdoorsError::invalid("stream", "give a stream or a visit, not both"));
        }
        if self.visit.is_some() && self.at.is_some() {
            return Err(OutdoorsError::invalid("at", "at is for the picture of a stream"));
        }
        if self.visit.is_none() && self.when.is_some() {
            return Err(OutdoorsError::invalid("when", "when is for the picture of a visit"));
        }
        Ok(())
    }
}

// ---- what simple mode's calls mean by their arguments ---------------------------------------------------------------
/// `vehicle`, `person`, or none for both (also written `all`).
pub(crate) fn read_kind(kind: Option<&str>) -> Result<Option<&str>> {
    match kind {
        None | Some("all") => Ok(None),
        Some("vehicle" | "person") => Ok(kind),
        Some(other) => Err(OutdoorsError::invalid("kind", format!("kind is vehicle, person or all, not '{other}'"))),
    }
}

/// The kind of a call that is about vehicles when nothing is said.
pub(crate) fn vehicles_unless(kind: &Option<String>) -> Result<Option<&str>> {
    read_kind(Some(kind.as_deref().unwrap_or("vehicle")))
}

/// Two times as they are sent; a wrong one is an error that names the argument.
pub(crate) fn read_times(since: Option<When>, until: Option<When>) -> Result<(Option<When>, Option<When>)> {
    let (since, until) = window(since.as_ref(), until.as_ref(), None, None)?;
    Ok((since.map(When::from), until.map(When::from)))
}

/// Seconds between two frames: from 0 (every frame) to a day.
pub(crate) fn read_every(every: Option<f64>) -> Result<Option<f64>> {
    match every {
        Some(every) if !(0.0..=86_400.0).contains(&every) => {
            Err(OutdoorsError::invalid("every", "every is a number of seconds from 0 to 86400"))
        }
        _ => Ok(every),
    }
}

/// How many at most: one or more.
pub(crate) fn read_limit(limit: Option<usize>) -> Result<Option<usize>> {
    match limit {
        Some(0) => Err(OutdoorsError::invalid("limit", "limit is a whole number, 1 or more, not 0")),
        _ => Ok(limit),
    }
}

/// The kinds that were given, else these.
pub(crate) fn kinds_or(kinds: Option<Kinds>, default: &[&str]) -> Kinds {
    match kinds {
        Some(Kinds(kinds)) if !kinds.is_empty() => Kinds(kinds),
        _ => Kinds(default.iter().map(|kind| (*kind).to_owned()).collect()),
    }
}

/// The one place there is; an error that names them when there are several.
pub(crate) fn only_place(places: Vec<String>) -> Result<String> {
    let several = |names| {
        let words = format!("there are several places, say which one: {names}");
        OutdoorsError::new(ErrorCode::WhichPlace, words).with_field("place")
    };
    only(places, "there is no place", several)
}

/// The one stream there is; an error that names them when there are several.
pub(crate) fn only_stream(streams: Vec<String>) -> Result<String> {
    let several =
        |names| OutdoorsError::invalid("stream", format!("there are several streams, say which one: {names}"));
    only(streams, "there is no stream", several)
}

fn only(mut ids: Vec<String>, none: &str, several: impl Fn(String) -> OutdoorsError) -> Result<String> {
    match ids.len() {
        0 => Err(OutdoorsError::no_data(none)),
        1 => Ok(ids.remove(0)),
        _ => {
            ids.sort_unstable();
            Err(several(ids.join(", ")))
        }
    }
}
