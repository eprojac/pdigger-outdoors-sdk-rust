//! Simple mode without a unit: the same questions, answered from a recording (SDK-DESIGN.md, 7.3).

use std::fmt;
use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::calls::Picture;
use crate::error::{OutdoorsError, Result};
use crate::history::{CountAsk, EventAsk, History, VisitAsk, check_min_s, check_state, last_seen, narrowed};
use crate::json::Json;
use crate::messages::Message;
use crate::models::{Alignment, Counts, Event, Now, Place, Stream, Visit};
use crate::queries::{
    CountsQuery, EventsQuery, FollowQuery, NowQuery, PictureQuery, VisitsQuery, only_place, read_kind, read_limit,
    vehicles_unless,
};
use crate::recording::{Recording, RecordingHeader, aside, is_url, read_recording, read_recording_async};
use crate::report::{Results, Summary, VisitReport, Visits};
use crate::settings::without_secrets;
use crate::text;
use crate::times::{DateTime, When, Window};

/// A recording, with the calls of a [`Yard`](crate::Yard). They wait for nothing: the recording is in memory.
///
/// ```no_run
/// use pdigger_outdoors_sdk::Replay;
///
/// let replay = Replay::open("yard.ndjson")?;
/// println!("{}", replay.visits(())?.describe());
/// # Ok::<(), pdigger_outdoors_sdk::OutdoorsError>(())
/// ```
#[derive(Clone)]
pub struct Replay {
    of: Arc<Loaded>,
    place: Option<String>,
    stream: Option<String>,
}

struct Loaded {
    recording: Recording,
    history: History,
    source: String,
}

/// Its file, or its address without a user, a password, and what follows ? or #.
impl fmt::Debug for Replay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let source = self.source();
        if is_url(source) { write!(f, "Replay({})", without_secrets(source)) } else { write!(f, "Replay({source})") }
    }
}

/// The place and the stream a call is about.
type Where = (Option<String>, Option<String>);

impl Replay {
    /// A recording in a file or at an `http(s)` address, plain or gzip.
    ///
    /// It waits until the recording is read, at an address too: in async code use [`Replay::open_async`].
    pub fn open(source: impl AsRef<Path>) -> Result<Self> {
        let source = source.as_ref();
        Ok(Self::named(read_recording(source)?, &source.to_string_lossy()))
    }

    /// The same for async code. The file, and what it holds, is read on the blocking threads of the tokio runtime.
    pub async fn open_async(source: impl AsRef<Path>) -> Result<Self> {
        let source = source.as_ref();
        let (recording, name) = (read_recording_async(source).await?, source.to_string_lossy().into_owned());
        aside(move || Ok(Self::named(recording, &name))).await
    }

    /// A recording that is in memory already, line by line.
    pub fn of_lines<S: AsRef<str>>(lines: impl IntoIterator<Item = S>) -> Result<Self> {
        Ok(Self::of(Recording::of_lines(lines)?))
    }

    /// A recording that was read already.
    pub fn of(recording: Recording) -> Self {
        Self::named(recording, "recording")
    }

    fn named(recording: Recording, source: &str) -> Self {
        let mut history = History::new(recording.header.as_ref(), true);
        recording.messages.iter().for_each(|message| history.add(message));
        let of = Loaded { recording, history, source: source.to_owned() };
        Self { of: Arc::new(of), place: None, stream: None }
    }

    /// Where it was read from.
    pub fn source(&self) -> &str {
        &self.of.source
    }

    /// The recording's first line.
    pub fn header(&self) -> Option<&RecordingHeader> {
        self.of.recording.header.as_ref()
    }

    /// All its messages, in the order of the log.
    pub fn messages(&self) -> &[Message] {
        &self.of.recording.messages
    }

    /// How many lines were no message.
    pub fn skipped(&self) -> usize {
        self.of.recording.skipped
    }

    /// The first and the newest data of the recording, or of one place of it.
    pub fn bounds(&self, place: Option<&str>) -> Result<(DateTime, DateTime)> {
        self.history().bounds(place, None)
    }

    /// One line of plain English.
    pub fn describe(&self) -> String {
        let unit = self.header().map(|h| (h.unit_id.as_deref(), &h.unit_name)).unwrap_or((None, &None));
        text::describe_recording(unit, self.numbers(), self.bounds(None).ok())
    }

    /// The same as data.
    pub fn to_value(&self) -> Value {
        let [places, streams, messages, visits] = self.numbers();
        let bounds = self.bounds(None).ok();
        json!({
            "unit_id": self.header().and_then(|h| h.unit_id.as_deref()),
            "unit_name": self.header().and_then(|h| h.unit_name.as_deref()),
            "places": places, "streams": streams, "messages": messages, "visits": visits,
            "start": bounds.map(|b| b.0.to_string()), "end": bounds.map(|b| b.1.to_string()),
        })
    }

    /// How many places, streams, messages and visits.
    fn numbers(&self) -> [usize; 4] {
        let history = self.history();
        let visits = history.all_visits().filter(|v| v.state != "merged").count();
        [history.places().len(), history.streams().len(), self.messages().len(), visits]
    }

    fn history(&self) -> &History {
        &self.of.history
    }

    // ---- narrowing --------------------------------------------------------------------------------------------------
    /// The same recording, narrowed to one place: every call is about it.
    pub fn place(&self, place: &str) -> Result<Self> {
        let place = Some(self.history().place(place)?.id);
        Ok(Self { of: Arc::clone(&self.of), place, stream: None })
    }

    /// The same recording, narrowed to one camera: every call is about what it saw.
    pub fn stream(&self, stream: &str) -> Result<Self> {
        let stream = Some(self.history().stream(stream)?.id);
        Ok(Self { of: Arc::clone(&self.of), place: None, stream })
    }

    /// What a call is about: its own arguments, else what this recording is narrowed to (as a `Yard`; nothing is looked
    /// up yet: the arguments are checked first, in the order a `Yard` checks them).
    fn scope(&self, place: Option<String>, stream: Option<String>) -> Where {
        if place.is_none() && stream.is_none() {
            return (self.place.clone(), self.stream.clone());
        }
        (place.or_else(|| self.place.clone()), stream)
    }

    /// The one place a call is about, looked up.
    fn here(&self, place: Option<String>, stream: Option<&str>) -> Result<String> {
        let place = self.one_place(place, stream)?;
        self.history().place(&place)?;
        Ok(place)
    }

    /// The one place a call is about.
    fn one_place(&self, place: Option<String>, stream: Option<&str>) -> Result<String> {
        let of_stream = || stream.map(|stream| self.history().stream(stream)).transpose();
        match place {
            Some(place) => Ok(place),
            None => match of_stream()?.and_then(|stream| stream.place) {
                Some(place) => Ok(place),
                None => only_place(self.history().places().into_iter().map(|p| p.id).collect()),
            },
        }
    }

    fn time(&self, text: Option<&str>, role: &str, (place, stream): &Where) -> Result<Option<DateTime>> {
        text.map(|text| self.history().time(text, role, place.as_deref(), stream.as_deref())).transpose()
    }

    /// What the times of a window (checked already) are here, as the unit works them out.
    fn interval(&self, (from, to): Window, scope: &Where) -> Result<(Option<DateTime>, Option<DateTime>)> {
        let start = self.time(from.as_deref(), "from", scope)?;
        let end = self.time(to.as_deref(), "to", scope)?;
        match (start, end) {
            (Some(start), Some(end)) if start > end => {
                Err(OutdoorsError::invalid("from", format!("from ({start}) is after to ({end})")))
            }
            _ => Ok((start, end)),
        }
    }

    // ---- what there is ----------------------------------------------------------------------------------------------
    /// The cameras and recordings.
    pub fn streams(&self) -> Result<Results<Stream>> {
        let here = |s: &Stream| {
            (self.place.is_none() || self.place == s.place) && self.stream.as_ref().is_none_or(|id| *id == s.id)
        };
        Ok(self.history().streams().into_iter().filter(here).collect())
    }

    /// The places.
    pub fn places(&self) -> Result<Results<Place>> {
        let here = |p: &Place| {
            self.place.as_ref().is_none_or(|id| *id == p.id)
                && self.stream.as_ref().is_none_or(|id| p.streams.contains(id))
        };
        Ok(self.history().places().into_iter().filter(here).collect())
    }

    /// How a place's cameras were tied together at the end.
    pub fn alignment<'a>(&self, place: impl Into<Option<&'a str>>) -> Result<Alignment> {
        let (place, stream) = self.scope(place.into().map(str::to_owned), None);
        self.history().alignment(&self.here(place, stream.as_deref())?)
    }

    // ---- one moment -------------------------------------------------------------------------------------------------
    /// What was at a place at the end of the recording.
    pub fn now(&self, query: impl Into<NowQuery>) -> Result<Now> {
        let NowQuery { place, kind } = query.into();
        let (place, stream) = self.scope(place, None);
        let kind = read_kind(kind.as_deref())?;
        let place = self.one_place(place, stream.as_deref())?;
        self.history().now(&place, kind, stream.as_deref())
    }

    /// What was at a place at a time (`"-15m"` counts from the end of the recording).
    pub fn at(&self, time: impl Into<When>, query: impl Into<NowQuery>) -> Result<Now> {
        let NowQuery { place, kind } = query.into();
        let (place, stream) = self.scope(place, None);
        let (kind, text) = (read_kind(kind.as_deref())?, time.into().param("at")?);
        let place = self.here(place, stream.as_deref())?;
        let time = self.history().time(&text, "at", Some(&place), None)?;
        self.history().at(&place, time, kind, stream.as_deref())
    }

    /// The recorded `now` pictures of a place, in their order (only a recording of live messages has them).
    pub fn watch(&self, query: impl Into<NowQuery>) -> Replayed<Now> {
        match self.watched(query.into()) {
            Err(error) => Replayed::error(error),
            Ok(found) => Replayed::of(
                found
                    .into_iter()
                    .map(|(now, kind, stream)| narrowed(Now::clone(&now), kind.as_deref(), stream.as_deref())),
            ),
        }
    }

    fn watched(&self, NowQuery { place, kind }: NowQuery) -> Result<Vec<Watched>> {
        let (place, stream) = self.scope(place, None);
        let kind = read_kind(kind.as_deref())?;
        let place = self.here(place, stream.as_deref())?;
        let here = |message: &Message| match message {
            Message::Now(m) if m.now.place == place => {
                Some((Arc::clone(&m.now), kind.map(str::to_owned), stream.clone()))
            }
            _ => None,
        };
        Ok(self.messages().iter().filter_map(here).collect())
    }

    // ---- visits -----------------------------------------------------------------------------------------------------
    /// The visits of a stretch of time, oldest first (see [`Yard::visits`](crate::Yard::visits)).
    pub fn visits(&self, query: impl Into<VisitsQuery>) -> Result<Visits> {
        let q = query.into();
        let scope = self.scope(q.place.clone(), q.stream.clone());
        let window = q.window()?;
        let (limit, kind) = (read_limit(q.limit)?, vehicles_unless(&q.kind)?);
        self.history().check(scope.0.as_deref(), scope.1.as_deref())?;
        check_state(q.state.as_deref())?;
        check_min_s(q.min_s)?;
        let (start, end) = self.interval(window, &scope)?;
        let ask = VisitAsk {
            place: scope.0.as_deref(),
            stream: scope.1.as_deref(),
            kind,
            type_: q.type_.as_deref(),
            load: q.load.as_deref(),
            state: q.state.as_deref(),
            zone: q.zone.as_deref(),
            complete: q.complete,
            min_s: q.min_s,
            start,
            end,
        };
        let found = self.history().visits(&ask)?;
        Ok(newest(found, limit).map(|v| self.report(v)).collect())
    }

    /// One visit.
    pub fn visit(&self, id: &str) -> Result<VisitReport> {
        Ok(self.report(self.history().visit(id)?))
    }

    /// A report of every visit that closed, in the order they ended; with `since` only those that ended later.
    pub fn follow(&self, query: impl Into<FollowQuery>) -> Replayed<VisitReport> {
        let names = Arc::clone(&self.history().names);
        match self.followed(query.into()) {
            Err(error) => Replayed::error(error),
            Ok(found) => Replayed::of(found.into_iter().map(move |v| Ok(VisitReport::new(v, Arc::clone(&names))))),
        }
    }

    fn followed(&self, q: FollowQuery) -> Result<Vec<Arc<Visit>>> {
        let scope = self.scope(q.place, q.stream);
        let since = q.since.map(|since| since.param("since")).transpose()?;
        let kind = vehicles_unless(&q.kind)?;
        self.history().check(scope.0.as_deref(), scope.1.as_deref())?;
        let start = self.time(since.as_deref(), "since", &scope)?;
        let ask = VisitAsk {
            place: scope.0.as_deref(),
            stream: scope.1.as_deref(),
            kind,
            zone: q.zone.as_deref(),
            ..VisitAsk::default()
        };
        let mut found = self.history().closings()?;
        found.retain(|v| ask.wants(v) && start.is_none_or(|start| last_seen(v) >= start));
        Ok(found)
    }

    /// All visits in a few lines.
    pub fn summary(&self) -> Result<Summary> {
        Ok(self.visits(VisitsQuery::new().kind("all"))?.summary())
    }

    fn report(&self, visit: Arc<Visit>) -> VisitReport {
        VisitReport::new(visit, Arc::clone(&self.history().names))
    }

    // ---- events and counts ------------------------------------------------------------------------------------------
    /// What happened in a stretch of time, oldest first (see [`Yard::events`](crate::Yard::events)).
    pub fn events(&self, query: impl Into<EventsQuery>) -> Result<Results<Event>> {
        let q = query.into();
        let scope = self.scope(q.place.clone(), q.stream.clone());
        let window = q.window()?;
        let limit = read_limit(q.limit)?;
        self.history().check(scope.0.as_deref(), scope.1.as_deref())?;
        let (start, end) = self.interval(window, &scope)?;
        let ask = EventAsk {
            place: scope.0.as_deref(),
            stream: scope.1.as_deref(),
            visit: q.visit.as_deref(),
            kind: q.kind.as_deref(),
            start,
            end,
        };
        let found = self.history().events(&ask)?;
        Ok(newest(found, limit).map(|e| Event::clone(&e)).collect())
    }

    /// How many came and left, in all and by the hour (by the day when asked, or when there would be over 1000 hours).
    pub fn counts(&self, query: impl Into<CountsQuery>) -> Result<Counts> {
        let q = query.into();
        let scope = self.scope(q.place.clone(), None);
        let window = q.window()?;
        let kind = vehicles_unless(&q.kind)?;
        self.history().check(scope.0.as_deref(), scope.1.as_deref())?;
        let (start, end) = self.interval(window, &scope)?;
        let ask = CountAsk {
            place: scope.0.as_deref(),
            stream: scope.1.as_deref(),
            kind,
            zone: q.zone.as_deref(),
            min_s: q.min_s,
            start,
            end,
            bucket: q.bucket.as_deref(),
        };
        let counts = self.history().counts(&ask)?;
        check_min_s(q.min_s)?; // the unit looks at it last
        match (&scope.0, &scope.1) {
            (None, Some(stream)) => {
                let place = self.one_place(None, Some(stream))?;
                Counts::read(&Json::from(counts.raw.0.with([("place", place.into())])))
            }
            _ => Ok(counts),
        }
    }

    /// A recording holds no pictures: always a `no_data` error.
    pub fn picture(&self, _: impl Into<PictureQuery>) -> Result<Picture> {
        Err(OutdoorsError::no_data("a recording holds no pictures"))
    }
}

/// A `now` picture, and what of it is wanted: the kind, and the stream that sees it.
type Watched = (Arc<Now>, Option<String>, Option<String>);

/// What a recording gives one by one ([`Replay::follow`], [`Replay::watch`]): an iterator. When a call cannot be answered,
/// its error is the only item.
pub struct Replayed<T>(Box<dyn Iterator<Item = Result<T>> + Send>);

impl<T: Send + 'static> Replayed<T> {
    fn of(items: impl Iterator<Item = Result<T>> + Send + 'static) -> Self {
        Self(Box::new(items))
    }

    fn error(error: OutdoorsError) -> Self {
        Self::of(std::iter::once(Err(error)))
    }
}

impl<T> Iterator for Replayed<T> {
    type Item = Result<T>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next()
    }
}

impl<T> fmt::Debug for Replayed<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Replayed")
    }
}

/// The newest so many, or all.
fn newest<T>(found: Vec<T>, limit: Option<usize>) -> impl Iterator<Item = T> {
    let older = limit.map_or(0, |limit| found.len().saturating_sub(limit));
    found.into_iter().skip(older)
}
